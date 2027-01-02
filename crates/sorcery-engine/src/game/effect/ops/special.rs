//! Operations that only a card or two ask for.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet};
use super::forced_steps::square_toward;
use super::projectile::ShotDirection;
use super::pull::unit_target;
use crate::ability::Special;
use crate::action::ProjectileDirection;
use crate::board::Cell;
use crate::game::{ArtifactPlacement, Location, Region, Seat, UnitKind, UnitTarget, json};

impl Game {
    pub(in crate::game) fn op_special(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        match what {
            Special::PushAll => self.push_all(frame, outcomes),
            Special::SlideColumn => self.slide_column(frame, outcomes),
            Special::RecallChosen => self.recall_chosen(frame, outcomes),
            Special::HaulTarget => self.haul_target(frame, outcomes),
            Special::FaceForward => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                frame.shot = Some(ShotDirection {
                    origin: cells[0],
                    region,
                    direction: match frame.source.controller {
                        Seat::North => ProjectileDirection::South,
                        Seat::South => ProjectileDirection::North,
                    },
                });
                Ok(())
            }
            Special::Advance => self.advance_source(frame, outcomes),
            Special::BurrowSource => self.burrow_source(frame, outcomes),
            Special::HoldSite => {
                frame.held_site.clone_from(&frame.chosen_site);
                Ok(())
            }
            Special::SwapHeldSite => {
                let cells = [&frame.held_site, &frame.chosen_site].map(|site| {
                    site.as_ref()
                        .and_then(|site| self.site_destination_cell(site))
                });
                if let [Some(one), Some(other)] = cells {
                    self.exchange_sites(frame, one, other, outcomes);
                }
                Ok(())
            }
        }
    }

    fn chosen_direction(frame: &EffectFrame) -> Result<ProjectileDirection, GameError> {
        Ok(frame.shot.ok_or(GameError::IllegalAction)?.direction)
    }

    /// Carried artifacts go with their bearers; nothing is pushed into the void.
    fn push_all(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let units = self.every_unit(|place, _| place.region == Region::Surface)?;
        self.push_units(frame, units, direction, outcomes)?;
        for index in 0..self.position.artifacts.len() {
            let ArtifactPlacement::Loose {
                location,
                region: Region::Surface,
            } = self.position.artifacts[index].placement
            else {
                continue;
            };
            let Some(next) = square_toward(location, direction)
                .filter(|next| self.surface_location_exists(*next))
            else {
                continue;
            };
            let artifact = &mut self.position.artifacts[index];
            artifact.placement = ArtifactPlacement::Loose {
                location: next,
                region: Region::Surface,
            };
            let source = &frame.source.instance_id;
            outcomes.push("artifact-pushed", || {
                json!({"from": location, "instanceId": artifact.card.instance_id,
                    "sourceInstanceId": source, "to": next})
            });
        }
        Ok(())
    }

    fn slide_column(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let file = cells[0].file_index();
        let units = self.every_unit(|place, cells| {
            place.region != Region::Void
                && cells
                    .iter()
                    .any(|cell| cell.file_index() == file && self.is_land_site(*cell))
        })?;
        self.push_units(frame, units, direction, outcomes)
    }

    fn every_unit(
        &self,
        wanted: impl Fn(Location, &[Cell]) -> bool,
    ) -> Result<Vec<UnitTarget>, GameError> {
        let avatars = [Seat::North, Seat::South].map(|seat| UnitTarget::Avatar {
            instance_id: self.position.players[crate::game::seat_index(seat)]
                .avatar
                .card
                .instance_id
                .clone(),
            seat,
        });
        let minions = self.position.units.iter().map(|unit| UnitTarget::Minion {
            instance_id: unit.card.instance_id.clone(),
            seat: unit.controller,
        });
        let mut found = Vec::new();
        for unit in avatars.into_iter().chain(minions) {
            if wanted(
                self.unit_target_location(&unit)?,
                self.unit_target_occupied_cells(&unit)?,
            ) {
                found.push(unit);
            }
        }
        Ok(found)
    }

    fn push_units(
        &mut self,
        frame: &mut EffectFrame,
        units: Vec<UnitTarget>,
        direction: ProjectileDirection,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let carried = units
            .into_iter()
            .map(|unit| match unit {
                UnitTarget::Avatar { instance_id, seat } => (instance_id, UnitKind::Avatar, seat),
                UnitTarget::Minion { instance_id, seat } => (instance_id, UnitKind::Minion, seat),
            })
            .collect();
        // Any two neighbouring squares name the same step for everybody.
        let (from, to) = Cell::ALL
            .into_iter()
            .find_map(|cell| Some((cell, square_toward(cell, direction)?)))
            .ok_or(GameError::IllegalAction)?;
        self.sweep_step(frame, carried, (from, to), "unit-pushed", outcomes)?;
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn recall_chosen(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, UnitSet::Chosen)?.pop()
        else {
            return Ok(());
        };
        let target = unit_target(instance_id, kind, seat);
        let &[cell] = &frame.source.cells[..] else {
            return Err(GameError::UnsupportedMechanic(
                "a recall to a caster on several squares is unresolved".to_owned(),
            ));
        };
        let place = Location {
            cell,
            region: frame.source.region,
        };
        if let Some(area) = self.lone_arrival(&target, place)?
            && self.teleport_unit(
                &target,
                place,
                area,
                None,
                &frame.source.instance_id,
                outcomes,
            )?
        {
            frame.pending_settlement = Some(EffectSettlement::Region);
            // Back to the choice, for the next one.
            frame.cursor -= 2;
        }
        Ok(())
    }

    /// Whatever keeps a teleported unit out keeps a hauled one out.
    fn haul_target(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, UnitSet::Target)?.pop()
        else {
            return Ok(());
        };
        let (region, cells) = self.effect_anchor(&frame.source)?;
        let target = unit_target(instance_id.clone(), kind, seat);
        if self.minion_holds_fast(&instance_id) {
            return Ok(());
        }
        let place = Location {
            cell: cells[0],
            region,
        };
        let Some(area) = self.lone_arrival(&target, place)? else {
            return Ok(());
        };
        let from = self.unit_target_location(&target)?;
        let to = Location {
            cell: area.map_or(place.cell, |area| area[0]),
            region,
        };
        let left = self.minion_occupied_site_incarnations(&instance_id)?;
        self.relocate_minion(&instance_id, to, area)?;
        self.apply_minion_site_entry_effect_group(
            std::iter::once((&instance_id, left.as_slice())),
            outcomes,
        )?;
        let source = &frame.source.instance_id;
        outcomes.push("unit-pulled", || {
            json!({"from": from, "seat": seat, "sourceInstanceId": source,
                "targetInstanceId": instance_id, "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn advance_source(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = Self::chosen_direction(frame)?;
        let mover = self.effect_recipients(frame, UnitSet::Source)?.pop();
        if let Some((instance_id, kind, seat)) = mover {
            let unit = unit_target(instance_id.clone(), kind, seat);
            let from = self.unit_target_location(&unit)?;
            if let Some(cell) = square_toward(from.cell, direction) {
                let to = Location { cell, ..from };
                if self
                    .card_effect_step_destinations(&unit, from)?
                    .contains(&to)
                {
                    self.move_unit_target_to(&unit, to, outcomes)?;
                    let source = &frame.source.instance_id;
                    outcomes.push("unit-stepped", || {
                        json!({"from": from, "seat": seat, "sourceInstanceId": source,
                            "targetInstanceId": instance_id, "to": to})
                    });
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    return Ok(());
                }
            }
        }
        frame.cursor = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?
            .effects
            .len();
        Ok(())
    }

    fn burrow_source(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((instance_id, UnitKind::Minion, seat)) =
            self.effect_recipients(frame, UnitSet::Source)?.pop()
        else {
            return Ok(());
        };
        let unit = unit_target(instance_id.clone(), UnitKind::Minion, seat);
        let from = self.unit_target_location(&unit)?;
        let under = self
            .unit_target_occupied_cells(&unit)?
            .iter()
            .all(|cell| self.location_exists_in_region(*cell, Region::Underground));
        if from.region != Region::Surface || !under {
            return Ok(());
        }
        let area = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == instance_id)
            .and_then(|unit| unit.occupied_cells);
        let to = Location {
            region: Region::Underground,
            ..from
        };
        self.relocate_minion(&instance_id, to, area)?;
        outcomes.push("minion-burrowed", || {
            json!({"instanceId": instance_id, "seat": seat, "sourceInstanceId": instance_id,
                "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }
}
