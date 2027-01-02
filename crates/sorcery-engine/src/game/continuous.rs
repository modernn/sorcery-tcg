//! Borrowed current-state layer slice: source activity, caster grants, then conditional disability.
//! No derived ability is stored in a position or printed card definition.
use super::{
    ArtifactPosition, AuraEffect, CardDefinition, CardFacts, Cell, ElementSet, Game, GameError,
    Region, Seat, TemporaryModifierKind, UnitKind, UnitPosition,
};
use crate::ability::MinionSuppression;
use crate::facts::{ArtifactEffect, MinionFacts};
use std::cell::OnceCell;

type CasterCapability = Option<Option<ElementSet>>;
type SupportedCaster<'a> = (&'a UnitPosition, CasterCapability);

pub(super) struct EffectiveView<'a> {
    game: &'a Game,
    capabilities: OnceCell<Vec<SupportedCaster<'a>>>,
    /// Whether a minion's shield from sites counts. Asking who is shielded must not ask it again.
    shields: bool,
    /// Whether what continuous effects silence or disable counts. Asking which of those work
    /// must not ask it again.
    statics: bool,
}

impl<'a> EffectiveView<'a> {
    pub(super) const fn new(game: &'a Game) -> Self {
        Self {
            game,
            capabilities: OnceCell::new(),
            shields: true,
            statics: true,
        }
    }

    /// The minion as it would be without continuous effects that silence or disable.
    pub(super) const fn without_statics(game: &'a Game) -> Self {
        Self {
            game,
            capabilities: OnceCell::new(),
            shields: true,
            statics: false,
        }
    }

    pub(super) const fn without_shields(game: &'a Game) -> Self {
        Self {
            game,
            capabilities: OnceCell::new(),
            shields: false,
            statics: true,
        }
    }

    pub(super) fn abilities_lost(&self, unit: &UnitPosition) -> bool {
        self.disabled(unit) || self.silenced(unit)
    }

    fn disables_kept(&self, unit: &UnitPosition) -> bool {
        if self.shields {
            self.game.disable_keeper(unit).is_some()
        } else {
            self.game.unshielded_disable_keeper(unit).is_some()
        }
    }

    pub(super) fn aura_covers_cell(&self, cell: Cell, effect: AuraEffect) -> bool {
        self.game.position.auras.iter().any(|aura| {
            aura.cells.contains(&cell)
                && matches!(&self.game.rules.cards[usize::from(aura.card.card_id.0)].facts,
                    CardFacts::Aura(facts) if facts.effect == effect)
        })
    }

    pub(super) fn artifact_active(&self, artifact: &ArtifactPosition) -> bool {
        // Location resolves this physical instance's current bearer, including footprint cell.
        self.game.artifact_location(artifact).is_ok_and(|location| {
            !(self.game.surface_location_exists(location.cell)
                && (self.aura_covers_cell(
                    location.cell,
                    AuraEffect::SilenceAffectedSitesAndArtifactsThere,
                ) || (location.region == Region::Surface
                    && self.aura_covers_cell(
                        location.cell,
                        AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites,
                    ))))
        })
    }

    pub(super) fn silenced(&self, unit: &UnitPosition) -> bool {
        if self.game.minion_is_unchangeable(unit) {
            return false;
        }
        unit.temporary_modifiers.has(TemporaryModifierKind::Silence)
            || (self.statics
                && self.game.static_minion_suppression(unit) == Some(MinionSuppression::Silenced))
            || self.silenced_cells(Game::unit_occupied_cells(unit), None)
            || (self.game.minion_facts_of(unit).also_artifact
                && Game::unit_occupied_cells(unit).iter().any(|cell| {
                    self.game.surface_location_exists(*cell)
                        && self.aura_covers_cell(
                            *cell,
                            AuraEffect::SilenceAffectedSitesAndArtifactsThere,
                        )
                }))
    }

    /// Whether an ability, its own or given, keeps the minion from being disabled. Silence takes that away.
    pub(super) fn cannot_be_disabled(&self, unit: &UnitPosition) -> bool {
        self.game.minion_is_unchangeable(unit)
            || (self.game.minion_facts_of(unit).cannot_be_disabled
                || unit
                    .temporary_modifiers
                    .has(TemporaryModifierKind::CannotBeDisabled))
                && !self.silenced(unit)
    }

