//! Explaining a move must not change it, and must account for everything it changed.

#[path = "common/turn_programs.rs"]
mod turn_programs;

use serde_json::{Value, json};
use sorcery_engine::contract::ActionRequest;
use sorcery_engine::game::MoveCauses;
use sorcery_engine::session::{Session, StepResult};
use turn_programs::{act, damage_others_here, draw_spell, end_turn, minion, opened, state, summon};

fn pulse_cards() -> Value {
    json!({"pulse": minion(&json!({"defense":9, "atEndOfControllerTurnProgram":
        {"effects":[damage_others_here(1), draw_spell()]}}))})
}

fn entry<'a>(list: &'a mut [Value], key: &str) -> Option<&'a mut Value> {
    list.iter_mut().find(|item| item["instanceId"] == key)
}

/// Replays one reported change onto a state. Written apart from the engine's own comparison.
fn patch(root: &mut Value, path: &[String], after: Option<&Value>) {
    let Some((key, rest)) = path.split_first() else {
        *root = after.expect("the root always exists").clone();
        return;
    };
    match (root, rest.is_empty(), after) {
        (Value::Array(items), true, None) => items.retain(|item| item["instanceId"] != **key),
        (Value::Array(items), true, Some(value)) => match entry(items, key) {
            Some(item) => *item = value.clone(),
            None => items.push(value.clone()),
        },
        (Value::Array(items), false, _) => patch(entry(items, key).unwrap(), rest, after),
        (Value::Object(fields), true, None) => drop(fields.remove(key)),
        (Value::Object(fields), true, Some(value)) => {
            fields.insert(key.clone(), value.clone());
        }
        (Value::Object(fields), false, _) => patch(fields.get_mut(key).unwrap(), rest, after),
        (other, ..) => panic!("{path:?} does not lead into {other}"),
    }
}

/// Engine counters are left out of the record, and list order is not part of this check.
fn comparable(mut value: Value) -> Value {
    fn sort(value: &mut Value) {
        match value {
            Value::Array(items) => {
                items.iter_mut().for_each(sort);
                if items.iter().all(|item| item["instanceId"].is_string()) {
                    items.sort_by_key(|item| item["instanceId"].to_string());
                }
            }
            Value::Object(fields) => fields.values_mut().for_each(sort),
            _ => {}
        }
    }
    let fields = value.as_object_mut().unwrap();
    fields.remove("engine");
    fields.remove("cards");
    sort(&mut value);
    value
}

fn check_session(session: &Session) -> Vec<MoveCauses> {
    let explained = session.explain().unwrap();
    assert_eq!(explained.len(), session.transcript().len());
    let mut replayed = Session::new(session.manifest_json()).unwrap();
    for (receipt, causes) in session.transcript().iter().zip(&explained) {
        let reported: Vec<_> = causes
            .events
            .iter()
            .map(|event| &event.event_type)
            .collect();
        let actual: Vec<_> = receipt
            .events
            .iter()
            .map(|event| &event.event_type)
            .collect();
        assert_eq!(reported, actual);
        assert!(
            causes
                .events
                .iter()
                .all(|event| event.code.contains(".rs:"))
        );

        let mut patched = state(&replayed);
        let request = ActionRequest {
            action_id: receipt.action_id.to_string(),
            seat: replayed.acting_controller(),
            state_version: state(&replayed)["engine"]["stateVersion"].as_u64().unwrap(),
        };
        let StepResult::Accepted(again) = replayed.step(request).unwrap() else {
            panic!("replayed action rejected");
        };
        assert_eq!(again, *receipt);
        for change in &causes.changes {
            patch(&mut patched, &change.path, change.after.as_ref());
        }
        assert_eq!(comparable(patched), comparable(state(&replayed)));
    }
    explained
}

#[test]
fn explained_steps_should_match_plain_steps_through_a_whole_game() {
    let cards = pulse_cards();
    let mut plain = opened(&["pulse", "plain", "plain"], &cards);
    let mut explained = opened(&["pulse", "plain", "plain"], &cards);
    for _ in 0..200 {
        let Ok(action) = plain.select_policy_action_with_behavior(3) else {
            break;
        };
        let request = ActionRequest {
            action_id: action.action_id.to_string(),
            seat: action.seat,
            state_version: action.state_version,
        };
        let expected = plain.step(request.clone()).unwrap();
        let (actual, causes) = explained.step_explained(request).unwrap();
        assert_eq!(expected, actual);
        assert!(causes.is_some());
    }
    assert!(plain.transcript().len() > 50);
    assert_eq!(
        plain.replay_value().unwrap(),
        explained.replay_value().unwrap()
    );
    check_session(&explained);
}

#[test]
fn a_card_program_should_own_the_changes_it_makes() {
    let mut session = opened(&["pulse", "plain", "plain"], &pulse_cards());
    let pulse = summon(&mut session, "pulse");
    let plain = summon(&mut session, "plain");
    end_turn(&mut session);
    let causes = check_session(&session).pop().unwrap();

    let damage = causes
        .changes
        .iter()
        .find(|change| {
            change.path.last().is_some_and(|key| key == "damage")
                && change.path.iter().any(|key| plain == **key)
        })
        .expect("the program damages the other minion");
    let step = damage.step.as_ref().unwrap();
    assert_eq!(
        (damage.before.as_ref(), damage.after.as_ref()),
        (Some(&json!(0)), Some(&json!(1)))
    );
    assert_eq!(step.ability, "end-of-controller-turn");
    assert_eq!(
        (
            step.card_id.as_str(),
            step.operation.as_str(),
            step.position
        ),
        ("pulse", "damage", 0)
    );
    assert_eq!(pulse, step.instance_id.as_str());
    assert_eq!(damage.rule, None);

    let drawn = causes
        .changes
        .iter()
        .filter_map(|change| change.step.as_ref());
    assert!(
        drawn
            .into_iter()
            .any(|step| step.operation == "draw" && step.position == 1)
    );
}

#[test]
fn silent_turn_changes_should_name_the_turn_rule() {
    let mut session = opened(&["plain", "plain", "plain"], &json!({}));
    let ended = end_turn(&mut session);
    let causes = check_session(&session).pop().unwrap();
    // Leftover mana disappears without an event, so only the state comparison can show it.
    let mana = causes
        .changes
        .iter()
        .find(|change| change.path == ["players", "north", "mana"])
        .expect("north loses leftover mana");
    assert_eq!(
        (mana.after.as_ref(), mana.rule),
        (Some(&json!(0)), Some("turn-end"))
    );
    assert!(
        causes
            .changes
            .iter()
            .any(|change| change.rule == Some("turn-start"))
    );
    assert!(
        ended
            .events
            .iter()
            .any(|event| event.event_type == "turn-started")
    );
}

#[test]
fn a_rejected_request_should_have_no_causes() {
    let mut session = opened(&["plain", "plain", "plain"], &json!({}));
    act(&mut session, |d| d["kind"] == "end-turn");
    let request = ActionRequest {
        action_id: session.transcript()[0].action_id.to_string(),
        seat: session.acting_controller(),
        state_version: 0,
    };
    let (result, causes) = session.step_explained(request).unwrap();
    assert!(matches!(result, StepResult::Rejected(_)));
    assert_eq!(causes, None);
}
