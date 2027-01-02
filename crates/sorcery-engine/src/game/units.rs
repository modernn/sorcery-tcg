//! Unit queries: targets, status, footprints, control and current stats.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

use crate::ability::LostKeyword;

impl Game {
    /// Whether a unit can still pay a tap cost: awake, untapped, and clear of summoning sickness.
    pub(super) fn unit_target_is_ready(&self, target: &UnitTarget) -> Result<bool, GameError> {
        match target {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(!avatar.tapped)
            }
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map(|unit| {
                    !unit.tapped
                        && !self.minion_is_disabled(unit)
                        && (!unit.summoning_sickness || self.minion_has_active_charge(unit))
                })
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn tap_unit_target(&mut self, target: &UnitTarget) -> Result<(), GameError> {
        match target {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &mut self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                avatar.tapped = true;
            }
            UnitTarget::Minion { instance_id, seat } => {
                self.position
                    .units
                    .iter_mut()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?
                    .tapped = true;
            }
        }
        Ok(())
    }

    pub(super) fn loose_artifact_instance_ids(
        &self,
        cell: Cell,
        region: Region,
    ) -> Vec<IdentityHash> {
        self.position
            .artifacts
            .iter()
            .filter(|artifact| {
                matches!(
                    artifact.placement,
                    ArtifactPlacement::Loose {
                        location,
                        region: artifact_region,
                    } if location == cell && artifact_region == region
                )
            })
            .map(|artifact| artifact.card.instance_id.clone())
            .collect()
    }

    pub(super) fn carried_artifact_instance_ids(&self, bearer: &UnitTarget) -> Vec<IdentityHash> {
        let kind = unit_target_kind(bearer);
        self.position
            .artifacts
            .iter()
            .filter(|artifact| artifact.carried_by(kind, bearer.seat(), bearer.instance_id()))
            .map(|artifact| artifact.card.instance_id.clone())
            .collect()
    }

