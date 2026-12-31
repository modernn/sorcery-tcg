//! Healing a group of units.

use super::super::{EffectFrame, Game, GameError, OutcomeLog, UnitKind, UnitSet};
use crate::ability::HealAmount;

impl Game {
    /// Heals every recipient at once: each amount is read before anyone is healed. A minion that
    /// is already dying is past healing.
    pub(in crate::game) fn op_heal_units(
        &mut self,
        frame: &EffectFrame,
        recipients: UnitSet,
        amount: HealAmount,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let mut heals = Vec::new();
        for (instance_id, kind, seat) in self.effect_recipients(frame, recipients)? {
            if self
                .position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == instance_id && unit.death_marked)
            {
                continue;
            }
            let amount = match amount {
                HealAmount::Fixed(amount) => amount,
                HealAmount::BodyOfWater { .. } => {
                    let cells = self.combatant_occupied_cells(kind, seat, &instance_id)?;
                    u16::try_from(self.body_of_water_under(cells)?.len())
                        .map_err(|_| GameError::IllegalAction)?
                }
                HealAmount::Damage { .. } => {
                    self.position
                        .units
                        .iter()
                        .find(|unit| unit.card.instance_id == instance_id)
                        .ok_or_else(|| {
                            GameError::UnsupportedMechanic(
                                "healing the damage on an Avatar is unresolved".to_owned(),
                            )
                        })?
                        .damage
                }
            };
            heals.push((instance_id, kind, seat, amount));
        }
        let source = &frame.source.instance_id;
        for (instance_id, kind, seat, amount) in heals {
            match kind {
                UnitKind::Avatar => {
                    self.heal_avatar(seat, u64::from(amount), source, outcomes)?;
                }
                UnitKind::Minion => {
                    self.apply_heal_target_minion(&instance_id, seat, amount, source, outcomes)?;
                }
            }
        }
        Ok(())
    }
}
