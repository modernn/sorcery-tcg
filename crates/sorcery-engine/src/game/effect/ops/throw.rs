//! Throwing a chosen unit to a chosen site.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet, UnitTarget,
};
use super::pull::unit_target;
use crate::game::{Location, Region, SquareArea, UnitKind, json};

impl Game {
    /// Moves the chosen unit onto the chosen site. Nobody steps, so only what keeps a flying unit
    /// out of the site matters.
    pub(in crate::game) fn op_throw(
        &mut self,
        frame: &mut EffectFrame,
        recipients: UnitSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, recipients)?.pop()
        else {
            return Ok(());
        };
        let Some(cell) = frame
            .chosen_site
            .as_ref()
            .and_then(|site| self.site_destination_cell(site))
        else {
            return Ok(());
        };
        let target = unit_target(instance_id.clone(), kind, seat);
        let from = self.unit_target_location(&target)?;
        if self.minion_holds_fast(&instance_id)
            || self.forced_move_barred(&target, cell, &frame.source.instance_id)
        {
            return Ok(());
        }
        let landing = Location {
            cell,
            region: Region::Surface,
        };
        let Some(area) = self.lone_arrival(&target, landing)? else {
            return Ok(());
        };
        let to = Location {
            cell: area.map_or(cell, |area| area[0]),
            region: Region::Surface,
        };
        if kind == UnitKind::Avatar {
            self.move_unit_target_to(&target, to, outcomes)?;
        } else {
            let left = self.minion_occupied_site_incarnations(&instance_id)?;
            self.relocate_minion(&instance_id, to, area)?;
            self.apply_minion_site_entry_effect_group(
                std::iter::once((&instance_id, left.as_slice())),
                outcomes,
            )?;
        }
        let source = &frame.source.instance_id;
        outcomes.push("unit-thrown", || {
            json!({"from": from, "seat": seat, "sourceInstanceId": source,
                "targetInstanceId": instance_id, "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    /// Where it lands, or nothing when it may not land there or does not have to move.
    #[expect(
        clippy::option_option,
        reason = "the outer option says whether it moves, the inner one is its footprint"
    )]
    pub(super) fn lone_arrival(
        &self,
        target: &UnitTarget,
        landing: Location,
    ) -> Result<Option<Option<SquareArea>>, GameError> {
        let cell = landing.cell;
        let occupied = self.unit_target_occupied_cells(target)?.to_vec();
        if occupied.contains(&cell) && self.unit_target_location(target)?.region == landing.region {
            return Ok(None);
        }
        let power = self.unit_target_entry_power(target)?;
        let mut arrivals: Vec<_> = self
            .teleport_destination_areas(&occupied, landing, self.unit_target_joined_edges(target))
            .into_iter()
            .filter(|area| {
                let cells = area
                    .as_ref()
                    .map_or(std::slice::from_ref(&cell), |area| area.as_slice());
                self.teleport_cells_allowed(&occupied, cells, landing.region, target.seat(), power)
            })
            .collect();
        if arrivals.len() > 1 {
            return Err(GameError::UnsupportedMechanic(
                "a large unit moved where it could land in several ways is unresolved".to_owned(),
            ));
        }
        Ok(arrivals.pop())
    }
}