    /// Rubble is a site here too. Entry queries may project the incoming site before its
    /// placement exists.
    pub(super) fn silenced_cells(&self, cells: &[Cell], incoming_site: Option<Cell>) -> bool {
        cells.iter().any(|cell| {
            (self.game.surface_location_exists(*cell) || incoming_site == Some(*cell))
                && self.aura_covers_cell(*cell, AuraEffect::SilenceMinionsAtAffectedSites)
        })
    }

    /// Whether an Aura disables minions standing here. Entry queries may project the incoming site.
    pub(super) fn disabled_atop(
        &self,
        (region, cells, seat): super::shield::Standing<'_>,
        incoming_site: Option<Cell>,
    ) -> bool {
        region == Region::Surface
            && cells.iter().any(|cell| {
                (self.game.surface_location_exists(*cell) || incoming_site == Some(*cell))
                    && self.aura_covers_cell(
                        *cell,
                        AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites,
                    )
            })
            && !self.game.shielded_from_all_but_units((region, cells, seat))
    }

    fn independently_disabled(&self, unit: &UnitPosition) -> bool {
        if self.cannot_be_disabled(unit) {
            return false;
        }
        if unit.disabled_until_damaged
            || (self.statics
                && self.game.static_minion_suppression(unit) == Some(MinionSuppression::Disabled))
            || unit
                .disable_effects
                .iter()
                .any(|effect| !effect.overstayed || self.disables_kept(unit))
            || self.game.gazed_at(unit)
            || self.game.minion_is_held(unit, self.disables_kept(unit))
            || self.disabled_atop(Game::minion_standing(unit), None)
        {
            return true;
        }
        let CardFacts::Minion(facts) =
            &self.game.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return true;
        };
        // Waterbound and Landbound survive the disability they cause, but Silence removes them.
        if !(facts.waterbound || facts.landbound || facts.outerbound) || self.silenced(unit) {
            return false;
        }
        let occupied = Game::unit_occupied_cells(unit);
        (facts.waterbound && !occupied.iter().any(|cell| self.game.is_water_site(*cell)))
            || (facts.outerbound && !Game::on_outer_square(occupied))
            || (facts.landbound && !occupied.iter().any(|cell| self.game.is_land_site(*cell)))
    }

    /// Stage-three capability: deliberately never queries conditional disability.
    fn supported_caster(&self, unit: &UnitPosition) -> CasterCapability {
        if self.independently_disabled(unit) {
            return None;
        }
        let CardFacts::Minion(facts) =
            &self.game.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return None;
        };
        // Silence takes the unit's own abilities; what an artifact makes it stays (ad3816bb).
        let own = !self.silenced(unit);
        let tower = own && self.game.minion_atop_tower_geometry(unit);
        if tower || (own && facts.spellcaster && facts.spellcaster_elements.is_none()) {
            return Some(None);
        }
        if self.game.standing_card_makes_spellcaster(unit)
            || unit
                .temporary_modifiers
                .has(TemporaryModifierKind::Spellcaster)
        {
            return Some(None);
        }
        let mut elements = (own && facts.spellcaster)
            .then_some(facts.spellcaster_elements)
            .flatten();
        for artifact in &self.game.position.artifacts {
            if artifact.carried_by(UnitKind::Minion, unit.controller, &unit.card.instance_id)
                && self.artifact_active(artifact)
                && let Ok(facts) = self.game.artifact_facts(artifact)
                && let Some(grant) = facts.bearer_spellcaster_elements
            {
                elements = Some(
                    grant
                        .iter()
                        .fold(elements.unwrap_or_default(), ElementSet::with),
                );
            }
        }
        elements.map(Some)
    }

    pub(super) fn disabled(&self, unit: &UnitPosition) -> bool {
        if self.independently_disabled(unit) {
            return true;
        }
        if self.silenced(unit) {
            return false;
        } // Silence removes this conditional ability, not basic actions.
        let CardFacts::Minion(facts) =
            &self.game.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return true;
        };
        if !facts.disabled_unless_adjacent_allied_spellcaster {
            return false;
        }
        // The unit answers for itself where it is asked about, which may be a step ahead of where
        // it stands in the realm, or before it enters.
        if self.supported_caster(unit).is_some() {
            return false;
        }
        self.lacks_adjacent_spellcaster(
            Some(&unit.card.instance_id),
            unit.controller,
            unit.region,
            Game::unit_occupied_cells(unit),
        )
    }

    /// Whether no allied Spellcaster in the realm stands here or adjacent. `asking` is the
    /// unit in question, which has already answered for itself. Unsupported Spirits never bootstrap a cycle.
    fn lacks_adjacent_spellcaster(
        &self,
        asking: Option<&super::IdentityHash>,
        controller: Seat,
        region: Region,
        occupied: &[Cell],
    ) -> bool {
        let avatar = &self.game.position.players[super::seat_index(controller)].avatar;
        if region == Region::Surface
            && Game::footprints_here_or_bordering(occupied, &[avatar.location])
        {
            return false;
        }
        !self.stage_three().iter().any(|(ally, capability)| {
            Some(&ally.card.instance_id) != asking
                && ally.controller == controller
                && ally.region == region
                && Game::footprints_here_or_bordering(occupied, Game::unit_occupied_cells(ally))
                && capability.is_some()
        })
    }

    /// [`Self::disabled`] by the conditional ability, for a minion that is about to enter. One
    /// that would itself be a Spellcaster is its own witness.
    pub(super) fn enters_without_spellcaster(
        &self,
        facts: &MinionFacts,
        controller: Seat,
        region: Region,
        cells: &[Cell],
    ) -> bool {
        facts.disabled_unless_adjacent_allied_spellcaster
            && !facts.spellcaster
            && !facts.gains_power_ranged_and_spellcaster_atop_tower
            && self.lacks_adjacent_spellcaster(None, controller, region, cells)
    }

    fn stage_three(&self) -> &[SupportedCaster<'a>] {
        self.capabilities.get_or_init(|| {
            self.game
                .position
                .units
                .iter()
                .map(|unit| (unit, self.supported_caster(unit)))
                .collect()
        })
    }

    /// What `unit` may cast. A silenced Spellcaster is still one for others but casts nothing.
    pub(super) fn caster(&self, unit: &UnitPosition) -> CasterCapability {
        if self.game.casts_from_collection(&unit.card.instance_id) {
            return Some(None);
        }
        if self.silenced(unit) {
            return None;
        }
        // Build the finite unconditional witness set once per borrowed view. Each supported
        // caster supplies its own witness; unsupported Spirits never bootstrap one another.
        self.stage_three()
            .iter()
            .find(|(candidate, _)| {
                candidate.card.instance_id == unit.card.instance_id
                    && candidate.card.realm_entry == unit.card.realm_entry
            })
            .map_or_else(
                || self.supported_caster(unit),
                |(_, capability)| *capability,
            )
    }
}

