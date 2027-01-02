//! Bringing the source up from under water.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitTarget};
use crate::game::{Location, Region, json};

impl Game {
    /// Where the source, still underground, can come up among the squares an enemy entered: a
    /// land site there that lets it in.
    pub(in crate::game) fn emerging_places(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Location>, GameError> {
        let Some(unit) = frame.source.realm.as_ref().and_then(|source| {
            self.position
                .units
                .iter()
                .find(|unit| source.matches(&unit.card))
        }) else {
            return Ok(Vec::new());
        };
        if unit.region != Region::Underground || self.minion_holds_fast(&unit.card.instance_id) {
            return Ok(Vec::new());
        }
        let power = self.minion_entry_power(unit)?;
        let mut places: Vec<_> = frame
            .entered_cells
            .iter()
            .filter(|cell| self.is_land_site(**cell))
            .map(|cell| Location {
                cell: *cell,
                region: Region::Surface,
            })
            .filter(|place| {
                place.cell == unit.location
                    || self.teleport_entry_allowed(*place, unit.controller, power)
            })
            .collect();
        places.sort_unstable_by_key(|place| place.cell);
        Ok(places)
    }

    pub(in crate::game) fn emerge_at(
        &mut self,
        frame: &mut EffectFrame,
        place: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = frame
            .source
            .realm
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| source.matches(&unit.card))
            .ok_or(GameError::IllegalAction)?;
        let target = UnitTarget::Minion {
            instance_id: unit.card.instance_id.clone(),
            seat: unit.controller,
        };
        if self.teleport_unit(
            &target,
            place,
            None,
            None,
            &frame.source.instance_id,
            outcomes,
        )? {
            frame.pending_settlement = Some(EffectSettlement::Region);
        }
        Ok(())
    }

    /// Surfaces the source of an ability and says whether it moved. All of it must be under
    /// water. The caller settles what follows.
    pub(in crate::game) fn op_surface(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(unit) = frame.source.realm.as_ref().and_then(|source| {
            self.position
                .units
                .iter()
                .find(|unit| source.matches(&unit.card))
        }) else {
            return Ok(false);
        };
        if unit.region != Region::Underwater
            || !Self::unit_occupied_cells(unit)
                .iter()
                .all(|cell| self.is_water_site(*cell))
        {
            return Ok(false);
        }
        let (instance_id, cell, seat) = (
            unit.card.instance_id.clone(),
            unit.location,
            unit.controller,
        );
        let surface = Location {
            cell,
            region: Region::Surface,
        };
        self.move_minion_to(&instance_id, surface, None, outcomes)?;
        outcomes.push("minion-surfaced", || {
            json!({
                "cell": cell,
                "instanceId": instance_id,
                "seat": seat,
                "sourceInstanceId": frame.source.instance_id,
            })
        });
        Ok(true)
    }
}
