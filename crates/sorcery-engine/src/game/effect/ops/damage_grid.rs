//! Damage printed as a grid of numbered squares around one anchor.

use super::super::{
    BindingState, EffectFrame, Game, GameError, Location, OutcomeLog, Region, UnitKind, UnitQuery,
};
use crate::ability::{EffectDuration, GridAnchor, GridSquare};
use crate::action::ProjectileDirection;
use crate::board::Cell;
use crate::game::{DamageCasualties, seat_index};

/// Squares ahead of and to the right of the anchor, facing the direction.
const fn offset(anchor: Cell, facing: ProjectileDirection, cell: Cell) -> (i8, i8) {
    let east = cell.file_index() - anchor.file_index();
    let north = cell.rank_index() - anchor.rank_index();
    match facing {
        ProjectileDirection::North => (north, east),
        ProjectileDirection::East => (east, -north),
        ProjectileDirection::South => (-north, -east),
        ProjectileDirection::West => (-east, north),
    }
}

impl Game {
    /// Damages every unit on the grid as one group. Not a target, so Stealth does not matter,
    /// and allies and the source itself are damaged too.
    pub(in crate::game) fn op_damage_grid(
        &mut self,
        frame: &mut EffectFrame,
        anchor: GridAnchor,
        squares: &[GridSquare],
        (disables, at_sites, exclude_caster): (Option<EffectDuration>, bool, bool),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let Some((location, facing)) = self.damage_grid_anchor(frame, anchor)? else {
            return Ok(DamageCasualties::default());
        };
        if at_sites && location.region == Region::Void {
            return Ok(DamageCasualties::default());
        }
        let spared = if anchor == GridAnchor::Source {
            frame.source.realm.as_ref()
        } else {
            frame.source.actor.as_ref().filter(|_| exclude_caster)
        };
        let mut hits = Vec::new();
        for (instance_id, kind, seat) in self.query_units(UnitQuery {
            region: (!at_sites).then_some(location.region),
            cells: None,
            kind: None,
            controller: None,
            exclude: None,
        }) {
            if spared.is_some_and(|caster| *caster.instance_id() == instance_id) {
                continue;
            }
            let cells = match kind {
                UnitKind::Avatar => {
                    std::slice::from_ref(&self.position.players[seat_index(seat)].avatar.location)
                }
                UnitKind::Minion => self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == instance_id)
                    .map(Self::unit_occupied_cells)
                    .ok_or(GameError::IllegalAction)?,
            };
            // The rules do not say outright whether a unit on several numbered squares takes one
            // summed damage or one from each. Damage at each location reads as the latter, which
            // only prevention can tell apart.
            let amounts: Vec<_> = cells
                .iter()
                .filter(|cell| !at_sites || self.surface_location_exists(**cell))
                .filter_map(|cell| {
                    let place = offset(location.cell, facing, *cell);
                    squares
                        .iter()
                        .find(|square| (square.forward, square.side) == place)
                })
                .map(|square| u16::from(square.amount))
                .collect();
            if !amounts.is_empty() {
                hits.push((instance_id, kind, seat, amounts));
            }
        }
        hits.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let any_recipient = !hits.is_empty();
        let disabled: Vec<_> = hits
            .iter()
            .map(|(id, kind, seat, _)| (id.clone(), *kind, *seat))
            .collect();
        let casualties =
            self.deal_damage_group(frame, hits, None, "grid-damage-allocated", outcomes)?;
        self.disable_with_damage(frame, &disabled, disables, outcomes)?;
        // Dealing damage is an interaction, and so was the hit that left this impact.
        if any_recipient || anchor == GridAnchor::Impact {
            self.end_stealth_after_damage(frame, outcomes)?;
        }
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// Damages every minion on the surface, by whether it is inside the source Aura's squares.
    pub(in crate::game) fn op_scorch_surface(
        &mut self,
        frame: &mut EffectFrame,
        (here, elsewhere): (u8, u8),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == frame.source.instance_id)
        else {
            return Ok(DamageCasualties::default());
        };
        let mut hits: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| unit.region == Region::Surface && !unit.death_marked)
            .map(|unit| {
                let inside = Self::unit_occupied_cells(unit)
                    .iter()
                    .any(|cell| aura.cells.contains(cell));
                (
                    unit.card.instance_id.clone(),
                    UnitKind::Minion,
                    unit.controller,
                    vec![u16::from(if inside { here } else { elsewhere })],
                )
            })
            .collect();
        hits.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let casualties = self.deal_damage_group(
            frame,
            hits,
            None,
            "aura-end-turn-damage-allocated",
            outcomes,
        )?;
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// Moves the source Aura one column west, or dispels it at the edge.
    pub(in crate::game) fn op_move_source_west(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = frame.source.instance_id.clone();
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == source)
        else {
            return Ok(());
        };
        let west: Option<Vec<Cell>> = aura
            .cells
            .iter()
            .map(|from| {
                Cell::ALL.into_iter().find(|to| {
                    to.file_index() + 1 == from.file_index() && to.rank_index() == from.rank_index()
                })
            })
            .collect();
        match west {
            Some(cells) => {
                self.apply_teleport_aura_one_diagonal(&source, &cells, &source, outcomes)
            }
            None => self.dispel_aura(&source, outcomes),
        }
    }

    /// Damages everyone atop a site column by column from the edge the chosen direction leaves.
    pub(in crate::game) fn op_damage_wave(
        &mut self,
        frame: &mut EffectFrame,
        amounts: &[u8],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let direction = frame.shot.ok_or(GameError::IllegalAction)?.direction;
        let edge = match direction {
            ProjectileDirection::East => Cell::ALL.iter().map(|cell| cell.file_index()).min(),
            ProjectileDirection::West => Cell::ALL.iter().map(|cell| cell.file_index()).max(),
            _ => None,
        }
        .ok_or(GameError::IllegalAction)?;
        let mut hits: Vec<(
            crate::game::IdentityHash,
            UnitKind,
            crate::game::Seat,
            Vec<u16>,
        )> = Vec::new();
        for (column, amount) in amounts.iter().enumerate() {
            let cells: Vec<_> = Cell::ALL
                .into_iter()
                .filter(|cell| usize::from((cell.file_index() - edge).unsigned_abs()) == column)
                .collect();
            for (instance_id, kind, seat) in self.query_units(UnitQuery {
                region: Some(Region::Surface),
                cells: Some(&cells),
                kind: None,
                controller: None,
                exclude: None,
            }) {
                match hits.iter_mut().find(|(id, ..)| *id == instance_id) {
                    Some((_, _, _, taken)) => taken.push(u16::from(*amount)),
                    None => hits.push((instance_id, kind, seat, vec![u16::from(*amount)])),
                }
            }
        }
        hits.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let any_recipient = !hits.is_empty();
        let casualties =
            self.deal_damage_group(frame, hits, None, "grid-damage-allocated", outcomes)?;
        if any_recipient {
            self.end_stealth_after_damage(frame, outcomes)?;
        }
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// The anchor and the way its grid faces, or `None` when there is nothing to spread from.
    fn damage_grid_anchor(
        &self,
        frame: &EffectFrame,
        anchor: GridAnchor,
    ) -> Result<Option<(Location, ProjectileDirection)>, GameError> {
        if anchor == GridAnchor::Target {
            let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
            // Admission only accepts grids here and at an impact that look alike from every side.
            return Ok((binding.state == BindingState::Active)
                .then_some((binding.location, ProjectileDirection::North)));
        }
        if anchor == GridAnchor::Impact {
            return Ok(frame
                .impact
                .map(|location| (location, ProjectileDirection::North)));
        }
        if anchor == GridAnchor::Source {
            let gone = frame.source.realm.as_ref().is_none_or(|source| {
                self.referenced_unit(source).is_none()
                    && !self
                        .position
                        .auras
                        .iter()
                        .any(|aura| source.matches(&aura.card))
            });
            if gone {
                return Ok(None);
            }
            let (region, cells) = self.effect_anchor(&frame.source)?;
            let [cell] = cells[..] else {
                return Err(GameError::UnsupportedMechanic(
                    "a damage grid around a large source is unresolved".to_owned(),
                ));
            };
            return Ok(Some((
                Location { cell, region },
                ProjectileDirection::North,
            )));
        }
        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
        // Nothing says where a grid lies once its source has moved or gone, so that is refused.
        let (region, cells) = self.effect_anchor(&frame.source)?;
        if region != shot.region || !cells.contains(&shot.origin) {
            return Err(GameError::UnsupportedMechanic(
                "a damage grid after its source moved is unresolved".to_owned(),
            ));
        }
        Ok(Some((
            Location {
                cell: shot.origin,
                region,
            },
            shot.direction,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_of_the_facing_turns_with_it() {
        let cell = |name| Cell::parse(name).unwrap();
        for (facing, ahead, right) in [
            (ProjectileDirection::North, "C3", "D2"),
            (ProjectileDirection::East, "D2", "C1"),
            (ProjectileDirection::South, "C1", "B2"),
            (ProjectileDirection::West, "B2", "C3"),
        ] {
            assert_eq!(offset(cell("C2"), facing, cell(ahead)), (1, 0));
            assert_eq!(offset(cell("C2"), facing, cell(right)), (0, 1));
        }
    }
}
