//! Own steps that a card makes a unit take.

use super::super::{
    BindingState, EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet, UnitTarget,
    json,
};
use crate::ability::{StepLayer, StepWithin};
use crate::game::{Cell, Location, Region, UnitKind};

/// Where one unit's step may lead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::game) struct StepRule {
    pub recipients: UnitSet,
    pub within: StepWithin,
    pub layer: StepLayer,
}

impl Game {
    /// Takes the target's only possible step, or says that its controller must be asked which.
    pub(in crate::game) fn op_step(
        &mut self,
        frame: &mut EffectFrame,
        rule: StepRule,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        match self.step_destinations(frame, rule)?[..] {
            [] => Ok(false),
            [only] => self.take_step(frame, rule, only, outcomes).map(|()| false),
            _ => Ok(true),
        }
    }

    /// Every location the target can reach with one step of its own; none when it left, was
    /// protected, or cannot move.
    pub(in crate::game) fn step_destinations(
        &self,
        frame: &EffectFrame,
        rule: StepRule,
    ) -> Result<Vec<Location>, GameError> {
        let Some(target) = self.stepping_unit(frame, rule)? else {
            return Ok(Vec::new());
        };
        match rule.within {
            StepWithin::BodyOfWater => {}
            StepWithin::CloserToSource => return self.steps_closer_to_source(frame, &target),
            StepWithin::AdjacentWaterSite => return self.steps_to_adjacent_water(&target),
            StepWithin::OntoTarget => return Err(GameError::IllegalAction),
            StepWithin::Anywhere | StepWithin::AnywhereOrStay => {
                let from = self.unit_target_location(&target)?;
                let mut steps = self.card_effect_step_destinations(&target, from)?;
                steps.retain(|to| {
                    *to != from && (rule.layer == StepLayer::Any || to.region == from.region)
                });
                if rule.within == StepWithin::AnywhereOrStay && !steps.is_empty() {
                    steps.push(from);
                }
                return Ok(steps);
            }
        }
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let water = self.body_of_water_under(&cells)?;
        let occupied = self.unit_target_occupied_cells(&target)?;
        let wet = occupied.iter().filter(|cell| water.contains(cell)).count();
        if wet == 0 {
            return Ok(Vec::new());
        }
        if wet < occupied.len() {
            return Err(GameError::UnsupportedMechanic(
                "a step inside water by a unit partly on land is unresolved".to_owned(),
            ));
        }
        let from = self.unit_target_location(&target)?;
        let connects = self.unit_target_joined_edges(&target);
        let footprint = self.stepping_footprint(&target);
        let mut steps = self.card_effect_step_destinations(&target, from)?;
        steps.retain(|to| {
            *to != from
                && (rule.layer == StepLayer::Any || to.region == from.region)
                && Self::translated_footprint(footprint, from.cell, to.cell, connects)
                    .iter()
                    .all(|cell| water.contains(cell))
        });
        Ok(steps)
    }

    fn stepping_footprint(&self, target: &UnitTarget) -> Option<crate::board::SquareArea> {
        match target {
            UnitTarget::Minion { instance_id, .. } => self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .and_then(|unit| unit.occupied_cells),
            UnitTarget::Avatar { .. } => None,
        }
    }

    /// The target's steps that end with fewer squares between it and the source.
    fn steps_closer_to_source(
        &self,
        frame: &EffectFrame,
        target: &UnitTarget,
    ) -> Result<Vec<Location>, GameError> {
        let (region, source) = self.effect_anchor(&frame.source)?;
        let from = self.unit_target_location(target)?;
        if from.region != region {
            return Ok(Vec::new());
        }
        let gap = |cell: Cell| {
            source
                .iter()
                .map(|other| cell.manhattan_distance(*other))
                .min()
        };
        // A large unit may be led by any square it covers.
        let occupied = self.unit_target_occupied_cells(target)?;
        let connects = self.unit_target_joined_edges(target);
        let footprint = self.stepping_footprint(target);
        let mut steps = self.card_effect_step_destinations(target, from)?;
        steps.retain(|to| {
            to.region == region
                && Self::translated_footprint(footprint, from.cell, to.cell, connects)
                    .iter()
                    .zip(occupied)
                    .any(|(moved, cell)| gap(*moved) < gap(*cell))
        });
        Ok(steps)
    }

