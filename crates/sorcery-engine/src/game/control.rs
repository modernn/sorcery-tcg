//! Continuous control of minions.
//!
//! A `gain-control` source controls every minion its query matches for as long as it is in the
//! realm with its abilities. Nothing resolves and nothing is remembered on the minion: between
//! events the controller of each minion is worked out again from the player it entered under and
//! the sources that apply now, oldest arrival first. Only games with such a card keep arrivals.

use super::effect::RealmReference;
use super::{
    CardFacts, Game, GameError, GenesisTrigger, IdentityHash, OutcomeLog, PendingTriggerOrder,
    ResolutionContinuation, Seat, TriggerSource, UnitPosition, Value, json,
};

/// One minion's arrival. The position keeps these in the order the minions entered the realm.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Arrival {
    unit: RealmReference,
    entered_under: Seat,
    /// The source that controls it now, if any.
    control_source: Option<IdentityHash>,
}

impl Arrival {
    pub(super) fn value(&self) -> Value {
        json!({
            "controlSourceInstanceId": self.control_source,
            "enteredUnder": self.entered_under,
            "unit": self.unit.value(),
        })
    }
}

/// Who should control the unit at the same index of the realm, and which source says so.
type Controller = (Seat, Option<IdentityHash>);

/// Bounds the settling loop: a new controller can change whether a source has its abilities.
const MAX_CONTROL_PASSES: usize = 8;

fn unresolved(what: &str) -> GameError {
    GameError::UnsupportedMechanic(format!("a minion changing sides {what} is unresolved"))
}

