//! One chosen unit that is pushed, slides, or strikes the site it is at.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet};
use super::pull::unit_target;
use crate::action::ProjectileDirection;
use crate::board::{Cell, JoinedEdges};
use crate::game::{IdentityHash, Location, Region, Seat, UnitKind};

impl Game {
    pub(super) fn chosen_unit(
        &self,
        frame: &EffectFrame,
    ) -> Result<Option<(IdentityHash, UnitKind, Seat)>, GameError> {
        Ok(self.effect_recipients(frame, UnitSet::Chosen)?.pop())
    }

    /// The places one square on that the chosen unit can be pushed to.
    pub(in crate::game) fn push_landings(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Location>, GameError> {
        let Some((instance_id, kind, seat)) = self.chosen_unit(frame)? else {
            return Ok(Vec::new());
        };
        let target = unit_target(instance_id, kind, seat);
        let from = self.unit_target_location(&target)?;
        let mut landings = Vec::new();
        for cell in from.cell.bordering(JoinedEdges::default()) {
            if from.region != Region::Void
                && self.forced_step_allowed(&target, from, cell, &frame.source.instance_id)?
            {
                landings.push(Location { cell, ..from });
            }
        }
        landings.sort_unstable_by_key(|location| location.cell);
        Ok(landings)
    }

    pub(in crate::game) fn answer_push(
        &mut self,
        frame: &mut EffectFrame,
        to: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self.chosen_unit(frame)?.ok_or(GameError::IllegalAction)?;
        let from = self.unit_target_location(&unit_target(unit.0.clone(), unit.1, unit.2))?;
        self.sweep_step(
            frame,
            vec![unit],
            (from.cell, to.cell),
            "unit-pushed",
            outcomes,
        )?;
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    /// Slides the chosen unit until the next square has no place for it in its own layer.
    pub(in crate::game) fn op_slide(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let direction = frame.shot.ok_or(GameError::IllegalAction)?.direction;
        let Some(mut unit) = self.chosen_unit(frame)? else {
            return Ok(());
        };
        loop {
            let from = self.unit_target_location(&unit_target(unit.0.clone(), unit.1, unit.2))?;
            let Some(next) = square_toward(from.cell, direction) else {
                return Ok(());
            };
            // What the last square set off would come between two steps.
            self.refuse_waiting_entries()?;
            let Some(moved) = self
                .sweep_step(frame, vec![unit], (from.cell, next), "unit-slid", outcomes)?
                .pop()
            else {
                return Ok(());
            };
            frame.pending_settlement = Some(EffectSettlement::Region);
            unit = moved;
        }
    }

    /// The chosen unit strikes the site it is at, above or below it.
    pub(in crate::game) fn op_strike_own_site(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(unit) = self.chosen_unit(frame)? else {
            return Ok(());
        };
        let target = unit_target(unit.0.clone(), unit.1, unit.2);
        let &[cell] = self.unit_target_occupied_cells(&target)? else {
            return Err(GameError::UnsupportedMechanic(
                "a large unit that strikes its own site is unresolved".to_owned(),
            ));
        };
        if self.position.sites[cell.index()].is_none()
            || !self.combatant_can_strike(unit.1, &unit.0)
        {
            return Ok(());
        }
        self.strike_site_at(&unit, cell, outcomes)?;
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        Ok(())
    }
}

pub(super) fn square_toward(cell: Cell, direction: ProjectileDirection) -> Option<Cell> {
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