    pub(super) fn apply_minion_control_change(
        &mut self,
        target: Option<&UnitTarget>,
        seat: Seat,
        source_instance_id: &IdentityHash,
        expiry: Option<TemporaryControlExpiry>,
        respect_ward: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(UnitTarget::Minion {
            instance_id,
            seat: target_seat,
        }) = target
        else {
            return Err(GameError::IllegalAction);
        };
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == *target_seat)
            .ok_or(GameError::IllegalAction)?;
        if unit.controller == seat {
            return Ok(false);
        }
        if respect_ward && unit.warded {
            unit.warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": target_seat }),
            );
            return Ok(false);
        }
        // The unit that leaves may be a late trigger's source or what switches it on.
        self.reject_late_turn_triggers()?;
        let from_seat = *target_seat;
        let transferred_id = instance_id.clone();
        self.position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == transferred_id)
            .ok_or(GameError::IllegalAction)?
            .controller = seat;
        self.position
            .temporary_controls
            .retain(|effect| effect.instance_id != transferred_id);
        if let Some(expiry) = expiry {
            self.position.temporary_controls.push(TemporaryControl {
                expiry,
                instance_id: transferred_id.clone(),
                revert_to: from_seat,
                source_instance_id: source_instance_id.clone(),
            });
        }
        outcomes.push("minion-control-changed", || {
            json!({
                "fromSeat": from_seat,
                "instanceId": instance_id,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        self.retarget_carried_minion_artifacts(&transferred_id, from_seat, seat);
        if expiry == Some(TemporaryControlExpiry::EndPhase) {
            self.apply_untap_minion(&transferred_id, seat, source_instance_id, outcomes)?;
        }
        self.settle_static_power_deaths(outcomes)?;
        Ok(true)
    }

    pub(super) fn revert_temporary_controls(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.revert_matching_temporary_controls(outcomes, |effect, _stealthed| {
            effect.expiry == TemporaryControlExpiry::EndPhase
        })
    }

    pub(super) fn revert_stealth_bound_controls(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.revert_matching_temporary_controls(outcomes, |effect, stealthed| {
            effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
        })
    }

    pub(super) fn revert_source_bound_controls(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let mut living: BTreeSet<_> = self
            .position
            .units
            .iter()
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        for player in &self.position.players {
            living.insert(player.avatar.card.instance_id.clone());
        }
        self.revert_matching_temporary_controls(outcomes, |effect, _stealthed| {
            effect.expiry == TemporaryControlExpiry::UntilSourceLeaves
                && !living.contains(&effect.source_instance_id)
        })
    }

    pub(super) fn revert_matching_temporary_controls(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
        should_revert: impl Fn(&TemporaryControl, bool) -> bool,
    ) -> Result<(), GameError> {
        if self.revert_matching_temporary_controls_without_settlement(outcomes, should_revert)? {
            self.settle_static_power_deaths(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn revert_matching_temporary_controls_without_settlement(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
        should_revert: impl Fn(&TemporaryControl, bool) -> bool,
    ) -> Result<bool, GameError> {
        let pending = std::mem::take(&mut self.position.temporary_controls);
        if pending.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        let mut remaining = Vec::new();
        for effect in pending {
            let Some(unit) = self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == effect.instance_id)
            else {
                continue;
            };
            if !should_revert(&effect, unit.stealthed) {
                remaining.push(effect);
                continue;
            }
            if unit.controller == effect.revert_to {
                continue;
            }
            // These units go back together, so what holds between them does not count.
            if !changed {
                self.reject_late_turn_triggers()?;
            }
            let from_seat = unit.controller;
            let instance_id = effect.instance_id.clone();
            let revert_to = effect.revert_to;
            let source_instance_id = effect.source_instance_id.clone();
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == instance_id)
                .ok_or(GameError::IllegalAction)?;
            unit.controller = revert_to;
            changed = true;
            outcomes.push("minion-control-changed", || {
                json!({
                    "fromSeat": from_seat,
                    "instanceId": instance_id,
                    "seat": revert_to,
                    "sourceInstanceId": source_instance_id,
                })
            });
            self.retarget_carried_minion_artifacts(&instance_id, from_seat, revert_to);
        }
        self.position.temporary_controls = remaining;
        Ok(changed)
    }

    /// Keeps carried Artifact bearer seats aligned with a minion's new controller.
    pub(super) fn retarget_carried_minion_artifacts(
        &mut self,
        instance_id: &IdentityHash,
        from_seat: Seat,
        to_seat: Seat,
    ) {
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Carried {
                bearer:
                    UnitTarget::Minion {
                        instance_id: bearer_id,
                        seat,
                    },
                ..
            } = &mut artifact.placement
                && *bearer_id == *instance_id
                && *seat == from_seat
            {
                *seat = to_seat;
            }
        }
    }

    /// Every unit the seat controls, Avatar first, mirroring the authoritative unit reference order.
    pub(super) fn seat_unit_targets(&self, seat: Seat) -> Vec<UnitTarget> {
        std::iter::once(UnitTarget::Avatar {
            instance_id: self.position.players[seat_index(seat)]
                .avatar
                .card
                .instance_id
                .clone(),
            seat,
        })
        .chain(
            self.position
                .units
                .iter()
                .filter(|unit| unit.controller == seat)
                .map(|unit| UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat,
                }),
        )
        .collect()
    }

    pub(super) fn artifact_facts(
        &self,
        artifact: &ArtifactPosition,
    ) -> Result<&ArtifactFacts, GameError> {
        let CardFacts::Artifact(facts) =
            &self.rules.cards[usize::from(artifact.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        Ok(facts)
    }

    /// Where an Artifact currently sits: its exact carried cell, the bearer's cell, or the cell it
    /// lies on.
    pub(super) fn artifact_location(
        &self,
        artifact: &ArtifactPosition,
    ) -> Result<Location, GameError> {
        self.artifact_placement_location(&artifact.placement)
    }

    pub(super) fn artifact_placement_location(
        &self,
        placement: &ArtifactPlacement,
    ) -> Result<Location, GameError> {
        match placement {
            ArtifactPlacement::Carried { bearer, cell } => {
                let location = self.unit_target_location(bearer)?;
                Ok(Location {
                    cell: cell.unwrap_or(location.cell),
                    region: location.region,
                })
            }
            ArtifactPlacement::Loose { location, region } => Ok(Location {
                cell: *location,
                region: *region,
            }),
        }
    }

    /// Total power the unit gains from the Artifacts it carries.
    pub(super) fn carried_power_bonus(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<u16, GameError> {
        let mut bonus = 0_u16;
        for artifact in &self.position.artifacts {
            if !artifact.carried_by(kind, seat, instance_id)
                || !self.artifact_source_active(artifact)
            {
                continue;
            }
            let facts = self.artifact_facts(artifact)?;
            // The enum fallback keeps hand-built legacy facts compatible while parsed manifests
            // normalize the old fixed value into bearer_power_bonus above.
            let artifact_bonus = facts
                .bearer_power_bonus
                .or_else(|| (facts.effect == ArtifactEffect::GrantsBearerPowerTwo).then_some(2));
            bonus = bonus
                .checked_add(artifact_bonus.map_or(0, u16::from))
                .ok_or(GameError::IllegalAction)?;
        }
        Ok(bonus)
    }

    /// Whether any carried Artifact grants the unit Lethal.
    pub(super) fn carried_lethal(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<bool, GameError> {
        for artifact in &self.position.artifacts {
            if artifact.carried_by(kind, seat, instance_id)
                && self.artifact_source_active(artifact)
                && self.artifact_facts(artifact)?.effect == ArtifactEffect::GrantsBearerLethal
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn unit_target_is_disabled(&self, target: &UnitTarget) -> Result<bool, GameError> {
        match target {
            UnitTarget::Avatar { .. } => Ok(false),
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map(|unit| self.minion_is_disabled(unit))
                .ok_or(GameError::IllegalAction),
        }
    }

    /// The turns on which this unit last picked up, dropped, and otherwise interacted.
    pub(super) fn unit_target_artifact_turns(
        &self,
        target: &UnitTarget,
    ) -> Result<UnitTurns, GameError> {
        match target {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(UnitTurns {
                    dropped_artifacts: avatar.last_dropped_artifacts_turn,
                    interacted: avatar.last_interacted_turn,
                    picked_up_artifacts: avatar.last_picked_up_artifacts_turn,
                })
            }
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map(|unit| UnitTurns {
                    dropped_artifacts: unit.last_dropped_artifacts_turn,
                    interacted: unit.last_interacted_turn,
                    picked_up_artifacts: unit.last_picked_up_artifacts_turn,
                })
                .ok_or(GameError::IllegalAction),
        }
    }

    /// Advances the controller-turn counter on every Aura one seat conjured.
    ///
    /// Returns one record per counted Aura in realm order, carrying the identity, controller,
    /// owner, and the count it now stands at.
    pub(super) fn count_controller_turn_on_auras(
        &mut self,
        seat: Seat,
    ) -> Vec<(IdentityHash, Seat, Seat, u8)> {
        let mut counted = Vec::new();
        for aura in &mut self.position.auras {
            if aura.controller != seat {
                continue;
            }
            let CardFacts::Aura(facts) = &self.rules.cards[usize::from(aura.card.card_id.0)].facts
            else {
                continue;
            };
            if matches!(
                facts.effect,
                AuraEffect::SilenceMinionsAtAffectedSites
            | AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites
        | AuraEffect::SilenceAffectedSitesAndArtifactsThere
        | AuraEffect::AffectedSitesAreFlooded
        | AuraEffect::Continuous
                    | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
                    | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                    | AuraEffect::ShelterAffectedSitesUntilControllerTurn
 | AuraEffect::AtStartOfControllerTurnErupt(_)
| AuraEffect::AtEndOfEachTurnScorchThenMoveWest(_)
 | AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf
                    | AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf
                    | AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
            ) {
                continue;
            }
            aura.turn_counters = aura.turn_counters.saturating_add(1);
            counted.push((
                aura.card.instance_id.clone(),
                aura.controller,
                aura.card.owner,
                aura.turn_counters,
            ));
        }
        counted
    }

    /// Whether a minion currently receives Airborne combat benefits.
    pub(super) fn minion_is_airborne(&self, unit: &UnitPosition, facts: &MinionFacts) -> bool {
        unit.region == Region::Surface && self.minion_has_airborne(unit, facts)
    }

    /// Airborne availability; movement qualifies the region at the start of each step.
    pub(super) fn minion_has_airborne(&self, unit: &UnitPosition, facts: &MinionFacts) -> bool {
        self.minion_has_keyword(
            unit,
            facts.airborne,
            unit.temporary_modifiers
                .has(TemporaryModifierKind::Airborne)
                // Manifest validation rules out an unanswerable recipient query.
                || self
                    .static_grants_keyword(unit, crate::ability::StaticKeyword::Airborne)
                    .unwrap_or(false)
                || self.carrier_grants(unit, |carrier, facts| {
                    self.minion_has_airborne(carrier, facts)
                }),
        ) && !self.static_loses_keyword(unit, LostKeyword::Airborne)
            && !Self::unit_occupied_cells(unit).iter().any(|cell| {
                self.location_suppresses_airborne(Location {
                    cell: *cell,
                    region: unit.region,
                })
            })
    }

    pub(super) fn minion_is_disabled(&self, unit: &UnitPosition) -> bool {
        continuous::EffectiveView::new(self).disabled(unit)
    }

    pub(super) fn minion_facts_of(&self, unit: &UnitPosition) -> &MinionFacts {
        match &self.rules.cards[usize::from(unit.card.card_id.0)].facts {
            CardFacts::Minion(facts) => facts,
            _ => unreachable!("a unit in the realm is a minion"),
        }
    }

    /// Whether its own ability keeps the minion from being disabled.
    pub(super) fn minion_cannot_be_disabled(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| continuous::EffectiveView::new(self).cannot_be_disabled(unit))
    }

    /// Whether nothing but its own steps moves the minion: no push, pull, teleport, burrowing
    /// or submerging by something else.
    pub(super) fn minion_holds_fast(&self, instance_id: &IdentityHash) -> bool {
        self.minion_is_swallowed(instance_id) || self.minion_resists_teleport(instance_id)
    }

    /// The same for a teleport, which also frees a swallowed minion.
    pub(super) fn minion_resists_teleport(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| {
                unit.rings_realm
                    || self.minion_facts_of(unit).cannot_be_forcibly_moved
                        && !self.minion_abilities_lost(unit)
            })
    }

    /// Whether the minion covers the whole edge of the realm, so that it never goes anywhere.
    pub(super) fn minion_rings_realm(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .any(|unit| unit.rings_realm && unit.card.instance_id == *instance_id)
    }

    /// Takes off whatever an effect put on a minion that nothing changes, and keeps its fixed
    /// place on a square that exists.
    pub(super) fn settle_unchangeable_minions(&mut self) {
        let footing = Cell::OUTER_SQUARES
            .into_iter()
            .find(|cell| self.surface_location_exists(*cell));
        for index in 0..self.position.units.len() {
            if !self.position.units[index].rings_realm {
                continue;
            }
            let location = self.position.units[index].location;
            let stands =
                Cell::OUTER_SQUARES.contains(&location) && self.surface_location_exists(location);
            let unit = &mut self.position.units[index];
            unit.region = Region::Surface;
            unit.stealthed = false;
            unit.warded = false;
            unit.carried_lance_count = 0;
            unit.disable_effects.clear();
            unit.disabled_until_damaged = false;
            unit.temporary_modifiers = TemporaryModifiers::new();
            if let Some(cell) = footing.filter(|_| !stands) {
                unit.location = cell;
            }
        }
    }

    pub(super) fn minion_is_silenced(&self, unit: &UnitPosition) -> bool {
        continuous::EffectiveView::new(self).silenced(unit)
    }

    /// Whether the minion has lost its printed abilities: it is disabled or silenced.
    ///
    /// Silence removes only printed abilities and spellcasting (October 2026 rulebook, p. 35).
    /// Abilities granted by another effect and existing Ward or Stealth marks survive it, so
    /// ask [`Self::minion_is_disabled`] about those: Disable removes every ability (p. 33).
    pub(super) fn minion_abilities_lost(&self, unit: &UnitPosition) -> bool {
        let view = continuous::EffectiveView::new(self);
        view.disabled(unit) || view.silenced(unit)
    }

    /// Whether the minion has a keyword that it prints, that an effect granted, or both.
    /// Silence removes only the printed one; Disable removes both.
    pub(super) fn minion_has_keyword(
        &self,
        unit: &UnitPosition,
        printed: bool,
        granted: bool,
    ) -> bool {
        (printed && !self.minion_abilities_lost(unit))
            || (granted && !self.minion_is_unchangeable(unit) && !self.minion_is_disabled(unit))
    }

    /// Whether the minion has a region keyword, printed or given by a continuous effect.
    pub(super) fn minion_has_region_keyword(
        &self,
        unit: &UnitPosition,
        printed: bool,
        keyword: crate::ability::StaticKeyword,
    ) -> bool {
        // Manifest validation rules out an unanswerable recipient query.
        let granted = || {
            self.static_grants_keyword(unit, keyword).unwrap_or(false)
                || self.carrier_grants(unit, |carrier, facts| {
                    use crate::ability::StaticKeyword;
                    let printed = match keyword {
                        StaticKeyword::Burrowing => facts.burrowing,
                        StaticKeyword::Submerge => facts.submerge,
                        StaticKeyword::Voidwalk => return self.minion_can_voidwalk(carrier),
                        StaticKeyword::Airborne
                        | StaticKeyword::Charge
                        | StaticKeyword::Lethal
                        | StaticKeyword::Spellcaster => return false,
                    };
                    self.minion_has_region_keyword(carrier, printed, keyword)
                })
        };
        self.minion_has_keyword(unit, printed, false)
            || self.minion_has_keyword(unit, false, granted())
    }

    /// A minion entering where Silence or Disable already applies has no printed ability to
    /// give it a Ward or Stealth mark or a Lance. What a minion already holds is not
    /// affected by a later Silence.
    pub(super) fn without_silenced_entry_marks(&self, mut unit: UnitPosition) -> UnitPosition {
        unit.rings_realm = self.minion_facts_of(&unit).occupies_outer_squares;
        if continuous::EffectiveView::new(self).silenced(&unit) || self.minion_is_disabled(&unit) {
            unit.stealthed = false;
            unit.warded = false;
            unit.carried_lance_count = 0;
        }
        unit
    }

    /// A Stealth mark the minion already has survives Silence but not Disable.
    pub(super) fn minion_has_active_stealth(&self, unit: &UnitPosition) -> bool {
        unit.stealthed
            && !self.minion_is_disabled(unit)
            && !self.static_loses_keyword(unit, LostKeyword::Stealth)
    }

    /// Whether any of `cells` is on the edge of the realm, where a square borders fewer than four.
    pub(super) fn on_outer_square(cells: &[Cell]) -> bool {
        cells
            .iter()
            .any(|cell| cell.bordering(crate::board::JoinedEdges::default()).count() < 4)
    }

    /// Printed Tower is a characteristic; legacy qualification is an ability.
    pub(super) fn site_qualifies_as_tower(site: &SiteFacts, abilities_lost: bool) -> bool {
        site.subtypes
            .as_deref()
            .is_some_and(|names| names.iter().any(|name| name == "Tower"))
            || (site.is_tower && !abilities_lost)
    }

    /// Reports whether an active surface minion stands on a Tower it can draw from.
    pub(super) fn minion_atop_tower(&self, unit: &UnitPosition) -> bool {
        !self.minion_abilities_lost(unit) && self.minion_atop_tower_geometry(unit)
    }

    /// Stage-three Tower condition, without recursively asking for conditional disability.
    pub(super) fn minion_atop_tower_geometry(&self, unit: &UnitPosition) -> bool {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        facts.gains_power_ranged_and_spellcaster_atop_tower
            && unit.region == Region::Surface
            && Self::unit_occupied_cells(unit).iter().any(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| {
                        matches!(
                            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                            CardFacts::Site(site_facts)
                                if Self::site_qualifies_as_tower(site_facts, self.site_abilities_lost(*cell))
                        )
                    })
            })
    }

    pub(super) fn minion_is_ranged(&self, unit: &UnitPosition, facts: &MinionFacts) -> bool {
        self.minion_has_keyword(
            unit,
            facts.ranged || self.minion_atop_tower(unit),
            unit.temporary_modifiers.has(TemporaryModifierKind::Ranged)
                || self
                    .static_ranged_steps(Self::minion_subject(unit, facts))
                    .is_some(),
        )
    }

    pub(super) fn has_nearby_enemy(&self, unit: &UnitPosition) -> bool {
        let enemy_avatar = &self.position.players[seat_index(other_seat(unit.controller))].avatar;
        (unit.region == Region::Surface
            && Self::footprints_nearby(
                Self::unit_occupied_cells(unit),
                std::slice::from_ref(&enemy_avatar.location),
            ))
            || self.position.units.iter().any(|enemy| {
                enemy.controller != unit.controller
                    && enemy.region == unit.region
                    && Self::footprints_nearby(
                        Self::unit_occupied_cells(unit),
                        Self::unit_occupied_cells(enemy),
                    )
            })
    }

    pub(super) fn site_scope_contains(
        scope: SiteCountScope,
        anchor: Cell,
        candidate: Cell,
    ) -> bool {
        match scope {
            SiteCountScope::Adjacent => anchor
                .bordering(crate::board::JoinedEdges::default())
                .any(|cell| cell == candidate),
            SiteCountScope::Nearby => {
                anchor == candidate
                    || anchor
                        .bordering(crate::board::JoinedEdges::default())
                        .any(|cell| cell == candidate)
                    || anchor
                        .diagonals(crate::board::JoinedEdges::default())
                        .any(|cell| cell == candidate)
            }
            SiteCountScope::Realm => true,
        }
    }

    pub(super) fn count_sites(
        &self,
        query: SiteCountQuery,
        seat: Seat,
        source_cell: Cell,
        source_card_id: CardId,
    ) -> usize {
        Cell::ALL
            .into_iter()
            .filter(|candidate| Self::site_scope_contains(query.scope, source_cell, *candidate))
            .filter(|cell| {
                let Some(site) = self.position.sites[cell.index()].as_ref() else {
                    return false;
                };
                (query.controller == SiteCountController::Any
                    || (query.controller == SiteCountController::Controlled
                        && site.controller == seat)
                    || (query.controller == SiteCountController::Enemy && site.controller != seat))
                    && (!query.same_card || site.card.card_id == source_card_id)
                    && (query.occupant == SiteCountOccupant::Any
                        || (query.occupant == SiteCountOccupant::EnemyAtop
                            && self.site_has_enemy_atop(seat, *cell)))
            })
            .count()
    }

    pub(super) fn site_has_enemy_atop(&self, seat: Seat, cell: Cell) -> bool {
        if self.position.sites[cell.index()].is_none() {
            return false;
        }
        let enemy = other_seat(seat);
        self.position.players[seat_index(enemy)].avatar.location == cell
            || self.position.units.iter().any(|unit| {
                unit.controller == enemy
                    && unit.region == Region::Surface
                    && Self::unit_occupies_cell(unit, cell)
            })
    }

    pub(super) fn unit_occupied_cells(unit: &UnitPosition) -> &[Cell] {
        if unit.rings_realm {
            return &Cell::OUTER_SQUARES;
        }
        unit.occupied_cells.as_ref().map_or_else(
            || std::slice::from_ref(&unit.location),
            |area| area.as_slice(),
        )
    }

    pub(super) fn unit_occupies_cell(unit: &UnitPosition, cell: Cell) -> bool {
        Self::unit_occupied_cells(unit).contains(&cell)
    }

    pub(super) fn summon_occupied_cells<'a>(
        cell: &'a Cell,
        cells: Option<&'a SquareArea>,
    ) -> &'a [Cell] {
        cells.map_or(std::slice::from_ref(cell), |area| area.as_slice())
    }

    pub(super) fn minion_square_areas(
        minion: &MinionFacts,
    ) -> impl Iterator<Item = SquareArea> + '_ {
        Cell::SQUARE_AREAS.into_iter().chain(
            minion
                .joined_edges
                .top_bottom
                .then_some(Cell::WRAPPED_SQUARE_AREAS)
                .into_iter()
                .flatten(),
        )
    }

    pub(super) fn minion_joined_edges(&self, unit: &UnitPosition) -> JoinedEdges {
        let facts = self.minion_facts_of(unit);
        let given = self.static_joined_edges(Self::minion_subject(unit, facts));
        if self.minion_abilities_lost(unit) {
            return given;
        }
        let own = self.edges_joined_by(facts);
        JoinedEdges {
            top_bottom: own.top_bottom || given.top_bottom,
            sides: own.sides || given.sides,
        }
    }

    pub(super) fn unit_target_joined_edges(&self, target: &UnitTarget) -> JoinedEdges {
        match target {
            UnitTarget::Avatar { seat, .. } => self.static_joined_edges(self.avatar_subject(*seat)),
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map_or_else(JoinedEdges::default, |unit| self.minion_joined_edges(unit)),
        }
    }

    pub(super) fn translate_footprint(
        area: SquareArea,
        from: Cell,
        to: Cell,
        joined_edges: JoinedEdges,
    ) -> Option<SquareArea> {
        translated_square_connecting(area, from, to, joined_edges)
    }

    /// Controlled surface minions standing on any cell of the summoning footprint.
    pub(super) fn sacrifice_minions_at_summoning_location(
        &self,
        seat: Seat,
        cell: Cell,
        cells: Option<&SquareArea>,
    ) -> Vec<IdentityHash> {
        let occupied = Self::summon_occupied_cells(&cell, cells);
        let mut candidates = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.controller == seat
                    && unit.region == Region::Surface
                    && !unit.death_marked
                    && occupied
                        .iter()
                        .any(|occupied_cell| Self::unit_occupies_cell(unit, *occupied_cell))
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect::<Vec<_>>();
        candidates.sort_unstable();
        candidates
    }

    pub(super) fn footprints_nearby(source: &[Cell], target: &[Cell]) -> bool {
        source.iter().any(|source_cell| {
            target.contains(source_cell)
                || source_cell
                    .bordering(crate::board::JoinedEdges::default())
                    .chain(source_cell.diagonals(crate::board::JoinedEdges::default()))
                    .any(|cell| target.contains(&cell))
        })
    }

    pub(super) fn footprints_bordering(source: &[Cell], target: &[Cell]) -> bool {
        source.iter().any(|source_cell| {
            source_cell
                .bordering(crate::board::JoinedEdges::default())
                .any(|cell| target.contains(&cell))
        })
    }

    pub(super) fn footprints_here_or_bordering(source: &[Cell], target: &[Cell]) -> bool {
        source.iter().any(|source_cell| {
            target.contains(source_cell)
                || source_cell
                    .bordering(crate::board::JoinedEdges::default())
                    .any(|cell| target.contains(&cell))
        })
    }

    pub(super) fn chain_magic_targets(
        &self,
        seat: Seat,
        caster: &UnitTarget,
        previous: &UnitTarget,
        selected: &[UnitTarget],
    ) -> Result<Vec<UnitTarget>, GameError> {
        let caster_region = self.unit_target_region(caster)?;
        let previous_kind = match previous {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        let previous_cells =
            self.combatant_occupied_cells(previous_kind, previous.seat(), previous.instance_id())?;
        let mut targets = Vec::new();
        for target_seat in [Seat::North, Seat::South] {
            let avatar = &self.position.players[seat_index(target_seat)].avatar;
            let target = UnitTarget::Avatar {
                instance_id: avatar.card.instance_id.clone(),
                seat: target_seat,
            };
            if caster_region == Region::Surface
                && !selected
                    .iter()
                    .any(|chosen| chosen.instance_id() == target.instance_id())
                && !self.magic_cannot_target(target.instance_id())
                && Self::footprints_nearby(previous_cells, std::slice::from_ref(&avatar.location))
            {
                targets.push(target);
            }
        }
        targets.extend(self.position.units.iter().filter_map(|unit| {
            if unit.region != caster_region
                || selected
                    .iter()
                    .any(|chosen| chosen.instance_id() == &unit.card.instance_id)
                || (selected.is_empty() && unit.card.instance_id == *caster.instance_id())
                || (unit.controller != seat && self.minion_has_active_stealth(unit))
                || self.magic_cannot_target(&unit.card.instance_id)
                || !Self::footprints_nearby(previous_cells, Self::unit_occupied_cells(unit))
            {
                return None;
            }
            Some(UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat: unit.controller,
            })
        }));
        targets.sort_unstable_by(|left, right| left.instance_id().cmp(right.instance_id()));
        Ok(targets)
    }

    pub(super) fn unit_target_region(&self, target: &UnitTarget) -> Result<Region, GameError> {
        match target {
            UnitTarget::Avatar { instance_id, seat } => (self.position.players[seat_index(*seat)]
                .avatar
                .card
                .instance_id
                == *instance_id)
                .then_some(Region::Surface)
                .ok_or(GameError::IllegalAction),
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map(|unit| unit.region)
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn unit_target_occupied_cells(
        &self,
        target: &UnitTarget,
    ) -> Result<&[Cell], GameError> {
        let kind = match target {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        self.combatant_occupied_cells(kind, target.seat(), target.instance_id())
    }

    pub(super) fn combatant_occupied_cells(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<&[Cell], GameError> {
        match kind {
            UnitKind::Avatar => {
                let avatar = &self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(std::slice::from_ref(&avatar.location))
            }
            UnitKind::Minion => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                .map(Self::unit_occupied_cells)
                .ok_or(GameError::IllegalAction),
        }
    }

    /// Relocates one realm minion, settling the Voidwalk it may have borrowed from a Planar Gate.
    pub(super) fn move_minion_to(
        &mut self,
        instance_id: &IdentityHash,
        location: Location,
        destination_footprint: Option<SquareArea>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let old_sites = self.minion_occupied_site_incarnations(instance_id)?;
        if self.position.riders.is_empty() {
            self.relocate_minion(instance_id, location, destination_footprint)?;
            return self.apply_minion_site_entry_effects(instance_id, &old_sites, outcomes);
        }
        let mut moved = self.riders_before(instance_id)?;
        moved.insert(0, (instance_id.clone(), old_sites));
        self.relocate_minion_with_riders(instance_id, location, destination_footprint)?;
        self.apply_minion_site_entry_effect_group(
            moved.iter().map(|(id, sites)| (id, sites.as_slice())),
            outcomes,
        )
    }

    /// Moves one minion with all it carries and settles nothing. The caller owes the site entry
    /// effects, so several minions can move before any of them arrives.
    pub(super) fn relocate_minion(
        &mut self,
        instance_id: &IdentityHash,
        location: Location,
        destination_footprint: Option<SquareArea>,
    ) -> Result<(), GameError> {
        if self.rules.has_site_entry_effects && !self.carried_units(instance_id).is_empty() {
            return Err(GameError::UnsupportedMechanic(
                "a moved minion carries others onto a site that does something to them".to_owned(),
            ));
        }
        self.relocate_minion_with_riders(instance_id, location, destination_footprint)
    }

    /// The same, for a caller that also settles what the sites do to those it carries.
    pub(super) fn relocate_minion_with_riders(
        &mut self,
        instance_id: &IdentityHash,
        location: Location,
        destination_footprint: Option<SquareArea>,
    ) -> Result<(), GameError> {
        self.leave_carrier(instance_id, location);
        let retains = self.retains_planar_gate_voidwalk(instance_id, location);
        let unit_index = self
            .position
            .units
            .iter()
            .position(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        if self.position.units[unit_index].rings_realm {
            return Ok(());
        }
        let joined_edges = self.minion_joined_edges(&self.position.units[unit_index]);
        let before = Self::unit_occupied_cells(&self.position.units[unit_index]).to_vec();
        let layer = self.position.units[unit_index].region;
        let damages_left_sites = self
            .leaving_damage(&self.position.units[unit_index])
            .is_some();
        let unit = &mut self.position.units[unit_index];
        if let Some(area) = destination_footprint {
            unit.occupied_cells = Some(area);
        } else if let Some(area) = unit.occupied_cells {
            unit.occupied_cells = Some(
                Self::translate_footprint(area, unit.location, location.cell, joined_edges)
                    .ok_or(GameError::IllegalAction)?,
            );
        }
        let from = unit.location;
        let instance_id = unit.card.instance_id.clone();
        unit.location = location.cell;
        unit.planar_gate_voidwalk = retains;
        unit.region = location.region;
        self.end_rest(&instance_id);
        self.end_kept_disables(unit_index, (layer, &before));
        self.translate_carried_artifact_cells(&instance_id, from, location.cell);
        self.record_minion_trail(&instance_id, (layer, &before));
        if damages_left_sites {
            self.record_left_sites(&instance_id, &before)?;
        }
        self.record_entry(&instance_id, &before)?;
        if matches!(layer, Region::Underground | Region::Underwater)
            && location.region == Region::Surface
        {
            self.note_surfacing(&instance_id)?;
        }
        if layer != Region::Surface && self.rules.has_place_entry {
            // Coming up is entering the surface, also on a square it was already below.
            self.record_minion_ambush(&instance_id, &[])?;
            self.record_surfaced_artifacts(&instance_id)?;
        }
        if !self.position.riders.is_empty() {
            self.bring_riders(&instance_id, (layer, &before), location)?;
        }
        if self.position.held_minions.is_empty() {
            return Ok(());
        }
        self.carry_swallowed()
    }

    pub(super) fn minion_occupied_site_incarnations(
        &self,
        instance_id: &IdentityHash,
    ) -> Result<Vec<RealmReference>, GameError> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let mut sites = Vec::new();
        for cell in Self::unit_occupied_cells(unit) {
            let Some(site) = &self.position.sites[cell.index()] else {
                continue;
            };
            let reference = RealmReference::from_card(&site.card);
            if !sites.contains(&reference) {
                sites.push(reference);
            }
        }
        Ok(sites)
    }

    pub(super) fn apply_minion_site_entry_effects(
        &mut self,
        instance_id: &IdentityHash,
        old_sites: &[RealmReference],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.apply_minion_site_entry_effect_group(
            std::iter::once((instance_id, old_sites)),
            outcomes,
        )
    }

    pub(super) fn apply_minion_site_entry_effect_group<'a>(
        &mut self,
        entrants: impl IntoIterator<Item = (&'a IdentityHash, &'a [RealmReference])>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !self.rules.has_site_entry_effects {
            return Ok(());
        }
        let mut entries = Vec::new();
        for (instance_id, old_sites) in entrants {
            let unit = self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            let seat = unit.controller;
            let cells = Self::unit_occupied_cells(unit).to_vec();
            let new_sites = self.minion_occupied_site_incarnations(instance_id)?;
            let transition = SiteTransition::between(old_sites, &new_sites);
            for cell in cells {
                let Some(site) = &self.position.sites[cell.index()] else {
                    continue;
                };
                let reference = RealmReference::from_card(&site.card);
                if !transition.entered.contains(&reference)
                    || entries.iter().any(
                        |(_, prior, _, _, prior_instance, _): &(
                            Cell,
                            RealmReference,
                            SiteEntryEffect,
                            SiteEntryUsage,
                            IdentityHash,
                            Seat,
                        )| {
                            *prior == reference && prior_instance == instance_id
                        },
                    )
                    || self.site_abilities_lost(cell)
                {
                    continue;
                }
                let CardFacts::Site(facts) =
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                if facts.site_entry_usage == SiteEntryUsage::FirstEntry
                    && self.position.site_entry_uses.contains(&reference)
                {
                    continue;
                }
                if let Some(effect) = facts.site_entry_effect {
                    entries.push((
                        cell,
                        reference,
                        effect,
                        facts.site_entry_usage,
                        (*instance_id).clone(),
                        seat,
                    ));
                }
            }
        }

        // Eligibility above observes the provider-use state at group start. Consume only after
        // every successful entrant has contributed its occurrences.
        if !entries.is_empty() && self.position.units.iter().any(|unit| unit.death_marked) {
            return Err(GameError::UnsupportedMechanic(
                "site-entry effect during marked minion work".to_owned(),
            ));
        }
        for (_, source, _, usage, _, _) in &entries {
            if *usage == SiteEntryUsage::FirstEntry
                && !self.position.site_entry_uses.contains(source)
            {
                self.position.site_entry_uses.push(source.clone());
            }
        }
        for (cell, source, effect, _, instance_id, seat) in entries {
            outcomes.push("site-entry-triggered", || {
                json!({
                    "cell": cell,
                    "sourceInstanceId": source.instance_id(),
                    "targetInstanceId": instance_id,
                })
            });
            match effect {
                SiteEntryEffect::GrantStealthToEnteringMinion => self.apply_grant_stealth_minion(
                    &instance_id,
                    seat,
                    source.instance_id(),
                    outcomes,
                )?,
            }
        }
        Ok(())
    }

    pub(super) fn apply_summoned_minion_site_entry_effects(
        &mut self,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.apply_summoned_minion_site_entry_effect_group(std::iter::once(instance_id), outcomes)
    }

    pub(super) fn apply_summoned_minion_site_entry_effect_group<'a>(
        &mut self,
        instance_ids: impl IntoIterator<Item = &'a IdentityHash>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.apply_minion_site_entry_effect_group(
            instance_ids
                .into_iter()
                .map(|instance_id| (instance_id, &[][..])),
            outcomes,
        )
    }

    pub(super) fn translate_carried_artifact_cells(
        &mut self,
        instance_id: &IdentityHash,
        from: Cell,
        to: Cell,
    ) {
        if from == to {
            return;
        }
        for artifact in &mut self.position.artifacts {
            let ArtifactPlacement::Carried { bearer, cell } = &mut artifact.placement else {
                continue;
            };
            if bearer.instance_id() != instance_id {
                continue;
            }
            if let Some(current) = *cell {
                *cell = current.translated(from, to);
            }
        }
    }

    pub(super) fn forget_site_entry_usage(&mut self, card: &CardInstance) {
        let reference = RealmReference::from_card(card);
        self.position
            .site_entry_uses
            .retain(|used| used != &reference);
    }

    /// Which units are in the realm. A count alone misses a token that replaces a dead minion.
    pub(super) fn realm_units(&self) -> Vec<RealmReference> {
        let units = self.position.units.iter();
        units
            .map(|unit| RealmReference::from_card(&unit.card))
            .collect()
    }

    pub(super) fn settle_nearby_enemy_stealth(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() {
            return Ok(());
        }
        let mut moved_control = false;
        while self.settle_nearby_enemy_stealth_without_settlement(outcomes)? {
            // A unit that goes back to its owner can switch on another source.
            moved_control = true;
            self.settle_lost_ability_marks_without_settlement(outcomes)?;
        }
        if moved_control {
            self.settle_static_power_deaths(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn settle_nearby_enemy_stealth_without_settlement(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let control_changed = self.settle_continuous_control(outcomes)?;
        // ponytail: bounded O(units²) scan keeps speculative nodes allocation-free; index only
        // if profiling shows dense Scent Hound positions are a bottleneck.
        let mut previous_source: Option<usize> = None;
        loop {
            let source_index = self
                .position
                .units
                .iter()
                .enumerate()
                .filter(|(_, source)| {
                    if self.minion_abilities_lost(source) {
                        return false;
                    }
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(source.card.card_id.0)].facts
                    else {
                        return false;
                    };
                    facts.nearby_enemies_permanently_lose_stealth
                        && previous_source.is_none_or(|previous_index| {
                            source.card.instance_id
                                > self.position.units[previous_index].card.instance_id
                        })
                })
                .min_by(|(_, left), (_, right)| left.card.instance_id.cmp(&right.card.instance_id))
                .map(|(index, _)| index);
            let Some(source_index) = source_index else {
                break;
            };
            let source_controller = self.position.units[source_index].controller;
            let source_location = self.position.units[source_index].location;
            let source_area = self.position.units[source_index].occupied_cells;
            let source_region = self.position.units[source_index].region;
            let source_singleton = [source_location];
            let source_cells = source_area
                .as_ref()
                .map_or(source_singleton.as_slice(), |area| area.as_slice());
            for target_index in 0..self.position.units.len() {
                let target = &self.position.units[target_index];
                if target.controller == source_controller
                    || target.region != source_region
                    || !target.stealthed
                    || !Self::footprints_nearby(source_cells, Self::unit_occupied_cells(target))
                {
                    continue;
                }
                let event = (!outcomes.is_ignored()).then(|| {
                    (
                        target.card.instance_id.clone(),
                        target.controller,
                        self.position.units[source_index].card.instance_id.clone(),
                    )
                });
                self.position.units[target_index].stealthed = false;
                if let Some((instance_id, controller, source_instance_id)) = event {
                    outcomes.push("stealth-lost", || {
                        json!({
                            "instanceId": instance_id,
                            "seat": controller,
                            "sourceInstanceId": source_instance_id,
                        })
                    });
                }
            }
            previous_source = Some(source_index);
        }
        self.strip_marks(outcomes)?;
        let reverted = self.revert_matching_temporary_controls_without_settlement(
            outcomes,
            |effect, stealthed| {
                effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
            },
        )?;
        Ok(control_changed || reverted)
    }

    pub(super) fn avatar_current_stats(&self, seat: Seat) -> Result<(u16, u16), GameError> {
        let player = &self.position.players[seat_index(seat)];
        let CardFacts::Avatar(facts) =
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let instance_id = player.avatar.card.instance_id.clone();
        let location = player.avatar.location;
        let mut bonus = player
            .avatar
            .temporary_modifiers
            .amount(TemporaryModifierKind::Power)
            .map_err(|_| GameError::IllegalAction)?;
        bonus = bonus
            .checked_add(player.avatar.lasting_power)
            .ok_or(GameError::IllegalAction)?;
        bonus = bonus
            .checked_add(self.carried_power_bonus(UnitKind::Avatar, seat, &instance_id)?)
            .ok_or(GameError::IllegalAction)?;
        bonus = bonus
            .checked_add(self.static_power_bonus(super::statics::StaticSubject {
                instance_id: Some(&instance_id),
                kind: UnitKind::Avatar,
                controller: seat,
                region: Region::Surface,
                cells: std::slice::from_ref(&location),
                minion: None,
                incoming_site: None,
            })?)
            .ok_or(GameError::IllegalAction)?;
        Ok((
            u16::from(facts.attack)
                .checked_add(bonus)
                .ok_or(GameError::IllegalAction)?,
            u16::from(facts.defense)
                .checked_add(bonus)
                .ok_or(GameError::IllegalAction)?,
        ))
    }

    pub(super) fn minion_current_stats(
        &self,
        unit: &UnitPosition,
    ) -> Result<(u16, u16, bool), GameError> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if self.minion_is_unchangeable(unit) {
            return Ok((facts.attack.into(), facts.defense.into(), false));
        }
        let no_power = self.static_no_power(Self::minion_subject(unit, facts))?;
        let (attack, defense) = if no_power {
            (0, 0)
        } else {
            (facts.attack, facts.defense)
        };
        let mut bonus = unit
            .temporary_modifiers
            .amount(TemporaryModifierKind::Power)
            .map_err(|_| GameError::IllegalAction)?;
        bonus = bonus
            .checked_add(self.static_power_bonus(super::statics::StaticSubject {
                instance_id: Some(&unit.card.instance_id),
                kind: UnitKind::Minion,
                controller: unit.controller,
                region: unit.region,
                cells: Self::unit_occupied_cells(unit),
                minion: Some(facts),
                incoming_site: None,
            })?)
            .ok_or(GameError::IllegalAction)?;
        if self.minion_atop_tower(unit) {
            bonus = bonus.checked_add(2).ok_or(GameError::IllegalAction)?;
        }
        bonus = bonus
            .checked_add(self.carried_power_bonus(
                UnitKind::Minion,
                unit.controller,
                &unit.card.instance_id,
            )?)
            .ok_or(GameError::IllegalAction)?;
        let lethal = self.minion_has_keyword(
            unit,
            facts.lethal,
            unit.temporary_modifiers.has(TemporaryModifierKind::Lethal)
                || self.static_grants_keyword(unit, crate::ability::StaticKeyword::Lethal)?
                || self.carried_lethal(
                    UnitKind::Minion,
                    unit.controller,
                    &unit.card.instance_id,
                )?,
        );
        let loss = self.static_power_loss(Self::minion_subject(unit, facts))?;
        Ok((
            u16::from(attack)
                .checked_add(bonus)
                .ok_or(GameError::IllegalAction)?
                .saturating_sub(loss),
            u16::from(defense)
                .checked_add(bonus)
                .ok_or(GameError::IllegalAction)?
                .saturating_sub(loss),
            lethal,
        ))
    }

    pub(super) fn avatar_basic_movement_steps(
        &self,
        seat: Seat,
        avatar: &AvatarPosition,
    ) -> Result<usize, GameError> {
        let granted = self.static_movement_bonus(super::statics::StaticSubject {
            instance_id: Some(&avatar.card.instance_id),
            kind: UnitKind::Avatar,
            controller: seat,
            region: Region::Surface,
            cells: std::slice::from_ref(&avatar.location),
            minion: None,
            incoming_site: None,
        })?;
        Ok(1 + usize::from(granted)
            + usize::from(
                avatar
                    .temporary_modifiers
                    .amount(TemporaryModifierKind::Movement)
                    .map_err(|_| GameError::IllegalAction)?,
            ))
    }

    pub(super) fn minion_basic_movement_steps(
        &self,
        unit: &UnitPosition,
        facts: &MinionFacts,
    ) -> Result<usize, GameError> {
        if unit.rings_realm {
            return Ok(0);
        }
        if self.minion_is_disabled(unit) {
            return Ok(1);
        }
        // Silence removes the printed bonus and keeps a granted one.
        let printed = if self.minion_abilities_lost(unit) {
            0
        } else {
            facts.movement_bonus.unwrap_or(0)
        };
        Ok(1 + usize::from(printed)
            + usize::from(
                unit.temporary_modifiers
                    .amount(TemporaryModifierKind::Movement)
                    .map_err(|_| GameError::IllegalAction)?,
            )
            + usize::from(self.static_movement_bonus(Self::minion_subject(unit, facts))?))
    }

    pub(super) fn minion_caster_suffix(&self, seat: Seat, instance_id: &IdentityHash) -> String {
        if self.spellcaster_kind(seat, instance_id) == Some(UnitKind::Minion) {
            format!(" with minion {}…", &instance_id.as_str()[..15])
        } else {
            String::new()
        }
    }

    pub(super) fn spellcaster_location(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Location, GameError> {
        Ok(self.spellcaster_occupied_cells(seat, caster_instance_id)?.0)
    }

    pub(super) fn spellcaster_occupied_cells(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<(Location, &[Cell]), GameError> {
        let player = &self.position.players[seat_index(seat)];
        if player.avatar.card.instance_id == *caster_instance_id {
            return Ok((
                Location {
                    cell: player.avatar.location,
                    region: Region::Surface,
                },
                std::slice::from_ref(&player.avatar.location),
            ));
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *caster_instance_id)
            .ok_or(GameError::IllegalAction)?;
        Ok((
            Location {
                cell: unit.location,
                region: unit.region,
            },
            Self::unit_occupied_cells(unit),
        ))
    }
}
