//! Bringing the source up from under water.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::game::{Location, Region, json};

impl Game {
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
