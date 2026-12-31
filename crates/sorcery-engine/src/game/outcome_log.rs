//! Collects what an action did, and optionally why.
//!
//! `Record` feeds receipts, so its contents are part of a game's identity. `Trace` keeps exactly
//! the same outcomes, says where each came from, and lists every state change, including those
//! that emit no event.
//! Causes never reach a receipt, a hash, or a checkpoint.

use std::panic::Location as CodeLocation;

use serde::Serialize;
use serde_json::Value;

use super::EngineRandomDraw;
use crate::canonical::IdentityHash;

/// Why everything one action did happened.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveCauses {
    /// One cause per event, in receipt order.
    pub events: Vec<EventSource>,
    /// Every difference the action made to authoritative state, in the order it was seen.
    pub changes: Vec<StateChange>,
}

/// Where one event came from.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSource {
    pub event_type: String,
    /// The shared rule the event carries out. Absent when no rule name fits yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'static str>,
    /// The card program step that was running, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<ProgramStep>,
    /// The engine line that reported the event.
    pub code: String,
}

/// One authoritative value that changed.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateChange {
    /// Path from the state root. List entries that are cards use their instance id as the key.
    pub path: Vec<String>,
    /// Absent when the value did not exist before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    /// Absent when the value no longer exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
    /// The turn step that made the change, when it was not the action or a card program.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<ProgramStep>,
}

/// One operation of one card's ability program.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramStep {
    /// Ability kind, such as `genesis` or `magic`.
    pub ability: String,
    /// Card definition that owns the ability.
    pub card_id: String,
    /// The physical card whose ability is running.
    pub instance_id: IdentityHash,
    /// Operation name, such as `damage`.
    pub operation: String,
    /// Zero-based position of the operation in the program.
    pub position: usize,
}

/// One applied action: its outcomes, its random draws, and whatever explanation was asked for.
pub(crate) type AppliedMove<T> = (Vec<(String, Value)>, Vec<EngineRandomDraw>, T);

pub(crate) struct CauseTrace {
    outcomes: Vec<(String, Value)>,
    causes: Vec<EventSource>,
    changes: Vec<StateChange>,
    rule: Option<&'static str>,
    state: Value,
    step: Option<ProgramStep>,
}

impl CauseTrace {
    pub(super) const fn new(state: Value) -> Self {
        Self {
            outcomes: Vec::new(),
            causes: Vec::new(),
            changes: Vec::new(),
            rule: None,
            state,
            step: None,
        }
    }

    pub(super) fn finish(mut self, state: Value) -> (Vec<(String, Value)>, MoveCauses) {
        self.settle(state);
        let causes = MoveCauses {
            events: self.causes,
            changes: self.changes,
        };
        (self.outcomes, causes)
    }

    /// Credits everything that changed since the last call to the step that was running.
    fn settle(&mut self, state: Value) {
        let mut found = Vec::new();
        compare(&mut Vec::new(), Some(&self.state), Some(&state), &mut found);
        self.changes
            .extend(found.into_iter().map(|(path, before, after)| StateChange {
                path,
                before,
                after,
                rule: self.rule.filter(|_| self.step.is_none()),
                step: self.step.clone(),
            }));
        self.state = state;
    }

    fn cause(&self, event_type: &str, code: &CodeLocation<'_>) -> EventSource {
        let file = code.file();
        EventSource {
            event_type: event_type.to_owned(),
            rule: event_rule(event_type),
            step: self.step.clone(),
            code: format!(
                "{}:{}",
                file.rsplit_once("src/").map_or(file, |(_, path)| path),
                code.line()
            ),
        }
    }
}

type Difference = (Vec<String>, Option<Value>, Option<Value>);

fn compare(
    path: &mut Vec<String>,
    before: Option<&Value>,
    after: Option<&Value>,
    found: &mut Vec<Difference>,
) {
    if before == after {
        return;
    }
    // Every action moves the engine's own counters. They explain nothing.
    if path.first().is_some_and(|key| key == "engine") {
        return;
    }
    if let (Some(old), Some(new)) = (before, after)
        && let (Some(old), Some(new)) = (keyed(old), keyed(new))
    {
        let mut keys: Vec<_> = old.iter().chain(&new).map(|(key, _)| *key).collect();
        keys.sort_unstable();
        keys.dedup();
        let find = |entries: &[(&str, &Value)], key| {
            let found = entries.iter().find(|(candidate, _)| *candidate == key);
            found.map(|(_, value)| (*value).clone())
        };
        let mut reordered = true;
        for key in keys {
            let (old, new) = (find(&old, key), find(&new, key));
            reordered &= old == new;
            path.push(key.to_owned());
            compare(path, old.as_ref(), new.as_ref(), found);
            path.pop();
        }
        if !reordered {
            return;
        }
    }
    found.push((path.clone(), before.cloned(), after.cloned()));
}

/// Object fields, or the cards of a list by instance id. `None` for anything else.
fn keyed(value: &Value) -> Option<Vec<(&str, &Value)>> {
    match value {
        Value::Object(fields) => Some(fields.iter().map(|(key, value)| (&**key, value)).collect()),
        Value::Array(items) => {
            let entries: Vec<_> = items
                .iter()
                .map(|item| Some((item.get("instanceId")?.as_str()?, item)))
                .collect::<Option<_>>()?;
            let mut keys: Vec<_> = entries.iter().map(|(key, _)| *key).collect();
            keys.sort_unstable();
            keys.windows(2)
                .all(|pair| pair[0] != pair[1])
                .then_some(entries)
        }
        _ => None,
    }
}

