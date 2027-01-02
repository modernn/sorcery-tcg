//! What casting a spell does to the unit that cast it.
use super::effect::RealmReference;
#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Records that a unit cast a spell. It has interacted at once, but it keeps its Stealth
    /// until the whole spell has resolved. Whether it loses a Stealth that the spell itself gave
    /// it is not settled; it does, as with any other mark it has then.
    pub(super) fn record_spellcast(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        let turn = Some(self.position.turn_number);
        match kind {
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                avatar.last_interacted_turn = turn;
            }
            UnitKind::Minion => {
                let unit = self
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
                    .ok_or(GameError::IllegalAction)?;
                unit.last_interacted_turn = turn;
                let caster = RealmReference::from_card(&unit.card);
                if !self.position.unresolved_casters.contains(&caster) {
                    self.position.unresolved_casters.push(caster);
                }
            }
        }
        self.note_spellcast(instance_id)
    }

    /// Ends the Stealth of those whose spells have resolved, Deathrites and choices included.
    /// A caster that left the realm meanwhile is another object if it returned.
    pub(super) fn end_spellcast_stealth(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() {
            self.position.unresolved_casters.clear();
        }
        if self.position.unresolved_casters.is_empty()
            || self.position.phase != Phase::Main
            || self.position.pending_deathrites.is_some()
            || self.position.pending_damage_order.is_some()
            || self.position.pending_trigger_order.is_some()
            || self.position.pending_ability_choice.is_some()
            || self.position.after_genesis_answer.is_some()
        {
            return Ok(());
        }
        for caster in std::mem::take(&mut self.position.unresolved_casters) {
            if let Some((kind, seat)) = self.referenced_unit(&caster) {
                self.record_unit_interaction(kind, seat, caster.instance_id(), outcomes)?;
            }
        }
        self.settle_continuous_control(outcomes)?;
        self.settle_region_occupancy(outcomes)?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        self.settle_static_power_deaths(outcomes)
    }
}
