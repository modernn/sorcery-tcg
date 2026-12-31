//! Strikes a program makes with one unit.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitKind, UnitSet, UnitTarget,
};
use crate::ability::Striker;
use crate::game::effect_strikes::EffectStrikes;

impl Game {
    /// Strikes every recipient at once and says whether a strike happened. The caller then
    /// resumes the program behind whatever the strike left open.
    pub(in crate::game) fn op_strike(
        &mut self,
        frame: &mut EffectFrame,
        striker: Striker,
        recipients: UnitSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let striker = match striker {
            Striker::Source => UnitSet::Source,
            Striker::Target => UnitSet::Target,
            Striker::Chosen => UnitSet::Chosen,
        };
        let Some((instance_id, kind, seat)) = self.effect_recipients(frame, striker)?.pop() else {
            return Ok(false);
        };
        if kind == UnitKind::Minion
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == instance_id)
                .is_none_or(|unit| self.minion_is_disabled(unit))
        {
            return Ok(false);
        }
        let targets: Vec<_> = self
            .effect_recipients(frame, recipients)?
            .into_iter()
            .map(|(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            })
            .collect();
        if targets.is_empty() {
            return Ok(false);
        }
        let strike = self.combatant_strike_stats(kind, seat, &instance_id)?;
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