pub(super) enum OutcomeLog<'a> {
    Ignore,
    Record(&'a mut Vec<(String, Value)>),
    Trace(&'a mut CauseTrace),
}

impl OutcomeLog<'_> {
    pub(super) const fn is_ignored(&self) -> bool {
        matches!(self, Self::Ignore)
    }

    fn outcomes(&self) -> &[(String, Value)] {
        match self {
            Self::Ignore => &[],
            Self::Record(outcomes) => outcomes,
            Self::Trace(trace) => &trace.outcomes,
        }
    }

    /// Names the turn step behind the changes that follow.
    pub(super) fn enter_rule(&mut self, state: impl FnOnce() -> Value, rule: &'static str) {
        if let Self::Trace(trace) = self {
            trace.settle(state());
            trace.rule = Some(rule);
        }
    }

    /// Names the program step behind the changes that follow and returns the one it replaces.
    pub(super) fn enter_step(
        &mut self,
        state: impl FnOnce() -> Value,
        step: impl FnOnce() -> Option<ProgramStep>,
    ) -> Option<ProgramStep> {
        let Self::Trace(trace) = self else {
            return None;
        };
        trace.settle(state());
        std::mem::replace(&mut trace.step, step())
    }

    pub(super) fn len(&self) -> usize {
        self.outcomes().len()
    }

    pub(super) fn move_tail_before_completion(&mut self, tail_start: usize) {
        let outcomes = self.outcomes();
        let completes = |(kind, _): &(String, Value)| {
            matches!(
                kind.as_str(),
                "game-ended" | "magic-resolved" | "turn-ended"
            )
        };
        let Some(completion) = outcomes[..tail_start].iter().position(completes) else {
            return;
        };
        let terminal = outcomes[tail_start..]
            .iter()
            .position(|(kind, _)| kind == "game-ended");
        match self {
            Self::Ignore => {}
            Self::Record(outcomes) => move_tail(outcomes, tail_start, completion, terminal),
            Self::Trace(trace) => {
                move_tail(&mut trace.outcomes, tail_start, completion, terminal);
                move_tail(&mut trace.causes, tail_start, completion, terminal);
            }
        }
    }

    pub(super) fn remove_first(&mut self, event_type: &str) {
        let Some(index) = self
            .outcomes()
            .iter()
            .position(|(candidate, _)| candidate == event_type)
        else {
            return;
        };
        match self {
            Self::Ignore => {}
            Self::Record(outcomes) => drop(outcomes.remove(index)),
            Self::Trace(trace) => {
                trace.outcomes.remove(index);
                trace.causes.remove(index);
            }
        }
    }

    #[track_caller]
    pub(super) fn push(&mut self, kind: &'static str, payload: impl FnOnce() -> Value) {
        self.insert(self.len(), kind, payload);
    }

    #[track_caller]
    pub(super) fn insert(
        &mut self,
        index: usize,
        kind: &'static str,
        payload: impl FnOnce() -> Value,
    ) {
        match self {
            Self::Ignore => {}
            Self::Record(outcomes) => outcomes.insert(index, (kind.to_owned(), payload())),
            Self::Trace(trace) => {
                let cause = trace.cause(kind, CodeLocation::caller());
                trace.outcomes.insert(index, (kind.to_owned(), payload()));
                trace.causes.insert(index, cause);
            }
        }
    }

    /// Appends recorded outcomes, keeping a terminal outcome logged since `from` last.
    #[track_caller]
    pub(super) fn splice_before_game_end(&mut self, from: usize, tail: Vec<(String, Value)>) {
        let outcomes = self.outcomes();
        let index = outcomes
            .get(from..)
            .unwrap_or_default()
            .iter()
            .position(|(kind, _)| kind == "game-ended")
            .map_or(outcomes.len(), |offset| from + offset);
        match self {
            Self::Ignore => {}
            Self::Record(outcomes) => drop(outcomes.splice(index..index, tail)),
            Self::Trace(trace) => {
                let code = CodeLocation::caller();
                let causes: Vec<_> = tail
                    .iter()
                    .map(|(kind, _)| trace.cause(kind, code))
                    .collect();
                trace.outcomes.splice(index..index, tail);
                trace.causes.splice(index..index, causes);
            }
        }
    }
}

/// Moves everything from `tail_start` before `completion`, except a trailing game end.
fn move_tail<T>(items: &mut Vec<T>, tail_start: usize, completion: usize, terminal: Option<usize>) {
    let mut tail = items.split_off(tail_start);
    let ending = terminal.map_or_else(Vec::new, |index| tail.split_off(index));
    items.splice(completion..completion, tail);
    items.extend(ending);
}

/// The shared rule each event carries out. An event left out here reports no rule instead of a guess.
fn event_rule(event_type: &str) -> Option<&'static str> {
    Some(match event_type {
        "card-drawn" | "site-drawn" | "spell-drawn" => "draw",
        "site-played" | "rubble-replaced" => "play-site",
        "minion-summoned" => "summon",
        "move-and-attack-activated" | "unit-stepped" => "move-distance",
        "attack-declared" | "attack-declined" => "attack-target",
        "defender-joined"
        | "defender-moved"
        | "defend-window-closed"
        | "original-target-removed" => "defend",
        "interceptor-joined" | "intercept-window-closed" => "intercept",
        "fight-started" | "strike-damage-allocated" => "fight",
        "projectile-shot" | "projectile-damage-allocated" => "ranged",
        "undefended-site-struck" => "site-attack",
        "avatar-life-lost" | "avatar-reached-deaths-door" | "death-blow" => "avatar-life",
        "minion-died" => "minion-death",
        "ward-broken" => "ward",
        "stealth-lost" => "stealth",
        "turn-ended" => "turn-end",
        "turn-started" => "turn-start",
        _ => return None,
    })
}
