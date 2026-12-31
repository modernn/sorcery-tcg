//! One own step of the declared target, inside the source's body of water.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet, UnitTarget, json,
};
use crate::ability::StepLayer;
use crate::game::{Location, UnitKind};

impl Game {
    /// Takes the target's only possible step, or says that its controller must be asked which.
    pub(in crate::game) fn op_step(
        &mut self,
        frame: &mut EffectFrame,
        layer: StepLayer,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        match self.step_destinations(frame, layer)?[..] {
            [] => Ok(false),
            [only] => self.take_step(frame, only, outcomes).map(|()| false),
            _ => Ok(true),
        }
    }

    /// Every location the target can reach with one step of its own; none when it left, was
    /// protected, or cannot move.
    pub(in crate::game) fn step_destinations(
        &self,
        frame: &EffectFrame,
        layer: StepLayer,
    ) -> Result<Vec<Location>, GameError> {
        let Some(target) = self.stepping_unit(frame)? else {
            return Ok(Vec::new());
        };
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
        let connects = self.unit_target_connects_top_bottom(&target);
        let footprint = match &target {
            UnitTarget::Minion { instance_id, .. } => self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .and_then(|unit| unit.occupied_cells),
            UnitTarget::Avatar { .. } => None,
        };
        let mut steps = self.card_effect_step_destinations(&target, from)?;
        steps.retain(|to| {
            *to != from
                && (layer == StepLayer::Any || to.region == from.region)
                && Self::translated_footprint(footprint, from.cell, to.cell, connects)
                    .iter()
                    .all(|cell| water.contains(cell))
        });
        Ok(steps)
    }

    pub(in crate::game) fn answer_step(
        &mut self,
        frame: &mut EffectFrame,
        layer: StepLayer,
        to: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !self.step_destinations(frame, layer)?.contains(&to) {
            return Err(GameError::IllegalAction);
        }
        self.take_step(frame, to, outcomes)
    }

    fn take_step(
        &mut self,
        frame: &mut EffectFrame,
        to: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target = self.stepping_unit(frame)?.ok_or(GameError::IllegalAction)?;
        let from = self.unit_target_location(&target)?;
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

    fn stepping_unit(&self, frame: &EffectFrame) -> Result<Option<UnitTarget>, GameError> {
        Ok(self.effect_recipients(frame, UnitSet::Target)?.pop().map(
            |(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            },
        ))
    }
}
