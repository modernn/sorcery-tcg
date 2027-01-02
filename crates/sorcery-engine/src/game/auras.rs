//! Casting auras and terrain changes.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Conjures one Aura across its engine-issued cells.
    ///
    /// Two-by-two immobilize and Thunderstorm Auras keep that area grounded until the controller's
    /// third turn ends and dispels them. Flood and Drought use the same 2×2 footprint but do not
    /// hold the area or count controller turns. A start-turn site destruction Aura occupies one
    /// Ordinary or Exceptional site. An end-of-each-turn wandering Aura occupies one nearby site,
    /// remembers visited cells, and does not hold the area.
    pub(super) fn apply_cast_aura_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::CastAura {
            card_id,
            card_instance_id,
            caster_instance_id,
            cells,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let caster_kind = self
            .spellcaster_kind(seat, caster_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Main
            || !self
                .aura_cast_descriptors(seat)
                .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let player_index = seat_index(seat);
        let hand_index = self.position.players[player_index]
            .hand_spellbook
            .iter()
            .position(|card| card.instance_id == *card_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let compact_card_id =
            self.position.players[player_index].hand_spellbook[hand_index].card_id;
        let CardFacts::Aura(facts) = &self.rules.cards[usize::from(compact_card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let effect = facts.effect;
        let holds_immobilizing_area = matches!(
            effect,
            AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns
        );
        let tracks_visited_cells = matches!(
            effect,
            AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
        );
        let air = u16::try_from(facts.thresholds.get(Element::Air))
            .map_err(|_| GameError::IllegalAction)?;
        let cost = self.changed_cost(seat, (false, facts.rarity), facts.mana_cost, None);
        let paid_mana = u16::try_from(cost).map_err(|_| GameError::IllegalAction)?;
        let player = &mut self.position.players[player_index];
        let card = player.hand_spellbook.remove(hand_index);
        player.mana = player
            .mana
            .checked_sub(paid_mana)
            .ok_or(GameError::IllegalAction)?;
        player.air_thresholds_cast_this_turn = player
            .air_thresholds_cast_this_turn
            .map(|cast_air| cast_air.checked_add(air).ok_or(GameError::IllegalAction))
            .transpose()?;
        self.record_spellcast(caster_kind, seat, caster_instance_id)?;
        let instance_id = card.instance_id.clone();
        let owner = card.owner;
        if holds_immobilizing_area {
            self.position.immobile_areas.push(ImmobileArea {
                cells: cells.iter().copied().collect(),
                expires_at_seat: None,
                minions_at_sites_only: true,
                source_instance_id: instance_id.clone(),
                suppresses_airborne: true,
            });
        }
        let mut card = card;
        card.enter_realm()?;
        self.position.auras.push(AuraPosition {
            card,
            cells: cells.clone(),
            controller: seat,
            turn_counters: 0,
            visited_cells: if tracks_visited_cells {
                cells.iter().copied().collect()
            } else {
                BTreeSet::new()
            },
        });
        outcomes.push("aura-conjured", || {
            json!({
                "cardId": card_id,
                "casterInstanceId": caster_instance_id,
                "cells": cells,
                "instanceId": instance_id,
                "manaPaid": paid_mana,
                "owner": owner,
                "seat": seat,
            })
        });
        self.settle_after_terrain_aura(effect, cells, &instance_id, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn aura_effect_changes_site_water(effect: AuraEffect) -> bool {
        matches!(
            effect,
            AuraEffect::AffectedSitesAreFlooded
                | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
                | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
        )
    }

    pub(super) fn aura_changes_site_water(&self, aura: &AuraPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(aura.card.card_id.0)].facts,
            CardFacts::Aura(facts) if Self::aura_effect_changes_site_water(facts.effect)
        )
    }

    pub(super) fn settle_after_terrain_aura(
        &mut self,
        effect: AuraEffect,
        cells: &[Cell],
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !Self::aura_effect_changes_site_water(effect) {
            return Ok(());
        }
        self.settle_overlay_layers(cells);
        if matches!(
            effect,
            AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
        ) {
            self.apply_atlantean_fate_genesis(cells, source_instance_id, outcomes);
        }
        self.settle_region_occupancy(outcomes)?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        Ok(())
    }

    /// Relayers lower-layer occupants after Flood, Drought, or Fate leaves the realm.
    pub(super) fn settle_after_removed_terrain_aura(
        &mut self,
        cells: &[Cell],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.settle_overlay_layers(cells);
        self.settle_region_occupancy(outcomes)?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        Ok(())
    }

    /// Fate Genesis includes Ordinary sites; each occupant must have an underwater destination.
    /// Occupancy, not the anchor cell, decides who is atop an affected site.
    pub(super) fn apply_atlantean_fate_genesis(
        &mut self,
        cells: &[Cell],
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let (minion_ids, artifact_ids) = self.atlantean_fate_surface_occupants(cells);
        let mut submerged = self.submerge_fate_minions(minion_ids, source_instance_id);
        submerged.extend(self.submerge_fate_artifacts(artifact_ids));
        Self::emit_fate_submerge_events(submerged, source_instance_id, outcomes);
    }

    pub(super) fn atlantean_fate_surface_occupants(
        &self,
        cells: &[Cell],
    ) -> (BTreeSet<IdentityHash>, BTreeSet<IdentityHash>) {
        let mut minion_ids = BTreeSet::new();
        let mut artifact_ids = BTreeSet::new();
        for cell in cells.iter().copied() {
            for unit in &self.position.units {
                if unit.region == Region::Surface && Self::unit_occupies_cell(unit, cell) {
                    minion_ids.insert(unit.card.instance_id.clone());
                }
            }
            for artifact in &self.position.artifacts {
                if let ArtifactPlacement::Loose {
                    location,
                    region: Region::Surface,
                } = artifact.placement
                    && location == cell
                {
                    artifact_ids.insert(artifact.card.instance_id.clone());
                }
            }
        }
        (minion_ids, artifact_ids)
    }

    pub(super) fn submerge_fate_minions(
        &mut self,
        minion_ids: BTreeSet<IdentityHash>,
        source: &IdentityHash,
    ) -> Vec<(IdentityHash, FateSubmerge)> {
        let mut submerged = Vec::new();
        for instance_id in minion_ids {
            let Some(index) = self
                .position
                .units
                .iter()
                .position(|unit| unit.card.instance_id == instance_id)
            else {
                continue;
            };
            // Forced submerge fails if any occupied cell has no underwater location.
            if self.position.units[index].region != Region::Surface
                || self.minion_holds_fast(&instance_id)
                || self.minion_stays_dry(&self.position.units[index])
                || self.minion_level_steadied(&self.position.units[index], source)
                || self.held_between_levels(index)
                || !Self::unit_occupied_cells(&self.position.units[index])
                    .iter()
                    .all(|cell| self.location_exists_in_region(*cell, Region::Underwater))
            {
                continue;
            }
            self.sink_minion(index, Region::Underwater);
            let cell = self.position.units[index].location;
            let seat = self.position.units[index].controller;
            submerged.push((
                instance_id.clone(),
                FateSubmerge::Minion {
                    cell,
                    instance_id,
                    seat,
                },
            ));
        }
        submerged
    }

    pub(super) fn submerge_fate_artifacts(
        &mut self,
        artifact_ids: BTreeSet<IdentityHash>,
    ) -> Vec<(IdentityHash, FateSubmerge)> {
        let mut submerged = Vec::new();
        for instance_id in artifact_ids {
            let Some(index) = self
                .position
                .artifacts
                .iter()
                .position(|artifact| artifact.card.instance_id == instance_id)
            else {
                continue;
            };
            let ArtifactPlacement::Loose {
                location,
                region: Region::Surface,
            } = self.position.artifacts[index].placement
            else {
                continue;
            };
            if !self.location_exists_in_region(location, Region::Underwater) {
                continue;
            }
            let owner = self.position.artifacts[index].card.owner;
            self.position.artifacts[index].placement = ArtifactPlacement::Loose {
                location,
                region: Region::Underwater,
            };
            submerged.push((
                instance_id.clone(),
                FateSubmerge::Artifact {
                    cell: location,
                    instance_id,
                    owner,
                },
            ));
        }
        submerged
    }

    pub(super) fn emit_fate_submerge_events(
        mut submerged: Vec<(IdentityHash, FateSubmerge)>,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        submerged.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        for (_, outcome) in submerged {
            match outcome {
                FateSubmerge::Minion {
                    cell,
                    instance_id,
                    seat,
                } => outcomes.push("minion-submerged", || {
                    json!({
                        "cell": cell,
                        "instanceId": instance_id,
                        "seat": seat,
                        "sourceInstanceId": source_instance_id,
                    })
                }),
                FateSubmerge::Artifact {
                    cell,
                    instance_id,
                    owner,
                } => outcomes.push("artifact-submerged", || {
                    json!({
                        "cell": cell,
                        "instanceId": instance_id,
                        "owner": owner,
                        "sourceInstanceId": source_instance_id,
                    })
                }),
            }
        }
    }
}
