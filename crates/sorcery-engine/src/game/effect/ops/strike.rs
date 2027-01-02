//! Strikes a program makes with one unit.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, IdentityHash, OutcomeLog, Seat, UnitKind,
    UnitSet, UnitTarget, json,
};
use crate::ability::Striker;
use crate::game::draw_index;
use crate::game::effect_strikes::EffectStrikes;

/// A unit named by a program: its identity, kind and controller.
type ProgramUnit = (IdentityHash, UnitKind, Seat);

impl Game {
    /// Who would strike whom now, or nothing when no strike can happen.
    pub(in crate::game) fn program_strike(
        &self,
        frame: &EffectFrame,
        striker: Striker,
        recipients: UnitSet,
    ) -> Result<Option<(ProgramUnit, Vec<ProgramUnit>)>, GameError> {
        let striker = match striker {
            Striker::Source => UnitSet::Source,
            Striker::Target => UnitSet::Target,
            Striker::Chosen => UnitSet::Chosen,
        };
        let Some(striker) = self.effect_recipients(frame, striker)?.pop() else {
            return Ok(None);
        };
        if striker.1 == UnitKind::Minion
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == striker.0)
                .is_none_or(|unit| self.minion_is_disabled(unit))
        {
            return Ok(None);
        }
        // The striker is a unit, whatever makes it strike.
        let targets = self.listed_units(frame, recipients)?;
        Ok((!targets.is_empty()).then_some((striker, targets)))
    }

    /// Rolls a die for a program. The action records the draw with its other ones.
    pub(super) fn roll_die(
        &mut self,
        frame: &EffectFrame,
        sides: u8,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<u16, GameError> {
        let seat = frame.source.controller;
        if self.lucky_charm_count(seat) > 0 {
            return Err(GameError::UnsupportedMechanic(
                "choosing between two rolls of a die".to_owned(),
            ));
        }
        let index = draw_index(
            &mut self.position.prng,
            usize::from(sides),
            "program_die_roll",
            "die_face",
            Some(&mut self.program_draws),
        )?;
        let result = u16::try_from(index + 1).map_err(|_| GameError::IllegalAction)?;
        outcomes.push("die-rolled", || {
            json!({
                "result": result,
                "seat": seat,
                "sides": sides,
                "sourceInstanceId": frame.source.instance_id,
            })
        });
        Ok(result)
    }

    /// A dying minion strikes before it is gone. Those it kills die after the others of its wave,
    /// like the ones its own damage kills.
    pub(in crate::game) fn op_dying_strike(
        &mut self,
        frame: &EffectFrame,
        recipients: UnitSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(((instance_id, kind, seat), targets)) =
            self.program_strike(frame, Striker::Source, recipients)?
        else {
            return Ok(());
        };
        let strike = self.combatant_strike_stats_with(kind, seat, &instance_id, None)?;
        let mut amounts = targets
            .iter()
            .map(|(target, kind, seat)| {
                self.nearby_unit_strike_amount(
                    strike.amount,
                    strike.additive_bonus,
                    *kind,
                    *seat,
                    target,
                )
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        amounts.dedup();
        let (&[amount], true) = (
            &amounts[..],
            strike.consumed_artifacts.is_empty() && !strike.heals_controller_for_strike_damage,
        ) else {
            return Err(GameError::UnsupportedMechanic(
                "a dying minion's changed strike is unresolved".to_owned(),
            ));
        };
        if amount == 0 {
            return Ok(());
        }
        let casualties = self.apply_area_damage(
            targets,
            amount,
            crate::game::UnitDamageSource {
                card: strike.card,
                origin: crate::game::DamageOrigin::Other,
                current_power: strike.current_power,
                lethal: strike.lethal,
            },
            ("strike-damage-allocated", &instance_id),
            outcomes,
        )?;
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        self.record_deathrite_casualties(frame, &casualties, outcomes)
    }

    /// Strikes every recipient at once and says whether a strike happened. The caller then
    /// resumes the program behind whatever the strike left open.
    pub(in crate::game) fn op_strike(
        &mut self,
        frame: &mut EffectFrame,
        striker: Striker,
        recipients: UnitSet,
        die: Option<u8>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(((instance_id, kind, seat), targets)) =
            self.program_strike(frame, striker, recipients)?
        else {
            return Ok(false);
        };
        let targets: Vec<_> = targets
            .into_iter()
            .map(|(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            })
            .collect();
        let rolled = match die {
            Some(sides) => Some(self.roll_die(frame, sides, outcomes)?),
            None => None,
        };
        let strike = self.combatant_strike_stats_with(kind, seat, &instance_id, rolled)?;
        // Ending Stealth can change who controls a minion, and more can follow from that.
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        self.resolve_effect_strikes(
            &EffectStrikes {
                source: match kind {
                    UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                    UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
                },
                targets,
                strike,
                reveal_source: true,
                return_phase: self.position.phase,
                return_seat: self.position.active_seat,
            },
            outcomes,
        )?;
        Ok(true)
    }
}
