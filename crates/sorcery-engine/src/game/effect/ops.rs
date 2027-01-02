//! Operation bodies of composed abilities, one file per family.

mod boons;
mod chosen_card;
mod counted;
mod damage_grid;
mod destroy_cards;
mod destroy_source;
mod draw_split;
mod fight_or_transform;
mod forced_steps;
mod heal_units;
mod lender;
mod link_sites;
mod may;
mod moving_sites;
mod projectile;
mod pull;
pub(super) mod quake;
mod replace_sites;
mod return_to_hand;
pub(super) mod rift;
mod sacrifice_site;
pub(super) mod snow;
mod special;
mod step;
mod strike;
mod submerge;
mod surface;
mod teleport;
mod throw;
mod transform_site;

pub(in crate::game) use projectile::{ProjectileFlight, ProjectileStep, ShotDirection};
pub(in crate::game) use pull::{PullPlan, unit_target};
pub(in crate::game) use step::StepRule;

use super::{
    EffectFrame, Game, GameError, IdentityHash, OutcomeLog, ResolutionContinuation, Seat, UnitKind,
    json,
};
use crate::ability::{DamageElement, EffectDuration};
use crate::facts::ElementSet;
use crate::game::{DamageCasualties, DamageOrigin};

impl Game {
    /// Whether the source is a minion that is disabled now, and so deals no damage. The caster of
    /// a Magic is not the source of its damage.
    fn effect_source_is_disabled(&self, frame: &EffectFrame) -> bool {
        frame.source.realm.as_ref().is_some_and(|reference| {
            self.referenced_unit(reference).is_some()
                && self.position.units.iter().any(|unit| {
                    unit.card.instance_id == *reference.instance_id()
                        && self.minion_is_disabled(unit)
                })
        })
    }

    /// Deals one group of damage, each unit its own amounts, against one snapshot of defenses.
    /// Several amounts to one unit are dealt together, but prevention meets each of them. The
    /// caller closes the group with [`Game::finish_damage_group`].
    fn deal_damage_group(
        &mut self,
        frame: &mut EffectFrame,
        hits: Vec<(IdentityHash, UnitKind, Seat, Vec<u16>)>,
        element: Option<DamageElement>,
        allocated: &'static str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        if self.effect_source_is_disabled(frame) {
            return Ok(DamageCasualties::default());
        }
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
        for (id, _, _, amounts) in &hits {
            outcomes.push(allocated, || {
                let mut event = json!({
                    "amount": amounts.iter().map(|amount| u32::from(*amount)).sum::<u32>(),
                    "sourceInstanceId": frame.source.instance_id,
                    "targetInstanceId": id,
                });
                if amounts.len() > 1 {
                    event["amounts"] = json!(amounts);
                }
                if let Some(element) = element {
                    event["element"] = json!(element);
                }
                event
            });
        }
        let mut casualties = DamageCasualties::default();
        for ((id, kind, seat, amounts), status) in hits.into_iter().zip(statuses) {
            let sources: Vec<_> = amounts.into_iter().map(|amount| (amount, source)).collect();
            let result =
                self.apply_unit_damage_transaction(kind, seat, &id, &sources, status, outcomes)?;
            if result.lethal_damage_dealt {
                casualties.minions.push(id);
            }
            if result.avatar_defeated && !casualties.avatars.contains(&seat) {
                casualties.avatars.push(seat);
            }
        }
        Ok(casualties)
    }

    /// Disables the minions a group of damage was meant for, before the group is closed and its
    /// dead are named.
    pub(in crate::game) fn disable_with_damage(
        &mut self,
        frame: &EffectFrame,
        recipients: &[(IdentityHash, UnitKind, Seat)],
        disables: Option<EffectDuration>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if disables.is_none() {
            return Ok(());
        }
        let minions: Vec<_> = recipients
            .iter()
            .filter(|(id, kind, seat)| {
                *kind == UnitKind::Minion
                    && !self.unit_shielded_from(frame.card_id, *kind, *seat, id)
            })
            .cloned()
            .collect();
        self.apply_disable_minions_until_next_turn(
            &minions,
            frame.source.controller,
            &frame.source.instance_id,
            outcomes,
        )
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