    /// The unit's steps onto the surface of water sites it does not stand on yet.
    fn steps_to_adjacent_water(&self, target: &UnitTarget) -> Result<Vec<Location>, GameError> {
        let from = self.unit_target_location(target)?;
        if self.stepping_footprint(target).is_some() {
            return Err(GameError::UnsupportedMechanic(
                "a large unit's step to an adjacent water site is unresolved".to_owned(),
            ));
        }
        let mut steps = self.card_effect_step_destinations(target, from)?;
        steps.retain(|to| {
            *to != from && to.region == Region::Surface && self.is_water_site(to.cell)
        });
        Ok(steps)
    }

    /// Every minion beside the declared site steps onto it if it can, all together: each one's
    /// way is read before the first of them moves.
    pub(in crate::game) fn op_step_onto_target(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
        if binding.state != BindingState::Active {
            return Ok(());
        }
        let site = binding.location.cell;
        let mut steps = Vec::new();
        for unit in &self.position.units {
            let cells = Self::unit_occupied_cells(unit);
            if !matches!(unit.region, Region::Surface | Region::Underwater)
                || unit.death_marked
                || cells.contains(&site)
                || !site
                    .bordering(crate::board::JoinedEdges::default())
                    .any(|cell| cells.contains(&cell))
            {
                continue;
            }
            let target = UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat: unit.controller,
            };
            let from = self.unit_target_location(&target)?;
            let connects = self.unit_target_joined_edges(&target);
            let mut ways = self.card_effect_step_destinations(&target, from)?;
            ways.retain(|to| {
                to.region == from.region
                    && Self::translated_footprint(unit.occupied_cells, from.cell, to.cell, connects)
                        .contains(&site)
            });
            match ways[..] {
                [] => {}
                [to] => steps.push((target, from, to)),
                _ => {
                    return Err(GameError::UnsupportedMechanic(
                        "a large unit with several steps onto one site is unresolved".to_owned(),
                    ));
                }
            }
        }
        let mut entrants = Vec::new();
        for (target, from, to) in &steps {
            let id = target.instance_id();
            let left = self.minion_occupied_site_incarnations(id)?;
            self.relocate_minion(id, *to, None)?;
            entrants.push((id, left));
            let source = &frame.source.instance_id;
            outcomes.push("unit-stepped", || {
                json!({"from": from, "seat": target.seat(), "sourceInstanceId": source,
                    "targetInstanceId": id, "to": to})
            });
        }
        self.apply_minion_site_entry_effect_group(
            entrants.iter().map(|(id, left)| (*id, left.as_slice())),
            outcomes,
        )?;
        if !steps.is_empty() {
            frame.pending_settlement = Some(EffectSettlement::Consequences);
        }
        Ok(())
    }

    pub(in crate::game) fn answer_step(
        &mut self,
        frame: &mut EffectFrame,
        rule: StepRule,
        to: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !self.step_destinations(frame, rule)?.contains(&to) {
            return Err(GameError::IllegalAction);
        }
        self.take_step(frame, rule, to, outcomes)
    }

    fn take_step(
        &mut self,
        frame: &mut EffectFrame,
        rule: StepRule,
        to: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target = self
            .stepping_unit(frame, rule)?
            .ok_or(GameError::IllegalAction)?;
        let from = self.unit_target_location(&target)?;
        if to == from {
            return Ok(());
        }
        self.move_unit_target_to(&target, to, outcomes)?;
        let (instance_id, seat) = match &target {
            UnitTarget::Avatar { instance_id, seat } | UnitTarget::Minion { instance_id, seat } => {
                (instance_id, seat)
            }
        };
        let source = &frame.source.instance_id;
        outcomes.push("unit-stepped", || {
            json!({"from": from, "seat": seat, "sourceInstanceId": source,
                "targetInstanceId": instance_id, "to": to})
        });
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        Ok(())
    }

    fn stepping_unit(
        &self,
        frame: &EffectFrame,
        rule: StepRule,
    ) -> Result<Option<UnitTarget>, GameError> {
        Ok(self.effect_recipients(frame, rule.recipients)?.pop().map(
            |(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            },
        ))
    }
}
