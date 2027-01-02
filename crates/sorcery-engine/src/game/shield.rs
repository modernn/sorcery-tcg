//! Units that some cards can't affect: near a minion that keeps sites away from its allies, or near
//! a site that lets nothing but units reach them for a while.
//!
//! What can't affect a unit deals it no damage, doesn't move, tap, disable or destroy it and gives
//! it nothing. It can't be a target, though it may be chosen without targeting. A unit that stands on a site that moves goes along, and a
//! carried artifact keeps working.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::facts::{ArtifactEffect, AuraEffect, MagicEffect, SiteFacts};
use effect::{EffectFrame, SiteDestinationReference};

/// A site near which a player's units are affected only by units, until that player's next turn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UnitShield {
    site: SiteDestinationReference,
    seat: Seat,
}

impl UnitShield {
    pub(super) fn follow(&mut self, moved: &[(Cell, Cell)]) {
        self.site.follow(moved);
    }

    pub(super) fn value(&self) -> Value {
        json!({"expiresAtSeat": self.seat, "site": self.site.value()})
    }
}

/// Where a unit is and who controls it.
pub(super) type Standing<'a> = (Region, &'a [Cell], Seat);

impl Game {
    /// Whether the card, which is not a unit, can't affect a unit standing here.
    pub(super) fn shielded_from(&self, card: CardId, unit: Standing<'_>) -> bool {
        match &self.rules.cards[usize::from(card.0)].facts {
            CardFacts::Minion(_) | CardFacts::Avatar(_) => false,
            CardFacts::Site(_) => self.shielded_from_sites(unit),
            _ => self.shielded_from_all_but_units(unit),
        }
    }

    pub(super) fn shielded_from_all_but_units(&self, (region, cells, seat): Standing<'_>) -> bool {
        region != Region::Void
            && self.position.unit_shields.iter().any(|shield| {
                shield.seat == seat
                    && self
                        .site_destination_cell(&shield.site)
                        .is_some_and(|cell| Self::footprints_nearby(&[cell], cells))
            })
    }

    pub(super) fn shielded_from_sites(&self, unit: Standing<'_>) -> bool {
        let (region, cells, seat) = unit;
        self.shielded_from_all_but_units(unit)
            || self.position.units.iter().any(|guide| {
                self.minion_facts_of(guide)
                    .nearby_allies_unaffected_by_sites
                    && guide.controller == seat
                    && guide.region == region
                    && Self::footprints_nearby(Self::unit_occupied_cells(guide), cells)
                    // Its own shield can't be what keeps it from being disabled.
                    && !continuous::EffectiveView::without_shields(self).abilities_lost(guide)
            })
    }

    pub(super) fn minion_standing(unit: &UnitPosition) -> Standing<'_> {
        (
            unit.region,
            Self::unit_occupied_cells(unit),
            unit.controller,
        )
    }

    /// Whether the card can't affect this unit.
    pub(super) fn unit_shielded_from(
        &self,
        card: CardId,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> bool {
        if kind == UnitKind::Avatar {
            let location = self.position.players[seat_index(seat)].avatar.location;
            return self.shielded_from(card, (Region::Surface, &[location], seat));
        }
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| self.shielded_from(card, Self::minion_standing(unit)))
    }

    /// Leaves out the choices that target a unit the card can't affect.
    pub(super) fn retain_targetable(&self, card: CardId, choices: &mut Vec<MagicChoice>) {
        choices.retain(|choice| {
            choice.target.as_ref().is_none_or(|target| {
                let kind = unit_target_kind(target);
                !self.unit_shielded_from(card, kind, target.seat(), target.instance_id())
                    && !self.minion_shuns(card, target.instance_id())
            })
        });
    }

    /// Leaves out the minions the card can't affect.
    pub(super) fn keep_reachable(&self, card: CardId, minions: &mut Vec<IdentityHash>) {
        minions.retain(|id| !self.unit_shielded_from(card, UnitKind::Minion, Seat::North, id));
    }

    /// Until its controller's next turn, only units affect their units near the source site.
    pub(super) fn op_shield_nearby(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        for cell in self.effect_anchor(&frame.source)?.1 {
            let Some(site) = self.capture_site_destination(cell)? else {
                continue;
            };
            let source = &frame.source.instance_id;
            outcomes.push(
                "nearby-allies-shielded",
                || json!({"cell": cell, "expiresAtSeat": seat, "sourceInstanceId": source}),
            );
            self.position.unit_shields.push(UnitShield { site, seat });
        }
        // A minion here may be free of an Aura that disabled it.
        self.settle_overlay_layers(&[]);
        Ok(())
    }

    pub(super) fn end_unit_shields(&mut self, next_seat: Seat) {
        let shields = std::mem::take(&mut self.position.unit_shields);
        self.position.unit_shields = shields
            .into_iter()
            .filter(|shield| {
                shield.seat != next_seat && self.site_destination_cell(&shield.site).is_some()
            })
            .collect();
    }
}