impl Game {
    /// Records the minion that has just entered, at the end of the arrival order. What its entering
    /// sets off is noted by [`Game::record_entry`] once control has settled: whoever controls the
    /// minion as soon as it is there has its abilities.
    pub(super) fn record_arrival(&mut self, instance_id: &IdentityHash) -> Result<(), GameError> {
        self.record_flood_source(instance_id);
        if !self.rules.has_continuous_control {
            return Ok(());
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let arrival = Arrival {
            unit: RealmReference::from_card(&unit.card),
            entered_under: unit.controller,
            control_source: None,
        };
        self.position.arrivals.push(arrival);
        Ok(())
    }

    /// Who controls a minion that `seat` put into the realm, now that control has settled.
    pub(super) fn settled_controller(&self, seat: Seat, instance_id: &IdentityHash) -> Seat {
        if !self.rules.has_continuous_control {
            return seat;
        }
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .map_or(seat, |unit| unit.controller)
    }

    /// Refuses a waiting Genesis whose source changed sides: no rule says whose it is now.
    pub(super) fn require_genesis_controller(
        &self,
        trigger: &GenesisTrigger,
    ) -> Result<(), GameError> {
        let source = trigger.identity();
        if self.settled_controller(source.controller, source.source_instance_id)
            == source.controller
        {
            Ok(())
        } else {
            Err(unresolved("while its Genesis waits"))
        }
    }

    /// The controller of every unit in the realm by the sources that apply now. An older source
    /// can take a younger one, which then controls minions for that same player.
    fn continuous_controllers(&self) -> Result<Vec<Controller>, GameError> {
        let units = &self.position.units;
        let index_of = |arrival: &Arrival| {
            units
                .iter()
                .position(|unit| arrival.unit.matches(&unit.card))
        };
        let mut controllers: Vec<Option<Controller>> = vec![None; units.len()];
        let mut sources = Vec::new();
        for arrival in &self.position.arrivals {
            let Some(index) = index_of(arrival) else {
                continue;
            };
            controllers[index] = Some((arrival.entered_under, None));
            if self.controls_continuously(&units[index]) {
                sources.push(index);
            }
        }
        let mut controllers = controllers
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(GameError::IllegalAction)?;
        // The oldest source takes every match, the other sources included, so the ones after it
        // only repeat its answer. Admission refuses the queries for which that would not hold.
        for &source in &sources {
            let seat = controllers[source].0;
            for index in 0..units.len() {
                if self.static_control_reaches(&units[source], &units[index])? {
                    let holder = controllers[index].1.take();
                    let held = holder.is_some() && controllers[index].0 == seat;
                    controllers[index] = (
                        seat,
                        if held {
                            holder
                        } else {
                            Some(units[source].card.instance_id.clone())
                        },
                    );
                }
            }
        }
        Ok(controllers)
    }

    fn controls_continuously(&self, unit: &UnitPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts)
                if facts.static_program.as_deref().is_some_and(crate::ability::StaticProgram::gains_control)
        ) && !self.minion_abilities_lost(unit)
    }

    /// Whether every minion is with the player continuous control gives it to.
    fn control_is_settled(&self) -> Result<bool, GameError> {
        Ok(!self.rules.has_continuous_control
            || self
                .continuous_controllers()?
                .iter()
                .zip(&self.position.units)
                .all(|((seat, _), unit)| *seat == unit.controller))
    }

    /// Refuses to look for deaths while a controller is out of date: control applies before
    /// power, so the answer could be wrong.
    pub(super) fn require_settled_control(&self) -> Result<(), GameError> {
        if self.control_is_settled()? {
            Ok(())
        } else {
            Err(unresolved("inside an event that checks for deaths"))
        }
    }

    /// Brings every minion's controller up to date between two events. Damage, marks, tapping
    /// and effects on the minion stay, and what it carries goes with it. Ward does not help,
    /// because nothing is targeted. Returns whether any minion changed sides.
    pub(super) fn settle_continuous_control(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        // Whatever changed control or abilities may have moved a flood too.
        self.settle_carried_flood_layers();
        if !self.rules.has_continuous_control || self.position.terminal.is_some() {
            return Ok(false);
        }
        let units = &self.position.units;
        self.position
            .arrivals
            .retain(|arrival| units.iter().any(|unit| arrival.unit.matches(&unit.card)));
        let mut any_changed = false;
        for _ in 0..MAX_CONTROL_PASSES {
            let controllers = self.continuous_controllers()?;
            let changed: Vec<_> = self
                .position
                .units
                .iter()
                .zip(&controllers)
                .filter(|(unit, (seat, _))| unit.controller != *seat)
                .map(|(unit, _)| RealmReference::from_card(&unit.card))
                .collect();
            if !changed.is_empty() {
                self.require_no_action_holds(&changed)?;
                // A minion that leaves may be a late trigger's source or what switches it on.
                self.reject_late_turn_triggers()?;
            }
            let mut moved = Vec::new();
            for (index, (seat, source)) in controllers.into_iter().enumerate() {
                let unit = &mut self.position.units[index];
                let arrival = self
                    .position
                    .arrivals
                    .iter_mut()
                    .find(|arrival| arrival.unit.matches(&unit.card))
                    .ok_or(GameError::IllegalAction)?;
                let ended = std::mem::replace(&mut arrival.control_source, source.clone());
                if unit.controller == seat {
                    continue;
                }
                let from_seat = std::mem::replace(&mut unit.controller, seat);
                let instance_id = unit.card.instance_id.clone();
                // A minion that goes back names the source whose control ended.
                moved.push((instance_id, from_seat, seat, source.or(ended)));
            }
            if moved.is_empty() {
                return Ok(any_changed);
            }
            any_changed = true;
            for (instance_id, from_seat, seat, source) in moved {
                outcomes.push("minion-control-changed", || {
                    json!({
                        "fromSeat": from_seat,
                        "instanceId": instance_id,
                        "seat": seat,
                        "sourceInstanceId": source,
                    })
                });
                self.retarget_carried_minion_artifacts(&instance_id, from_seat, seat);
            }
            self.reject_late_turn_triggers()?;
        }
        Err(unresolved("again and again"))
    }

    /// The rules do not say what happens to an unfinished move, an attack before its fight, or a
    /// waiting trigger when a minion it names changes sides.
    fn require_no_action_holds(&self, changed: &[RealmReference]) -> Result<(), GameError> {
        let position = &self.position;
        let moved = |id: &IdentityHash| changed.iter().any(|unit| unit.instance_id() == id);
        if position.pending_combat.as_ref().is_some_and(|pending| {
            moved(&pending.attacker_instance_id)
                || pending
                    .original_target
                    .as_ref()
                    .is_some_and(|target| moved(target.instance_id()))
                || pending
                    .defenders
                    .iter()
                    .chain(&pending.combatants)
                    .any(|unit| moved(unit.instance_id()))
        }) {
            return Err(unresolved("while an attack names it"));
        }
        if position
            .pending_basic_movement
            .as_pending()
            .is_some_and(|pending| moved(&pending.source_instance_id))
            || position
                .pending_ranged_step
                .as_pending()
                .is_some_and(|pending| moved(&pending.source_instance_id))
        {
            return Err(unresolved("during its own move"));
        }
        let mut choice = position.pending_ability_choice.as_deref();
        while let Some(pending) = choice {
            if moved(&pending.frame.source.instance_id)
                || pending
                    .continuation
                    .as_ref()
                    .is_some_and(|continuation| continuation_names(continuation, &moved))
            {
                return Err(unresolved("while its choice waits"));
            }
            choice = pending.interrupted.as_deref();
        }
        if position.pending_damage_order.is_some()
            || position
                .pending_start_turn
                .as_ref()
                .is_some_and(|pending| pending.remaining_trigger_instance_ids.iter().any(&moved))
            || position
                .pending_trigger_order
                .as_deref()
                .is_some_and(|pending| waiting_order_names(pending, &moved))
        {
            return Err(unresolved("while its trigger or its damage waits"));
        }
        if position
            .pending_end_turn_aura
            .as_ref()
            .and_then(|pending| pending.after.as_ref())
            .is_some_and(|after| continuation_names(after, &moved))
        {
            return Err(unresolved("while its trigger or its damage waits"));
        }
        if position
            .pending_deathrites
            .as_ref()
            .and_then(|pending| pending.continuation.as_ref())
            .is_some_and(|continuation| continuation_names(continuation, &moved))
        {
            return Err(unresolved("while an unfinished action names it"));
        }
        Ok(())
    }
}

