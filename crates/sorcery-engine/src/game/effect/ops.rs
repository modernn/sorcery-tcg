//! Operation bodies of composed abilities, one file per family.

mod damage_grid;
mod projectile;

pub(in crate::game) use projectile::{ProjectileFlight, ProjectileStep, ShotDirection};

use super::{
    EffectFrame, Game, GameError, IdentityHash, OutcomeLog, ResolutionContinuation, Seat, UnitKind,
    json,
};
use crate::ability::DamageElement;
use crate::facts::ElementSet;
use crate::game::{DamageCasualties, DamageOrigin};

impl Game {
    /// Deals one group of damage, each unit its own amount, against one snapshot of defenses.
    fn deal_damage_group(
        &mut self,
        frame: &mut EffectFrame,
        hits: Vec<(IdentityHash, UnitKind, Seat, u16)>,
        element: Option<DamageElement>,
        allocated: &'static str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        if let Some(reference) = &frame.source.realm
            && let Some((kind, seat)) = self.referenced_unit(reference)
        {
            frame.source.damage = self
                .combatant_damage_stats(kind, seat, &reference.instance_id)?
                .1;
        }
        let mut source = frame.source.damage;
        if let Some(element) = element {
            source.origin = DamageOrigin::Ability(ElementSet::only(element.element()));
        }
        let statuses = hits
            .iter()
            .map(|(id, kind, seat, _)| self.unit_damage_status(*kind, *seat, id))
            .collect::<Result<Vec<_>, GameError>>()?;
        for (id, _, _, amount) in &hits {
            outcomes.push(allocated, || {
                let mut event = json!({
                    "amount": amount,
                    "sourceInstanceId": frame.source.instance_id,
                    "targetInstanceId": id,
                });
                if let Some(element) = element {
                    event["element"] = json!(element);
                }
                event
            });
        }
        let mut casualties = DamageCasualties::default();
        for ((id, kind, seat, amount), status) in hits.into_iter().zip(statuses) {
            let result = self.apply_simple_damage_with_status(
                kind, seat, &id, amount, source, status, outcomes,
            )?;
            if result.lethal_damage_dealt {
                casualties.minions.push(id);
            }
            if result.avatar_defeated && !casualties.avatars.contains(&seat) {
                casualties.avatars.push(seat);
            }
        }
        self.finish_damage_group(casualties.minions, casualties.avatars)
    }

    /// Settles an operation's deaths before the program's next operation.
    pub(in crate::game) fn settle_operation_deaths(
        &mut self,
        frame: EffectFrame,
        casualties: &DamageCasualties,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.begin_minion_deaths_with_continuation(
            &casualties.minions,
            &casualties.avatars,
            self.position.phase,
            self.position.active_seat,
            Some(ResolutionContinuation::Effect(Box::new(frame))),
            outcomes,
            None,
        )
    }
}
