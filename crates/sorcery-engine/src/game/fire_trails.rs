//! Units that burn what they leave behind: every location a move leaves is noted, and the damage
//! comes once the whole move is over.

use super::effect::{EffectFrame, EffectSource, RealmReference};
use super::triggers::GenesisTrigger;
use super::{
    CardId, Cell, Game, GameError, IdentityHash, Location, OutcomeLog, Region, Seat, Value, json,
    seat_index,
};
use crate::ability::UnitSet;

/// One spell's hold on one unit, until the end of the turn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FireTrail {
    unit: RealmReference,
    card_id: CardId,
    source: EffectSource,
    amount: u8,
    /// The locations the current move has left so far, each once.
    left: Vec<Location>,
}

impl FireTrail {
    pub(super) fn value(&self) -> Value {
        json!({"unit": self.unit.value(), "source": self.source.value(), "amount": self.amount,
            "left": self.left})
    }
}

impl Game {
    pub(super) fn op_fire_trail(
        &mut self,
        frame: &EffectFrame,
        amount: u8,
    ) -> Result<(), GameError> {
        if self.effect_recipients(frame, UnitSet::Chosen)?.is_empty() {
            return Ok(());
        }
        let unit = frame.chosen.clone().ok_or(GameError::IllegalAction)?;
        self.position.fire_trails.push(FireTrail {
            unit,
            card_id: frame.card_id,
            source: frame.source.clone(),
            amount,
            left: Vec::new(),
        });
        Ok(())
    }

    /// Notes the locations a minion no longer covers. Another layer of a square is another one.
    pub(super) fn record_minion_trail(
        &mut self,
        instance_id: &IdentityHash,
        before: (Region, &[Cell]),
    ) {
        if self.position.fire_trails.is_empty() {
            return;
        }
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return;
        };
        let (region, cells) = before;
        let covered = Self::unit_occupied_cells(unit);
        let left: Vec<_> = cells
            .iter()
            .filter(|cell| unit.region != region || !covered.contains(cell))
            .map(|cell| Location {
                cell: *cell,
                region,
            })
            .collect();
        let card = unit.card.clone();
        self.extend_trails(|unit| unit.matches(&card), &left);
    }

    /// Notes every square an Avatar left on a way that ends at the last of `path`.
    pub(super) fn record_avatar_trail(&mut self, seat: Seat, path: &[Location]) {
        let card = self.position.players[seat_index(seat)].avatar.card.clone();
        let left = &path[..path.len().saturating_sub(1)];
        self.extend_trails(|unit| unit.matches(&card), left);
    }

    fn extend_trails(&mut self, burns: impl Fn(&RealmReference) -> bool, left: &[Location]) {
        for trail in &mut self.position.fire_trails {
            if burns(&trail.unit) {
                for location in left {
                    if !trail.left.contains(location) {
                        trail.left.push(*location);
                    }
                }
            }
        }
    }

    /// Lets every trail of a finished move burn with the other triggers that wait. A walk that
    /// still has steps to go keeps its trail, unless the unit is gone.
    pub(super) fn release_fire_trails(&mut self) -> Result<(), GameError> {
        if self
            .position
            .fire_trails
            .iter()
            .all(|trail| trail.left.is_empty())
        {
            return Ok(());
        }
        let walking = self
            .position
            .pending_basic_movement
            .as_pending()
            .filter(|walk| walk.path_index + 1 < walk.path.len())
            .map(|walk| walk.source_instance_id.clone());
        for index in 0..self.position.fire_trails.len() {
            let trail = &self.position.fire_trails[index];
            let present = self.realm_reference_exists(&trail.unit);
            if trail.left.is_empty()
                || present && walking.as_ref() == Some(trail.unit.instance_id())
            {
                continue;
            }
            if trail.left.iter().any(|left| left.region != Region::Void)
                && !trail
                    .left
                    .iter()
                    .all(|left| self.location_exists_in_region(left.cell, left.region))
            {
                return Err(GameError::UnsupportedMechanic(
                    "a fire trail over terrain that changed is unresolved".to_owned(),
                ));
            }
            let trail = &mut self.position.fire_trails[index];
            let burning = GenesisTrigger::FireTrail {
                card_id: trail.card_id,
                source: trail.source.clone(),
                locations: std::mem::take(&mut trail.left),
                amount: trail.amount,
            };
            self.position.waiting_entries.push(burning);
        }
        Ok(())
    }

    /// Whether a unit has burning ground behind it that has not hurt anyone yet.
    pub(super) fn fire_trail_waits(&self) -> bool {
        self.position
            .fire_trails
            .iter()
            .any(|trail| !trail.left.is_empty())
    }

    pub(super) fn resolve_fire_trail(
        &mut self,
        source: &EffectSource,
        locations: &[Location],
        amount: u8,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let mut targets = Vec::new();
        for location in locations {
            for target in self.units_at_location(*location) {
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
        }
        if targets.is_empty() {
            return Ok(());
        }
        let casualties = self.apply_area_damage(
            targets,
            amount.into(),
            source.damage,
            ("fire-trail-damage-allocated", &source.instance_id),
            outcomes,
        )?;
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                self.position.phase,
                self.position.decision_seat,
                outcomes,
            )?;
        }
        Ok(())
    }
}