/// Whether triggers that wait for their order, or what follows them, name one of these minions.
fn waiting_order_names(
    pending: &PendingTriggerOrder,
    moved: &impl Fn(&IdentityHash) -> bool,
) -> bool {
    let batch = &pending.batch;
    [
        &batch.active_order,
        &batch.active_remaining,
        &batch.non_active_order,
        &batch.non_active_remaining,
        &batch.resolving,
    ]
    .into_iter()
    .flatten()
    .any(|trigger| moved(trigger.identity().source_instance_id))
        || pending
            .continuation
            .as_ref()
            .is_some_and(|continuation| continuation_names(continuation, moved))
}

/// Whether what resumes after the current deaths captured one of these minions' controllers.
fn continuation_names(
    continuation: &ResolutionContinuation,
    moved: &impl Fn(&IdentityHash) -> bool,
) -> bool {
    match continuation {
        // A fight between first and normal strikes reads each controller again, and an arrival
        // asks for its controller before its Genesis.
        ResolutionContinuation::FirstStrike(_)
        | ResolutionContinuation::EntryGenesis { .. }
        | ResolutionContinuation::TokenEntries(_)
        | ResolutionContinuation::PaidSummon(_)
        // These name a player, a site or a card that is not in the realm.
        | ResolutionContinuation::Blink(_)
        | ResolutionContinuation::EndTurn(_)
        | ResolutionContinuation::EndTurnProgramsComplete { .. }
        | ResolutionContinuation::EndTurnAuraDispel(_)
        | ResolutionContinuation::EndTurnStart(_)
        | ResolutionContinuation::StartTurnProgramsComplete
        | ResolutionContinuation::SiteGenesis(_)
        | ResolutionContinuation::SiteGenesisTail(_)
        | ResolutionContinuation::MagicResolved { .. } => false,
        ResolutionContinuation::StartTurnTriggerComplete { source_instance_id } => {
            moved(source_instance_id)
        }
        ResolutionContinuation::Effect(frame) => moved(&frame.source.instance_id),
        ResolutionContinuation::Genesis(trigger) => {
            moved(trigger.identity().source_instance_id)
        }
        ResolutionContinuation::LegacyGenesisTail { source, .. } => moved(source.instance_id()),
        ResolutionContinuation::DragProjectile(pending) => {
            moved(pending.shooter.instance_id()) || moved(pending.target.instance_id())
        }
        ResolutionContinuation::LeapAttack(pending) => moved(pending.ally.instance_id()),
        ResolutionContinuation::Sequence(steps) => {
            steps.iter().any(|step| continuation_names(step, moved))
        }
        ResolutionContinuation::TriggerBatch(pending) => waiting_order_names(pending, moved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Cell, Region};
    use crate::game::{
        BasicMovementPurpose, PendingBasicMovement, PendingField, Phase, SummonPlacement,
    };
    use crate::synthetic::selfplay_manifest_with;

    /// South's Mortal, then north's source: the Mortal is about to change sides.
    fn game() -> Game {
        let minion = |program: Option<Value>| {
            let mut card = json!({"cardType":"minion","attack":1,"defense":3,"manaCost":0,
                "subtypes":["Mortal"],"thresholds":{"earth":0,"fire":0,"water":0,"air":0}});
            if let Some(program) = program {
                card["staticProgram"] = program;
            }
            card
        };
        let encoded = selfplay_manifest_with(7, |manifest| {
            manifest["cards"] = json!({
                "avatar":{"cardType":"avatar","attack":1,"defense":1,"life":20,"drawSpell":false},
                "site":{"cardType":"site","elements":["earth"]},
                "king":minion(Some(json!({"effects":[{"op":"gain-control","recipients":
                    {"area":{"realm":{}},"kind":"minion","subtype":"Mortal"}}]}))),
                "mortal":minion(None),
            });
            let deck = |spell: &str| json!({"avatar":"avatar","atlas":vec!["site";6],"spellbook":vec![spell;6]});
            manifest["decks"] = json!({"north":deck("king"),"south":deck("mortal")});
        });
        let mut game = Game::from_manifest_json(&encoded).unwrap();
        game.position.phase = Phase::Main;
        for (player, controller) in [(1, Seat::South), (0, Seat::North)] {
            let card = game.position.players[player].hand_spellbook[0].clone();
            let instance_id = card.instance_id.clone();
            let unit = SummonPlacement {
                card,
                controller,
                lance_count: 0,
                location: Cell::parse("C2").unwrap(),
                occupied_cells: None,
                region: Region::Surface,
                stealthed: false,
                warded: false,
            };
            game.position.units.push(unit.into_unit());
            game.record_arrival(&instance_id).unwrap();
        }
        game
    }

    fn settle(game: &mut Game) -> Result<bool, GameError> {
        let mut events = Vec::new();
        game.settle_continuous_control(&mut OutcomeLog::Record(&mut events))
    }

    #[test]
    fn deaths_are_not_checked_before_control_settles() {
        let mut game = game();
        assert!(matches!(
            game.static_power_death_ids(),
            Err(GameError::UnsupportedMechanic(_))
        ));
        assert!(settle(&mut game).unwrap());
        assert_eq!(game.position.units[0].controller, Seat::North);
        assert!(game.static_power_death_ids().unwrap().is_empty());
        assert!(!settle(&mut game).unwrap());
    }

    #[test]
    fn a_minion_does_not_change_sides_during_its_own_move() {
        let mut game = game();
        game.position.pending_basic_movement = PendingField::Pending(PendingBasicMovement {
            path: Vec::new(),
            path_index: 0,
            purpose: BasicMovementPurpose::MoveAndAttack,
            ranged_strike_used: false,
            seat: Seat::South,
            source_instance_id: game.position.units[0].card.instance_id.clone(),
        });
        let error = settle(&mut game).unwrap_err().to_string();
        assert!(error.contains("during its own move"), "{error}");
        assert_eq!(game.position.units[0].controller, Seat::South);
    }
}
