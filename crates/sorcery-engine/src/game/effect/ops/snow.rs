//! Snow: rows of sites that move, sweeps from several own sites, and a ball that gathers units.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, Region, UnitKind, UnitQuery, Value,
};
use crate::ability::EffectDuration;
use crate::action::ProjectileDirection;
use crate::board::Cell;
use crate::game::{ArtifactPlacement, DamageCasualties, Location, Seat, json};
use std::collections::BTreeSet;

/// The own sites snow starts from, while its controller still picks them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::game) struct Snow {
    from: Vec<Cell>,
    pub(in crate::game) decided: bool,
}

impl Snow {
    pub(in crate::game) fn value(&self) -> Value {
        json!({"from": self.from, "decided": self.decided})
    }
}

/// The square one step from `cell` in `direction`, without leaving the realm.
fn beyond(cell: Cell, direction: ProjectileDirection) -> Option<Cell> {
    let (file, rank) = match direction {
        ProjectileDirection::East => (1, 0),
        ProjectileDirection::West => (-1, 0),
        ProjectileDirection::North => (0, 1),
        ProjectileDirection::South => (0, -1),
    };
    Cell::ALL.into_iter().find(|next| {
        next.file_index() == cell.file_index() + file
            && next.rank_index() == cell.rank_index() + rank
    })
}

