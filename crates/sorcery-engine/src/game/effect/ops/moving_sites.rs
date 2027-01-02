//! Sites that change places, and units swept forward over them.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, IdentityHash, OutcomeLog, Seat, UnitQuery,
};
use super::pull::unit_target;
use crate::ability::EffectDuration;
use crate::board::Cell;
use crate::game::{ArtifactPlacement, CardFacts, Location, Region, UnitKind, json, seat_index};
use std::collections::BTreeSet;

impl Game {
    /// Exchanges the source's site with the chosen one. Large units and Auras over several squares
    /// stay where they are; everything else at the two squares goes along at its own level.
    pub(in crate::game) fn op_swap_sites(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let other = frame
            .chosen_site
            .as_ref()
            .and_then(|site| self.site_destination_cell(site));
        let (&[own], Some(other)) = (&cells[..], other) else {
            return Ok(());
        };
        self.exchange_sites(frame, own, other, outcomes);
        Ok(())
    }

    pub(super) fn exchange_sites(
        &mut self,
        frame: &mut EffectFrame,
        own: Cell,
        other: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        if own == other || self.site_stays_put(own) || self.site_stays_put(other) {
            return;
        }
        self.move_sites(frame, &[(own, other), (other, own)]);
        let source = &frame.source.instance_id;
        outcomes.push(
            "sites-swapped",
            || json!({"cells": [own, other], "sourceInstanceId": source}),
        );
        frame.pending_settlement = Some(EffectSettlement::Consequences);
    }

