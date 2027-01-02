//! Boons for a turn that one card gives in its own way, and control of what is warded.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitKind};
use crate::ability::{Special, TemporaryModifierKind, UnitSet};
use crate::game::{Seat, UnitTarget, json, seat_index};

impl Game {
    pub(super) fn boon_or_theft(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        match what {
            Special::RandomBoon => {
                let Some(unit) = self.effect_recipients(frame, UnitSet::Source)?.pop() else {
                    return Ok(());
                };
                let (modifier, amount) = match self.roll_die(frame, 4, outcomes)? {
                    1 => (TemporaryModifierKind::Airborne, 1),
                    2 => (TemporaryModifierKind::Ranged, 1),
                    3 => (TemporaryModifierKind::Lethal, 1),
                    _ => (TemporaryModifierKind::Power, 3),
                };
                self.grant_unit_modifier(
                    unit,
                    modifier,
                    amount,
                    &frame.source.instance_id,
                    None,
                    outcomes,
                )
            }
            Special::UntapSource => {
                if let Some((id, UnitKind::Minion, _)) =
                    self.effect_recipients(frame, UnitSet::Source)?.pop()
                    && let Some(unit) = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| unit.card.instance_id == id && unit.tapped)
                {
                    unit.tapped = false;
                    outcomes.push(
                        "unit-untapped",
                        || json!({"instanceId": id, "sourceInstanceId": id}),
                    );
                }
                Ok(())
            }
            Special::DoubleNextStrike => {
                let seat = frame.source.controller;
                let avatar = &self.position.players[seat_index(seat)].avatar;
                let mut allies = vec![(avatar.card.instance_id.clone(), UnitKind::Avatar, seat)];
                allies.extend(
                    self.position
                        .units
                        .iter()
                        .filter(|unit| unit.controller == seat)
                        .map(|unit| (unit.card.instance_id.clone(), UnitKind::Minion, seat)),
                );
                for ally in allies {
                    self.grant_unit_modifier(
                        ally,
                        TemporaryModifierKind::NextStrikeDouble,
                        1,
                        &frame.source.instance_id,
                        None,
                        outcomes,
                    )?;
                }
                Ok(())
            }
            Special::WitchingHour => self.witching_hour(frame, outcomes),
            _ => self.take_warded_near(frame, outcomes),
        }
    }

    /// The Avatar is a Spellcaster too.
    fn witching_hour(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        let casters = self.spellcasters(seat);
        let mut units = vec![(
            self.position.players[seat_index(seat)]
                .avatar
                .card
                .instance_id
                .clone(),
            UnitKind::Avatar,
            seat,
        )];
        for unit in &self.position.units {
            let id = &unit.card.instance_id;
            if unit.controller == seat
                && (self.minion_is_evil(unit)
                    || casters.iter().any(|(_, caster, _)| caster == id)
                    || self.minion_has_subtype(unit, "Spirit")?)
                && !self.unit_shielded_from(frame.card_id, UnitKind::Minion, seat, id)
            {
                units.push((id.clone(), UnitKind::Minion, seat));
            }
        }
        for unit in units {
            for modifier in [
                TemporaryModifierKind::Airborne,
                TemporaryModifierKind::Power,
            ] {
                self.grant_unit_modifier(
                    unit.clone(),
                    modifier,
                    1,
                    &frame.source.instance_id,
                    None,
                    outcomes,
                )?;
            }
        }
        Ok(())
    }

    fn take_warded_near(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat: Seat = frame.source.controller;
        let (region, cells) = self.effect_anchor(&frame.source)?;
        let targets: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.controller != seat
                    && unit.warded
                    && unit.region == region
                    && Self::footprints_nearby(&cells, Self::unit_occupied_cells(unit))
                    && !self.unit_shielded_from(
                        frame.card_id,
                        UnitKind::Minion,
                        unit.controller,
                        &unit.card.instance_id,
                    )
            })
            .map(|unit| UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat: unit.controller,
            })
            .collect();
        for target in targets {
            self.apply_minion_control_change(
                Some(&target),
                seat,
                &frame.source.instance_id,
                None,
                false,
                outcomes,
            )?;
        }
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        Ok(())
    }
}