impl Game {
    /// Moves every site, Rubble included, one row in the chosen direction. The last row comes
    /// around to the other side. What is in the void stays where it is.
    pub(in crate::game) fn op_shift_rows(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = frame.shot.ok_or(GameError::IllegalAction)?.direction;
        if self.edges_sealed() {
            return Ok(());
        }
        let pairs: Vec<(Cell, Cell)> = Cell::ALL
            .into_iter()
            .map(|from| {
                let to = beyond(from, direction).or_else(|| {
                    Cell::ALL
                        .into_iter()
                        .filter(|cell| cell.file_index() == from.file_index())
                        .max_by_key(|cell| (cell.rank_index() - from.rank_index()).abs())
                });
                to.map(|to| (from, to)).ok_or(GameError::IllegalAction)
            })
            .collect::<Result<_, _>>()?;
        if Cell::ALL
            .into_iter()
            .any(|cell| self.surface_location_exists(cell) && self.site_stays_put(cell))
        {
            return Err(GameError::UnsupportedMechanic(
                "moving every site while one of them can't be moved".to_owned(),
            ));
        }
        let covered: BTreeSet<Cell> = pairs
            .iter()
            .filter(|(from, _)| self.surface_location_exists(*from))
            .map(|(_, to)| *to)
            .collect();
        // Someone in the void keeps their square as long as no site comes over it.
        let in_void: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| unit.region == Region::Void)
            .map(|unit| (unit.card.instance_id.clone(), unit.location))
            .collect();
        let loose_in_void = self.position.artifacts.iter().any(|artifact| {
            matches!(
                artifact.placement,
                ArtifactPlacement::Loose {
                    region: Region::Void,
                    ..
                }
            )
        });
        let covered_unit = self.position.units.iter().any(|unit| {
            unit.region == Region::Void
                && Self::unit_occupied_cells(unit)
                    .iter()
                    .any(|cell| covered.contains(cell))
        });
        let aura_in_void =
            self.position.auras.iter().any(
                |aura| matches!(aura.cells[..], [cell] if !self.surface_location_exists(cell)),
            );
        if loose_in_void || covered_unit || aura_in_void {
            return Err(GameError::UnsupportedMechanic(
                "moving every site over something in the void".to_owned(),
            ));
        }
        self.move_sites(frame, &pairs);
        for (instance_id, location) in in_void {
            if let Some(unit) = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == instance_id)
            {
                unit.location = location;
            }
        }
        let source = &frame.source.instance_id;
        outcomes.push(
            "sites-shifted",
            || json!({"direction": direction, "sourceInstanceId": source}),
        );
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        Ok(())
    }

    /// Own sites snow could still start from: it has to move, and one start is enough for sites in an unbroken column.
    pub(in crate::game) fn snow_choices(&self, frame: &EffectFrame) -> Vec<Location> {
        let seat = frame.source.controller;
        let snow = frame.snow.as_ref();
        if snow.is_some_and(|snow| snow.decided) {
            return Vec::new();
        }
        let stop = |mut cell: Cell| {
            while let Some(next) = self.site_ahead(cell, seat) {
                cell = next;
            }
            cell
        };
        Cell::ALL
            .into_iter()
            .filter(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| site.controller == seat)
                    && self.site_ahead(*cell, seat).is_some()
                    && !snow.is_some_and(|snow| {
                        snow.from.iter().any(|other| stop(*other) == stop(*cell))
                    })
            })
            .map(|cell| Location {
                cell,
                region: Region::Surface,
            })
            .collect()
    }

    pub(in crate::game) fn answer_snow(frame: &mut EffectFrame, cell: Option<Cell>) {
        let snow = frame.snow.get_or_insert_default();
        match cell {
            Some(cell) => snow.from.push(cell),
            None => snow.decided = true,
        }
    }

    /// Lets the snow go once its starts are picked. All of it has stopped before it harms anyone.
    pub(in crate::game) fn op_snowfall(
        &mut self,
        frame: &mut EffectFrame,
        (amount, disables): (u8, Option<EffectDuration>),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let mut from = frame.snow.take().unwrap_or_default().from;
        from.sort_unstable();
        let mut stops = Vec::new();
        for cell in from {
            self.refuse_waiting_entries()?;
            stops.push(self.sweep_forward(frame, cell, None, outcomes)?);
        }
        let mut buried = self.query_units(UnitQuery {
            region: Some(Region::Surface),
            cells: Some(&stops),
            kind: None,
            controller: None,
            exclude: None,
        });
        if stops.is_empty() {
            buried.clear();
        }
        buried.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        buried.dedup_by(|left, right| left.0 == right.0);
        self.harm_buried(frame, buried, u16::from(amount), disables, outcomes)
    }

    fn harm_buried(
        &mut self,
        frame: &mut EffectFrame,
        units: Vec<(crate::game::IdentityHash, UnitKind, Seat)>,
        amount: u16,
        disables: Option<EffectDuration>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let hits = units
            .iter()
            .map(|(id, kind, seat)| (id.clone(), *kind, *seat, vec![amount]))
            .collect();
        let casualties =
            self.deal_damage_group(frame, hits, None, "snow-damage-allocated", outcomes)?;
        self.disable_with_damage(frame, &units, disables, outcomes)?;
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// Rolls a ball from the caster's square in the chosen direction. It gathers every other unit
    /// it meets, Stealth or not, and takes them to where it stops, and each takes as much damage as there are.
    pub(in crate::game) fn op_snowball(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
        let caster = frame
            .source
            .actor
            .as_ref()
            .map(|actor| actor.instance_id().clone());
        let mut cell = shot.origin;
        let mut met = Vec::new();
        let mut gathered = Vec::new();
        loop {
            let joining: Vec<_> = self
                .query_units(UnitQuery {
                    region: Some(shot.region),
                    cells: Some(&[cell]),
                    kind: None,
                    controller: None,
                    exclude: caster.as_ref(),
                })
                .into_iter()
                .filter(|(id, _, _)| !met.contains(id))
                .collect();
            met.extend(joining.iter().map(|(id, _, _)| id.clone()));
            gathered.extend(joining);
            if gathered
                .iter()
                .any(|(id, _, _)| self.minion_is_swallowed(id))
            {
                return Err(GameError::UnsupportedMechanic(
                    "gathering a minion that another one carries".to_owned(),
                ));
            }
            let Some(next) = beyond(cell, shot.direction)
                .filter(|next| self.location_exists_in_region(*next, shot.region))
            else {
                break;
            };
            self.refuse_waiting_entries()?;
            gathered = self.sweep_step(frame, gathered, (cell, next), "unit-carried", outcomes)?;
            frame.pending_settlement = Some(EffectSettlement::Region);
            cell = next;
        }
        if cell == shot.origin {
            return Ok(DamageCasualties::default());
        }
        gathered.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let amount = u16::try_from(gathered.len()).map_err(|_| GameError::IllegalAction)?;
        self.harm_buried(frame, gathered, amount, None, outcomes)
    }
}
