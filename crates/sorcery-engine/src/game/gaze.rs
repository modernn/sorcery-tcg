//! Minions that disable every other minion at rest on their own location and the next one forward.
//!
//! A minion stops being at rest when it enters, moves, is moved, casts, defends, intercepts or uses
//! an ability, and is at rest again once all of that is resolved and nothing waits for an answer.
//! Who is disabled is worked out at every settlement and kept, because of two gazes that meet the
//! one that already has the other keeps it. Otherwise the one that is not at rest wins, and between
//! two at rest the one that arrived first. Only games with such a minion keep any of this.

use super::effect::RealmReference;
use super::{
    ActionDescriptor, CardDefinition, CardFacts, DisableEffect, Game, GameError, IdentityHash,
    OutcomeLog, Phase, Seat, UnitPosition, Value, json,
};

/// What the gazes in the realm do now.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Gazes {
    /// Every minion in the order it arrived, and whether it is at rest.
    minions: Vec<(RealmReference, bool)>,
    /// Each disabled minion with one that disables it.
    disabled: Vec<(RealmReference, RealmReference)>,
}

impl Gazes {
    pub(super) fn value(&self) -> Value {
        json!({
            "disabled": self.disabled.iter().map(|(unit, source)| {
                json!({"source": source.value(), "unit": unit.value()})
            }).collect::<Vec<_>>(),
            "minions": self.minions.iter().map(|(unit, at_rest)| {
                json!({"atRest": at_rest, "unit": unit.value()})
            }).collect::<Vec<_>>(),
        })
    }
}

/// Bounds the settling loop: whoever is disabled can change who controls whom.
const MAX_GAZE_PASSES: usize = 8;

impl Game {
    /// Whether a gaze disables the minion now.
    pub(super) fn gazed_at(&self, unit: &UnitPosition) -> bool {
        self.position.gazes.as_ref().is_some_and(|gazes| {
            gazes.disabled.iter().any(|(minion, source)| {
                minion.matches(&unit.card)
                    && self
                        .position
                        .units
                        .iter()
                        .any(|other| source.matches(&other.card))
            })
        })
    }

    /// The minion did something or was moved, which also frees it from a gaze for now.
    pub(super) fn end_rest(&mut self, instance_id: &IdentityHash) {
        if let Some(gazes) = &mut self.position.gazes {
            for (minion, at_rest) in &mut gazes.minions {
                *at_rest &= minion.instance_id() != instance_id;
            }
            gazes
                .disabled
                .retain(|(minion, _)| minion.instance_id() != instance_id);
        }
    }

    /// An effect takes a minion to another layer of the squares it is on.
    pub(super) fn sink_minion(&mut self, unit_index: usize, region: crate::board::Region) {
        let unit = &mut self.position.units[unit_index];
        let (instance_id, layer) = (unit.card.instance_id.clone(), unit.region);
        unit.region = region;
        let cells = Self::unit_occupied_cells(unit).to_vec();
        self.end_rest(&instance_id);
        self.record_minion_trail(&instance_id, (layer, &cells));
    }

    /// Casting and using an ability end the rest of whoever does it.
    pub(super) fn end_rest_of_actor(&mut self, descriptor: &ActionDescriptor) {
        if self.position.gazes.is_none() {
            return;
        }
        let Ok(value) = serde_json::to_value(descriptor) else {
            return;
        };
        let kind = value["kind"].as_str().unwrap_or_default();
        let unit = kind.starts_with("activate") || kind == "defend" || kind == "intercept";
        for (field, counts) in [
            ("casterInstanceId", true),
            ("sourceInstanceId", kind.starts_with("activate")),
            ("unitInstanceId", unit),
            ("shooterInstanceId", true),
        ] {
            let actor = self
                .position
                .units
                .iter()
                .find(|unit| counts && value[field] == json!(unit.card.instance_id))
                .map(|unit| unit.card.instance_id.clone());
            if let Some(actor) = actor {
                self.end_rest(&actor);
            }
        }
    }

