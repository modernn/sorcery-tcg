//! Teleporting the declared target to the source.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet, UnitTarget,
};
use crate::ability::SpatialRelation;
use crate::game::choices::AbilityChoiceSpec;
use crate::game::{Location, SquareArea, UnitKind};

/// A legal place to arrive: the location, and every square of a large unit.
type Arrival = (Location, Option<SquareArea>);

impl Game {
    /// Moves the target to the source, or says that a large one can arrive in several ways and
    /// its controller must be asked. It is forced, so it asks nothing of the unit's own movement.
    pub(in crate::game) fn op_teleport(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let arrivals = self.teleport_arrivals(frame)?;
        match arrivals[..] {
            [] => {}
            [arrival] => self.teleport_target(frame, arrival, outcomes)?,
            // A choice is named by its first square, which a unit joined top to bottom can share
            // between two places.
            _ if arrivals.iter().enumerate().any(|(index, (location, _))| {
                arrivals[..index].iter().any(|(other, _)| other == location)
            }) =>
            {
                return Err(GameError::UnsupportedMechanic(
                    "two arrivals of a large unit with the same first square are not told apart"
                        .to_owned(),
                ));
            }
            _ => return Ok(true),
        }
        Ok(false)
    }

    /// Where the target could arrive now; nowhere when it may not enter. A large unit that is
    /// partly there already may stay as it stands or turn around that square.
    fn teleport_arrivals(&self, frame: &EffectFrame) -> Result<Vec<Arrival>, GameError> {
        let Some(target) = self.teleported_minion(frame)? else {
            return Ok(Vec::new());
        };
        let Some(reference) = frame
            .source
            .realm
            .as_ref()
            .filter(|reference| self.referenced_unit(reference).is_some())
        else {
            return Ok(Vec::new());
        };
        let (region, cells) = self.referenced_geometry(reference)?;
        let [cell] = cells[..] else {
            return Err(GameError::UnsupportedMechanic(
                "a teleport to a source on several locations is unresolved".to_owned(),
            ));
        };
        let destination = Location { cell, region };
        let occupied = self.unit_target_occupied_cells(&target)?.to_vec();
        let power = self.unit_target_entry_power(&target)?;
        Ok(self
            .teleport_destination_areas(
                &occupied,
                destination,
                self.unit_target_joined_edges(&target),
            )
            .into_iter()
            .filter(|area| {
                let cells = area
                    .as_ref()
                    .map_or(std::slice::from_ref(&cell), |area| area.as_slice());
                self.teleport_cells_allowed(&occupied, cells, region, target.seat(), power)
            })
            .map(|area| {
                let cell = area.map_or(cell, |area| area[0]);
                (Location { cell, region }, area)
            })
            .collect())
    }

    /// Whether the target could now end up on other squares than it stands on.
    pub(in crate::game) fn teleport_moves_target(
        &self,
        frame: &EffectFrame,
    ) -> Result<bool, GameError> {
        let Some(target) = self.teleported_minion(frame)? else {
            return Ok(false);
        };
        if self.minion_resists_teleport(target.instance_id()) {
            return Ok(false);
        }
        let from = self.unit_target_location(&target)?;
        let occupied = self.unit_target_occupied_cells(&target)?;
        Ok(self
            .teleport_arrivals(frame)?
            .iter()
            .any(|(location, area)| {
                location.region != from.region
                    || area
                        .as_ref()
                        .map_or(*location != from, |area| area.as_slice() != &occupied[..])
            }))
    }

    fn teleported_minion(&self, frame: &EffectFrame) -> Result<Option<UnitTarget>, GameError> {
        Ok(self
            .effect_recipients(frame, UnitSet::Target)?
            .pop()
            .filter(|(_, kind, _)| *kind == UnitKind::Minion)
            .map(|(instance_id, _, seat)| UnitTarget::Minion { instance_id, seat }))
    }

    fn teleport_target(
        &mut self,
        frame: &mut EffectFrame,
        (location, area): Arrival,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target = self
            .teleported_minion(frame)?
            .ok_or(GameError::IllegalAction)?;
        if self.teleport_unit(
            &target,
            location,
            area,
            None,
            &frame.source.instance_id,
            outcomes,
        )? {
            // Everything that follows from arriving settles before the next operation.
            frame.pending_settlement = Some(EffectSettlement::Region);
        }
        Ok(())
    }

    /// The places offered while the controller decides how a large target arrives. Each is named
    /// by its first square, where the unit then counts as standing.
    pub(in crate::game) fn teleport_choices(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Location>, GameError> {
        Ok(self
            .teleport_arrivals(frame)?
            .into_iter()
            .map(|(location, _)| location)
            .collect())
    }

    pub(in crate::game) fn answer_teleport_choice(
        &mut self,
        frame: &mut EffectFrame,
        location: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let arrival = self
            .teleport_arrivals(frame)?
            .into_iter()
            .find(|(offered, _)| *offered == location)
            .ok_or(GameError::IllegalAction)?;
        self.teleport_target(frame, arrival, outcomes)
    }

    pub(in crate::game) fn begin_teleport_choice(
        &mut self,
        frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.begin_ability_location_choice(frame, AbilityChoiceSpec::TeleportPlace, outcomes)
    }

    fn source_unit(&self, frame: &EffectFrame) -> Result<Option<UnitTarget>, GameError> {
        Ok(self
            .effect_recipients(frame, UnitSet::Source)?
            .pop()
            .map(|(instance_id, kind, seat)| super::pull::unit_target(instance_id, kind, seat)))
    }

    /// Every other place in its own layer the source could teleport to.
    pub(in crate::game) fn source_teleport_places(
        &self,
        frame: &EffectFrame,
        to: crate::ability::SourceSitesRelation,
    ) -> Result<Vec<Location>, GameError> {
        let Some(unit) = self.source_unit(frame)? else {
            return Ok(Vec::new());
        };
        if self.minion_resists_teleport(unit.instance_id()) {
            return Ok(Vec::new());
        }
        let &[cell] = self.unit_target_occupied_cells(&unit)? else {
            return Err(GameError::UnsupportedMechanic(
                "a large unit that teleports itself is unresolved".to_owned(),
            ));
        };
        let region = self.unit_target_location(&unit)?.region;
        let power = self.unit_target_entry_power(&unit)?;
        let relation = match to {
            crate::ability::SourceSitesRelation::Adjacent => SpatialRelation::Adjacent,
            crate::ability::SourceSitesRelation::Nearby => SpatialRelation::Nearby,
        };
        let mut places = self.selected_locations(region, &[cell], relation);
        places.retain(|place| {
            place.cell != cell
                && place.region == region
                && self.teleport_cells_allowed(&[cell], &[place.cell], region, unit.seat(), power)
        });
        Ok(places)
    }

    pub(in crate::game) fn answer_source_teleport(
        &mut self,
        frame: &mut EffectFrame,
        location: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self.source_unit(frame)?.ok_or(GameError::IllegalAction)?;
        let source = frame.source.instance_id.clone();
        if self.teleport_unit(&unit, location, None, None, &source, outcomes)? {
            frame.pending_settlement = Some(EffectSettlement::Region);
        }
        Ok(())
    }
}
