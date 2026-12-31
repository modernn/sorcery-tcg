//! "When it enters a place": who watches, what counts as entering, and when the triggers go.
//!
//! Every move of a minion passes [`Game::record_entry`], which only notes what is due. The owner
//! of the move lets it go with [`Game::begin_waiting_entries`] once the step has settled, so a
//! trigger on the way resolves before the next step and one at the end before the attack.

use super::effect::{EffectFrame, RealmReference};
use super::triggers::GenesisTrigger;
use super::{
    AbilityEntry, CardFacts, Cell, Game, GameError, IdentityHash, OutcomeLog, UnitTarget, Value,
    json,
};

/// One corner a minion has entered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PlaceEntry {
    unit: RealmReference,
    cell: Cell,
    /// Whether the minion had its ability then.
    triggered: bool,
}

impl PlaceEntry {
    pub(super) fn value(&self) -> Value {
        json!({"unit": self.unit.value(), "cell": self.cell, "triggered": self.triggered})
    }
}

fn unresolved(what: &str) -> GameError {
    GameError::UnsupportedMechanic(format!("{what} is unresolved"))
}

impl Game {
    /// Notes the triggers of a minion that now covers squares outside `before`. Another layer of
    /// a square it already covered is not a new place.
    pub(super) fn record_entry(
        &mut self,
        instance_id: &IdentityHash,
        before: &[Cell],
    ) -> Result<(), GameError> {
        if !self.rules.has_place_entry {
            return Ok(());
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let card_id = unit.card.card_id;
        if !self.watches_corners(card_id) {
            return Ok(());
        }
        let corners: Vec<_> = Self::unit_occupied_cells(unit)
            .iter()
            .copied()
            .filter(|cell| cell.is_realm_corner() && !before.contains(cell))
            .collect();
        let reference = RealmReference::from_card(&unit.card);
        let triggered = !self.minion_abilities_lost(unit);
        let target = UnitTarget::Minion {
            instance_id: instance_id.clone(),
            seat: unit.controller,
        };
        for cell in corners {
            let earlier = self
                .position
                .place_entries
                .iter()
                .find(|entry| entry.unit.instance_id() == instance_id && entry.cell == cell);
            match earlier {
                Some(entry) if entry.triggered && entry.unit == reference => continue,
                // The rules do not say whether it remembers corners from before it left, or
                // uses one up while it has no abilities.
                Some(_) if triggered => {
                    return Err(unresolved(
                        "entering a corner again after losing the ability",
                    ));
                }
                _ => {}
            }
            self.position.place_entries.push(PlaceEntry {
                unit: reference.clone(),
                cell,
                triggered,
            });
            if !triggered {
                continue;
            }
            let waiting = |trigger: &GenesisTrigger| {
                matches!(trigger, GenesisTrigger::Compiled(frame)
                    if frame.source.instance_id == *instance_id)
            };
            if self.position.waiting_entries.iter().any(waiting) {
                return Err(unresolved(
                    "entering a second place before the first trigger",
                ));
            }
            let source = self.unit_effect_source(&target)?;
            let frame =
                self.effect_frame(card_id, AbilityEntry::EntersPlace, source, None, None, None)?;
            self.position
                .waiting_entries
                .push(GenesisTrigger::Compiled(frame));
        }
        Ok(())
    }

    fn watches_corners(&self, card_id: super::CardId) -> bool {
        matches!(&self.rules.cards[usize::from(card_id.0)].facts,
            CardFacts::Minion(facts) if facts.at_enters_place.is_some())
    }

    /// The rules do not say whether a unit enters the square its site moves to.
    pub(super) fn refuse_carried_entry(
        &self,
        carried: &[IdentityHash],
        cell: Cell,
    ) -> Result<(), GameError> {
        let watched = cell.is_realm_corner()
            && self.position.units.iter().any(|unit| {
                carried.contains(&unit.card.instance_id) && self.watches_corners(unit.card.card_id)
            });
        if watched {
            return Err(unresolved("entering a place along with a moving site"));
        }
        Ok(())
    }

    /// A move of several steps that is stored without its way cannot say which corner it passed.
    pub(super) fn refuse_unseen_entry(
        &self,
        target: &UnitTarget,
        from: Cell,
        to: Cell,
    ) -> Result<(), GameError> {
        let UnitTarget::Minion { instance_id, .. } = target else {
            return Ok(());
        };
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return Ok(());
        };
        let next = |cell: Cell| cell.bordering(true).chain(cell.diagonals(true));
        let passes = next(from).any(|middle| {
            middle.is_realm_corner() && middle != to && next(middle).any(|cell| cell == to)
        });
        if self.watches_corners(unit.card.card_id)
            && (passes || unit.occupied_cells.is_some())
            && from != to
        {
            return Err(unresolved("a corner on an unrecorded way"));
        }
        Ok(())
    }

    /// Fights and strikes that directly follow a move leave no moment for its triggers yet.
    pub(super) fn refuse_waiting_entries(&self) -> Result<(), GameError> {
        if self.position.waiting_entries.is_empty() {
            Ok(())
        } else {
            Err(unresolved(
                "an entry trigger before the strikes of the same move",
            ))
        }
    }

    /// Lets the triggers of the last step go. Returns whether something waits now.
    pub(super) fn begin_waiting_entries(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        if self.position.waiting_entries.is_empty() || self.resolution_is_paused() {
            return Ok(self.resolution_is_paused());
        }
        // The batch takes everything that waits.
        self.begin_genesis_triggers(Vec::new(), outcomes)?;
        Ok(self.resolution_is_paused())
    }

    fn resolution_is_paused(&self) -> bool {
        self.position.pending_damage_order.is_some()
            || self.position.pending_deathrites.is_some()
            || self.position.pending_trigger_order.is_some()
            || self.position.pending_ability_choice.is_some()
    }

    /// Whether a program lets entry triggers go before its next operation.
    pub(super) fn entries_wait_for(&self, frame: &EffectFrame) -> bool {
        !self.position.waiting_entries.is_empty() && frame.entry != AbilityEntry::Entry
    }
}