/// An older fact of a site that reaches units without asking whether it can.
const fn site_reaches_past_shields(facts: &SiteFacts) -> bool {
    facts.airborne_minions_atop_move_freely_away
        || facts.connects_burrowed_allies
        || facts.genesis_enemies_lose_stealth
        || facts.genesis_heal_nearby_avatars
        || facts.genesis_immobilize_nearby_until_next_turn
        || facts.minions_here_gain_voidwalk_until_leaving_void
        || facts
            .prevents_units_with_power_at_least_from_entering
            .is_some()
        || facts.ranged_units_here_range_bonus
        || facts.site_entry_effect.is_some()
}

const fn aura_respects_shields(effect: AuraEffect) -> bool {
    matches!(
        effect,
        AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites
            | AuraEffect::AffectedSitesAreFlooded
            | AuraEffect::Continuous
            | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
            | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
            | AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf
            | AuraEffect::ShelterAffectedSitesUntilControllerTurn
            | AuraEffect::AtStartOfControllerTurnErupt(_)
            | AuraEffect::AtEndOfEachTurnScorchThenMoveWest(_)
    )
}

const fn artifact_respects_shields(effect: ArtifactEffect) -> bool {
    matches!(
        effect,
        ArtifactEffect::PassiveModifiers
            | ArtifactEffect::GrantsBearerLethal
            | ArtifactEffect::GrantsBearerPowerTwo
            | ArtifactEffect::SacrificeToCastOrdinaryFromCollection
            | ArtifactEffect::SurfacedSacrificeToDraw(_)
            | ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour
    )
}

const fn magic_respects_shields(effect: &MagicEffect) -> bool {
    matches!(
        effect,
        MagicEffect::Program(_)
            | MagicEffect::DamageRandomUnitAtLocation(_)
            | MagicEffect::BurrowTargetMinionOrArtifact
            | MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
            | MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps
            | MagicEffect::DestroyTargetArtifact
            | MagicEffect::DestroyTargetAura
            | MagicEffect::DestroyTargetSite
            | MagicEffect::DrawSites(_)
            | MagicEffect::DrawSiteThenMayPlayLandSite
            | MagicEffect::DrawSiteThenMayPlayWaterSite
            | MagicEffect::DrawSpells(_)
            | MagicEffect::MillSites(_)
            | MagicEffect::MillSpells(_)
            | MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal
    )
}

/// A game with a shield can't start beside a card that would reach past it.
pub(super) fn ensure_shields_supported(cards: &[CardDefinition]) -> Result<(), GameError> {
    let from_sites = cards.iter().any(|card| {
        matches!(&card.facts, CardFacts::Minion(facts)
            if facts.nearby_allies_unaffected_by_sites)
    });
    let from_all = cards.iter().any(|card| {
        matches!(&card.facts, CardFacts::Site(facts)
        if facts.genesis_program.as_ref().is_some_and(|program| {
            program.effects.contains(&crate::ability::Effect::ShieldNearby {})
        }))
    });
    if !from_sites && !from_all {
        return Ok(());
    }
    for card in cards {
        let fits = match &card.facts {
            CardFacts::Site(facts) => !site_reaches_past_shields(facts),
            CardFacts::Aura(facts) => !from_all || aura_respects_shields(facts.effect),
            CardFacts::Artifact(facts) => {
                !from_all
                    || artifact_respects_shields(facts.effect)
                        && !facts.nearby_strikes_against_units_deal_double_damage
            }
            CardFacts::Magic(facts) => !from_all || magic_respects_shields(&facts.effect),
            CardFacts::Minion(_) | CardFacts::Avatar(_) => true,
        };
        if !fits {
            return Err(GameError::UnsupportedMechanic(format!(
                "{} beside a card that keeps units from being affected",
                card.id
            )));
        }
    }
    Ok(())
}