    /// Works out again who is disabled by a gaze.
    pub(super) fn settle_gazes(&mut self) {
        let Some(mut gazes) = self.position.gazes.take() else {
            return;
        };
        let units = &self.position.units;
        gazes
            .minions
            .retain(|(minion, _)| units.iter().any(|unit| minion.matches(&unit.card)));
        for unit in units {
            if !gazes
                .minions
                .iter()
                .any(|(minion, _)| minion.matches(&unit.card))
            {
                gazes
                    .minions
                    .push((RealmReference::from_card(&unit.card), false));
            }
        }
        // In arrival order; what else disables a minion is asked while no gaze counts.
        let found: Vec<(&UnitPosition, bool)> = gazes
            .minions
            .iter()
            .filter_map(|(minion, at_rest)| {
                let unit = units.iter().find(|unit| minion.matches(&unit.card))?;
                let defends = self.position.pending_combat.as_ref().is_some_and(|combat| {
                    combat
                        .defenders
                        .iter()
                        .any(|defender| *defender.instance_id() == unit.card.instance_id)
                });
                let still =
                    *at_rest && !defends && !self.minion_cannot_be_disabled(&unit.card.instance_id);
                Some((unit, still))
            })
            .collect();
        let was_disabled = |unit: &UnitPosition| {
            gazes
                .disabled
                .iter()
                .any(|(minion, _)| minion.matches(&unit.card))
        };
        let reaches = |source: usize, target: usize| {
            source != target
                && found[target].1
                && self.gaze_reaches(found[source].0, found[target].0)
        };
        let mut open: Vec<usize> = (0..found.len())
            .filter(|index| {
                let unit = found[*index].0;
                let facts = self.minion_facts_of(unit);
                (facts.disables_resting_minions_ahead || gazes_beside(facts))
                    && !unit.death_marked
                    && !self.minion_abilities_lost(unit)
            })
            .collect();
        // The one that already has the other comes first, then the older one.
        open.sort_by_key(|index| was_disabled(found[*index].0));
        let mut active: Vec<usize> = Vec::new();
        while !open.is_empty() {
            open.retain(|index| !active.iter().any(|source| reaches(*source, *index)));
            let free = open
                .iter()
                .position(|index| !open.iter().any(|source| reaches(*source, *index)))
                .unwrap_or(0);
            if free < open.len() {
                active.push(open.remove(free));
            }
        }
        let mut disabled = Vec::new();
        for (index, (unit, _)) in found.iter().enumerate() {
            if let Some(source) = active.iter().find(|source| reaches(**source, index)) {
                disabled.push((
                    RealmReference::from_card(&unit.card),
                    RealmReference::from_card(&found[*source].0.card),
                ));
            }
        }
        // A site that keeps its minions disabled keeps them so when the gaze goes.
        let kept: Vec<(IdentityHash, IdentityHash, Seat)> = gazes
            .disabled
            .iter()
            .filter(|(minion, _)| !disabled.iter().any(|(other, _)| other == minion))
            .filter_map(|(minion, source)| {
                let unit = units.iter().find(|unit| minion.matches(&unit.card))?;
                self.disable_keeper(unit)?;
                Some((
                    unit.card.instance_id.clone(),
                    source.instance_id().clone(),
                    unit.controller,
                ))
            })
            .collect();
        gazes.disabled = disabled;
        for (instance_id, source_instance_id, expires_at_seat) in kept {
            if let Some(unit) = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == instance_id)
            {
                unit.disable_effects.push(DisableEffect {
                    expires_at_seat,
                    overstayed: true,
                    source_instance_id,
                });
            }
        }
        self.position.gazes = Some(gazes);
    }

    /// The source's own location, and the next one forward as its controller looks at the realm.
    /// For some, every location beside its own instead.
    fn gaze_reaches(&self, source: &UnitPosition, target: &UnitPosition) -> bool {
        if gazes_beside(self.minion_facts_of(source)) {
            return source.region == target.region
                && Self::footprints_here_or_bordering(
                    Self::unit_occupied_cells(source),
                    Self::unit_occupied_cells(target),
                );
        }
        source.region == target.region
            && Self::unit_occupied_cells(source).iter().any(|from| {
                Self::unit_occupied_cells(target).iter().any(|cell| {
                    let ahead = match source.controller {
                        Seat::North => from.rank_index() - cell.rank_index(),
                        Seat::South => cell.rank_index() - from.rank_index(),
                    };
                    from.file_index() == cell.file_index() && (ahead == 0 || ahead == 1)
                })
            })
    }

    /// Once everything is resolved every minion is at rest again, and the gazes find them so.
    pub(super) fn rest_minions(&mut self, outcomes: &mut OutcomeLog<'_>) -> Result<(), GameError> {
        for _ in 0..MAX_GAZE_PASSES {
            let position = &self.position;
            if position.gazes.is_none()
                || !matches!(position.phase, Phase::Main | Phase::Draw)
                || position.pending_deathrites.is_some()
                || position.pending_trigger_order.is_some()
                || position.pending_ability_choice.is_some()
                || position.pending_damage_order.is_some()
                || position.pending_combat.is_some()
                || position.terminal.is_some()
            {
                return Ok(());
            }
            self.settle_gazes();
            if let Some(gazes) = &mut self.position.gazes {
                for (_, at_rest) in &mut gazes.minions {
                    *at_rest = true;
                }
            }
            let before = self.position.gazes.clone();
            self.settle_gazes();
            self.settle_consequences(outcomes)?;
            if self.position.gazes == before {
                return Ok(());
            }
        }
        Err(GameError::UnsupportedMechanic(
            "gazes that never settle".to_owned(),
        ))
    }
}

fn gazes_beside(facts: &crate::facts::MinionFacts) -> bool {
    facts
        .static_program
        .as_deref()
        .is_some_and(|program| program.has_special(crate::ability::StaticSpecial::GazeBeside))
}

pub(super) fn has_gazes(cards: &[CardDefinition]) -> bool {
    cards.iter().any(|card| {
        matches!(&card.facts, CardFacts::Minion(facts) if facts.disables_resting_minions_ahead
            || gazes_beside(facts))
    })
}

/// A minion whose own disability depends on who else is active would need both answers at once.
pub(super) fn ensure_gazes_supported(cards: &[CardDefinition]) -> Result<(), GameError> {
    if !has_gazes(cards) {
        return Ok(());
    }
    for card in cards {
        if matches!(&card.facts, CardFacts::Minion(facts)
            if facts.disabled_unless_adjacent_allied_spellcaster
                || (facts.disables_resting_minions_ahead || gazes_beside(facts))
                    && (facts.occupies_square_area_two || facts.occupies_outer_squares))
        {
            return Err(GameError::UnsupportedMechanic(format!(
                "{} together with a gaze",
                card.id
            )));
        }
    }
    Ok(())
}