    /// Moves the sites of these squares, each pair from one to another, so that every square left
    /// is also entered. Large units and Auras over several squares stay; the rest goes along.
    pub(in crate::game) fn move_sites(&mut self, frame: &mut EffectFrame, moved: &[(Cell, Cell)]) {
        if let Some(site) = &mut frame.chosen_site {
            site.follow(moved);
        }
        if let Some(site) = &mut frame.held_site {
            site.follow(moved);
        }
        let swapped = |cell: Cell| {
            moved
                .iter()
                .find(|(from, _)| *from == cell)
                .map(|pair| pair.1)
        };
        for seat in [Seat::North, Seat::South] {
            let avatar = &mut self.position.players[seat_index(seat)].avatar;
            avatar.location = swapped(avatar.location).unwrap_or(avatar.location);
        }
        for unit in &mut self.position.units {
            if !unit.is_large() {
                unit.location = swapped(unit.location).unwrap_or(unit.location);
            }
        }
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, .. } = &mut artifact.placement {
                *location = swapped(*location).unwrap_or(*location);
            }
        }
        for aura in &mut self.position.auras {
            let &[cell] = &aura.cells[..] else {
                continue;
            };
            let Some(to) = swapped(cell) else {
                continue;
            };
            aura.cells = vec![to];
            if aura.visited_cells.remove(&cell) {
                aura.visited_cells.insert(to);
            }
            for area in &mut self.position.immobile_areas {
                if area.source_instance_id == aura.card.instance_id {
                    area.cells = BTreeSet::from([to]);
                }
            }
        }
        let (sites, rubble) = (self.position.sites.clone(), self.position.rubble.clone());
        for (from, to) in moved {
            self.position.sites[to.index()].clone_from(&sites[from.index()]);
            self.position.rubble[to.index()].clone_from(&rubble[from.index()]);
        }
        for flood in &mut self.position.site_floods {
            flood.follow(moved);
        }
        for shield in &mut self.position.unit_shields {
            shield.follow(moved);
        }
        for mark in &mut self.position.site_marks {
            mark.follow(moved);
        }
        // A large Aura may flood or drain some of the squares and not the others.
        self.settle_overlay_layers(&moved.iter().map(|(_, to)| *to).collect::<Vec<_>>());
    }

    pub(in crate::game) fn site_stays_put(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(&self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified)
            })
            && !self.site_abilities_lost(cell)
    }

    /// Sweeps the surface forward from the source's site, square by square, and takes everyone it
    /// meets along to the last site before the void or the edge. Whoever cannot go on stays there.
    pub(in crate::game) fn op_carry_forward(
        &mut self,
        frame: &mut EffectFrame,
        disables: Option<EffectDuration>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let (_, cells) = self.effect_anchor(&frame.source)?;
        self.sweep_forward(frame, cells[0], disables, outcomes)?;
        Ok(())
    }

    /// The same from any square. Returns where the sweep stopped.
    pub(in crate::game) fn sweep_forward(
        &mut self,
        frame: &mut EffectFrame,
        mut cell: Cell,
        disables: Option<EffectDuration>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Cell, GameError> {
        let mut met: Vec<IdentityHash> = Vec::new();
        let mut carried = Vec::new();
        loop {
            let joining: Vec<_> = self
                .query_units(UnitQuery {
                    region: Some(Region::Surface),
                    cells: Some(&[cell]),
                    kind: None,
                    controller: None,
                    exclude: None,
                })
                .into_iter()
                .filter(|(instance_id, _, _)| !met.contains(instance_id))
                .collect();
            met.extend(
                joining
                    .iter()
                    .map(|(instance_id, _, _)| instance_id.clone()),
            );
            self.disable_with_damage(frame, &joining, disables, outcomes)?;
            carried.extend(joining);
            let Some(next) = self.site_ahead(cell, frame.source.controller) else {
                return Ok(cell);
            };
            // What the last square set off would come between two steps.
            self.refuse_waiting_entries()?;
            carried = self.sweep_step(frame, carried, (cell, next), "unit-carried", outcomes)?;
            frame.pending_settlement = Some(EffectSettlement::Region);
            cell = next;
        }
    }

    /// The square in front of `cell` as `seat` looks at it, when it has a site or Rubble.
    pub(in crate::game) fn site_ahead(&self, cell: Cell, seat: Seat) -> Option<Cell> {
        let ahead = |from: Cell, to: Cell| match seat {
            Seat::North => to.rank_index() + 1 == from.rank_index(),
            Seat::South => to.rank_index() == from.rank_index() + 1,
        };
        Cell::ALL.into_iter().find(|next| {
            next.file_index() == cell.file_index()
                && ahead(cell, *next)
                && self.surface_location_exists(*next)
        })
    }

    /// Moves everyone carried one square on together and returns those who went.
    pub(in crate::game) fn sweep_step(
        &mut self,
        frame: &EffectFrame,
        carried: Vec<(IdentityHash, UnitKind, Seat)>,
        (cell, next): (Cell, Cell),
        event: &'static str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<(IdentityHash, UnitKind, Seat)>, GameError> {
        let mut going = Vec::new();
        for (instance_id, kind, seat) in carried {
            if self.unit_shielded_from(frame.card_id, kind, seat, &instance_id) {
                continue;
            }
            let target = unit_target(instance_id.clone(), kind, seat);
            let from = self.unit_target_location(&target)?;
            if let Some(to) = from.cell.translated(cell, next)
                && self.forced_step_allowed(&target, from, to)?
            {
                going.push(((instance_id, kind, seat), target, from, to));
            }
        }
        let mut entrants = Vec::new();
        for ((instance_id, kind, seat), target, from, to) in &going {
            let to = Location {
                cell: *to,
                region: from.region,
            };
            if *kind == UnitKind::Avatar {
                self.move_unit_target_to(target, to, outcomes)?;
            } else {
                let left = self.minion_occupied_site_incarnations(instance_id)?;
                self.relocate_minion(instance_id, to, None)?;
                entrants.push((instance_id, left));
            }
            let source = &frame.source.instance_id;
            outcomes.push(event, || {
                json!({"from": from, "seat": seat, "sourceInstanceId": source,
                    "targetInstanceId": instance_id, "to": to})
            });
        }
        self.apply_minion_site_entry_effect_group(
            entrants.iter().map(|(id, left)| (*id, left.as_slice())),
            outcomes,
        )?;
        Ok(going.into_iter().map(|(unit, ..)| unit).collect())
    }
}