impl Game {
    pub(super) fn artifact_source_active(&self, artifact: &ArtifactPosition) -> bool {
        EffectiveView::new(self).artifact_active(artifact)
    }
}

/// What names artifacts alone doesn't look among the minions yet.
fn ensure_artifact_minions_supported(cards: &[CardDefinition]) -> Result<(), GameError> {
    let hybrid = cards
        .iter()
        .find(|card| matches!(&card.facts, CardFacts::Minion(facts) if facts.also_artifact));
    let artifacts_only = cards.iter().find(|card| {
        matches!(&card.facts, CardFacts::Magic(facts) if matches!(facts.effect,
            crate::facts::MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(_)
                | crate::facts::MagicEffect::DestroyTargetArtifact
                | crate::facts::MagicEffect::ReturnTargetArtifactFromOwnCemetery
                | crate::facts::MagicEffect::ReturnTargetArtifactToOwnerHand))
    });
    if let (Some(hybrid), Some(other)) = (hybrid, artifacts_only) {
        return Err(GameError::UnsupportedMechanic(format!(
            "{} is an artifact that {} would have to reach",
            hybrid.id, other.id
        )));
    }
    Ok(())
}

pub(super) fn ensure_suppression_context_supported(
    cards: &[CardDefinition],
) -> Result<(), GameError> {
    ensure_artifact_minions_supported(cards)?;
    for aura in cards.iter().filter(|card| {
        matches!(&card.facts, CardFacts::Aura(facts)
        if facts.effect == AuraEffect::SilenceAffectedSitesAndArtifactsThere)
    }) {
        if let Some(artifact) = cards.iter().find(|card| {
            matches!(&card.facts, CardFacts::Artifact(facts)
            if matches!(facts.effect, ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
                | ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(_)
                | ArtifactEffect::AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(_)))
        }) {
            return Err(GameError::UnsupportedMechanic(format!(
                "source suppression context {} + {} requires captured legacy artifact triggers",
                aura.id, artifact.id
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
