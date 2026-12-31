//! Random outcomes and the choices that replace them.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn lucky_charm_count(&self, seat: Seat) -> usize {
        self.position
            .artifacts
            .iter()
            .filter(|artifact| {
                self.artifact_source_active(artifact)
                    && artifact
                        .bearer()
                        .is_some_and(|bearer| bearer.seat() == seat)
                    && matches!(
                        &self.rules.cards[usize::from(artifact.card.card_id.0)].facts,
                        CardFacts::Artifact(facts)
                            if facts.effect
                                == ArtifactEffect::BearerControllerChoosesExtraRandomOutcome
                    )
            })
            .count()
    }

    pub(super) fn draw_random_outcomes(
        &mut self,
        seat: Seat,
        candidate_instance_ids: &[IdentityHash],
        purpose: &str,
        domain_kind: &'static str,
        random_draws: &mut Vec<EngineRandomDraw>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let mut outcome_instance_ids = Vec::new();
        for _ in 0..=self.lucky_charm_count(seat) {
            let index = draw_index(
                &mut self.position.prng,
                candidate_instance_ids.len(),
                purpose,
                domain_kind,
                Some(random_draws),
            )?;
            outcome_instance_ids.push(candidate_instance_ids[index].clone());
        }
        let mut unique = Vec::new();
        for instance_id in outcome_instance_ids {
            if !unique.contains(&instance_id) {
                unique.push(instance_id);
            }
        }
        Ok(unique)
    }

    #[expect(clippy::too_many_lines)]
    pub(super) fn lucky_random_outcome_request(
        &self,
        seat: Seat,
        descriptor: &ActionDescriptor,
    ) -> Option<LuckyRandomRequest> {
        if self.lucky_charm_count(seat) == 0 {
            return None;
        }
        let player = &self.position.players[seat_index(seat)];
        match descriptor {
            ActionDescriptor::CastMagic {
                card_instance_id,
                target_location,
                ..
            } => {
                let card = player
                    .hand_spellbook
                    .iter()
                    .find(|card| card.instance_id == *card_instance_id);
                let card = card?;
                let CardFacts::Magic(facts) = &self.rules.cards[usize::from(card.card_id.0)].facts
                else {
                    return None;
                };
                if facts.effect == MagicEffect::SummonRandomMinionFromAnyCemetery {
                    let candidates = self.cemetery_minion_candidates();
                    return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                        candidate_instance_ids: candidates,
                        domain_kind: "dead_minion_instance_candidate",
                        purpose: "magic_random_dead_minion".to_owned(),
                    });
                }
                if let (MagicEffect::DamageRandomUnitAtLocation(_), Some(location)) =
                    (&facts.effect, target_location)
                {
                    let candidates = self
                        .units_at_location(*location)
                        .into_iter()
                        .map(|(instance_id, ..)| instance_id)
                        .collect::<Vec<_>>();
                    return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                        candidate_instance_ids: candidates,
                        domain_kind: "unit_index_candidate",
                        purpose: "magic_random_unit_at_location".to_owned(),
                    });
                }
            }
            ActionDescriptor::ResolveStartTurnTrigger {
                lure_target_instance_id,
                source_instance_id,
                ..
            } => {
                if lure_target_instance_id.is_some() {
                    return None;
                }
                let unit = self.start_turn_trigger_unit(seat, source_instance_id)?;
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return None;
                };
                if !facts.at_start_of_controller_turn_teleport_to_random_site_or_void {
                    return None;
                }
                let candidates = self
                    .random_site_or_void_locations_for_unit(unit, facts)
                    .into_iter()
                    .map(|(instance_id, _)| instance_id)
                    .collect::<Vec<_>>();
                return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                    candidate_instance_ids: candidates,
                    domain_kind: "realm_site_or_void_location",
                    purpose: "start_turn_random_teleport".to_owned(),
                });
            }
            ActionDescriptor::SummonMinion {
                card_instance_id,
                payment_mode: Some(SummonPaymentMode::RandomCardDiscard),
                ..
            } => {
                let mut candidates = player
                    .hand_atlas
                    .iter()
                    .map(|card| card.instance_id.clone())
                    .collect::<Vec<_>>();
                candidates.extend(
                    player
                        .hand_spellbook
                        .iter()
                        .filter(|card| card.instance_id != *card_instance_id)
                        .map(|card| card.instance_id.clone()),
                );
                return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                    candidate_instance_ids: candidates,
                    domain_kind: "card_index_candidate",
                    purpose: "summon_random_card_discard_cost".to_owned(),
                });
            }
            ActionDescriptor::ActivateDiscardRandomDamage {
                source_instance_id, ..
            } => {
                let source = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *source_instance_id);
                let source = source?;
                let candidates = self
                    .units_sharing_footprint(source, false)
                    .into_iter()
                    .map(|(instance_id, ..)| instance_id)
                    .collect::<Vec<_>>();
                return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                    candidate_instance_ids: candidates,
                    domain_kind: "unit_index_candidate",
                    purpose: "discard_spell_random_other_unit_here".to_owned(),
                });
            }
            ActionDescriptor::ActivateSparkmage {
                source_instance_id,
                target_location,
            } => {
                let candidates = self
                    .random_unit_candidates_at_location(*target_location, Some(source_instance_id))
                    .into_iter()
                    .map(|(instance_id, ..)| instance_id)
                    .collect::<Vec<_>>();
                return (!candidates.is_empty()).then(|| LuckyRandomRequest {
                    candidate_instance_ids: candidates,
                    domain_kind: "unit_index_candidate",
                    purpose: "sparkmage_random_other_unit_at_nearby_location".to_owned(),
                });
            }
            _ => {}
        }
        None
    }

    pub(super) fn cemetery_minion_candidates(&self) -> Vec<IdentityHash> {
        let mut candidates = Vec::new();
        for owner in [Seat::North, Seat::South] {
            for card in &self.position.players[seat_index(owner)].cemetery {
                if matches!(
                    self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Minion(_)
                ) {
                    candidates.push(card.instance_id.clone());
                }
            }
        }
        candidates.sort_unstable();
        candidates
    }

    pub(super) fn random_site_or_void_locations(
        &self,
    ) -> Vec<(IdentityHash, RandomSiteOrVoidDestination)> {
        Cell::ALL
            .into_iter()
            .filter_map(|cell| {
                if self.position.rubble[cell.index()].is_some() {
                    return None;
                }
                let region = if self.position.sites[cell.index()].is_some() {
                    Region::Surface
                } else {
                    Region::Void
                };
                let location = Location { cell, region };
                let instance_id = identity_hash(&json!({
                    "cell": cell.to_string(),
                    "kind": "random-site-or-void-location",
                    "region": match region {
                        Region::Surface => "surface",
                        Region::Underground => "underground",
                        Region::Underwater => "underwater",
                        Region::Void => "void",
                    },
                }))
                .ok()?;
                Some((
                    instance_id,
                    RandomSiteOrVoidDestination {
                        location,
                        cells: None,
                    },
                ))
            })
            .collect()
    }

    pub(super) fn random_site_or_void_locations_for_unit(
        &self,
        _unit: &UnitPosition,
        facts: &MinionFacts,
    ) -> Vec<(IdentityHash, RandomSiteOrVoidDestination)> {
        if facts.occupies_square_area_two {
            Self::minion_square_areas(facts)
                .filter_map(|cells| self.oversized_random_site_or_void_destination(cells))
                .collect()
        } else {
            self.random_site_or_void_locations()
        }
    }

    pub(super) fn oversized_random_site_or_void_destination(
        &self,
        cells: SquareArea,
    ) -> Option<(IdentityHash, RandomSiteOrVoidDestination)> {
        let all_void = cells.iter().all(|cell| {
            self.position.sites[cell.index()].is_none()
                && self.position.rubble[cell.index()].is_none()
        });
        let all_surface = cells.iter().all(|cell| {
            self.position.sites[cell.index()].is_some()
                && self.position.rubble[cell.index()].is_none()
        });
        if !all_void && !all_surface {
            return None;
        }
        let region = if all_void {
            Region::Void
        } else {
            Region::Surface
        };
        if !self.footprint_exists(cells, region) {
            return None;
        }
        let location = Location {
            cell: cells[0],
            region,
        };
        let instance_id = identity_hash(&json!({
            "cell": cells[0].to_string(),
            "cells": cells.iter().map(Cell::to_string).collect::<Vec<_>>(),
            "kind": "random-site-or-void-location",
            "region": match region {
                Region::Surface => "surface",
                Region::Underground => "underground",
                Region::Underwater => "underwater",
                Region::Void => "void",
            },
        }))
        .ok()?;
        Some((
            instance_id,
            RandomSiteOrVoidDestination {
                location,
                cells: Some(cells),
            },
        ))
    }

    pub(super) fn random_site_or_void_outcome_label(
        destination: RandomSiteOrVoidDestination,
    ) -> String {
        let region = match destination.location.region {
            Region::Surface => "surface",
            Region::Underground => "underground",
            Region::Underwater => "underwater",
            Region::Void => "void",
        };
        if let Some(cells) = destination.cells {
            return format!(
                "Lucky Charm chooses {} {} ({})",
                destination.location.cell,
                region,
                cells
                    .iter()
                    .map(Cell::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        format!(
            "Lucky Charm chooses {} {}",
            destination.location.cell, region
        )
    }

    pub(super) fn random_unit_candidates_at_location(
        &self,
        location: Location,
        exclude: Option<&IdentityHash>,
    ) -> Vec<(IdentityHash, UnitKind, Seat)> {
        self.units_at_location(location)
            .into_iter()
            .filter(|(instance_id, ..)| exclude != Some(instance_id))
            .collect()
    }

    pub(super) fn begin_random_choice(
        &mut self,
        action: &IssuedAction,
        request: &LuckyRandomRequest,
        random_draws: &mut Vec<EngineRandomDraw>,
    ) -> Result<(), GameError> {
        let outcome_instance_ids = self.draw_random_outcomes(
            action.seat,
            &request.candidate_instance_ids,
            &request.purpose,
            request.domain_kind,
            random_draws,
        )?;
        self.position.pending_random_outcome = Some(PendingRandomOutcome {
            action: action.descriptor.clone(),
            outcome_instance_ids,
            seat: action.seat,
        });
        self.position.phase = Phase::RandomChoice;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn append_random_choice_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_random_outcome else {
            return Err(GameError::IllegalAction);
        };
        if pending.seat != self.position.decision_seat || pending.outcome_instance_ids.is_empty() {
            return Err(GameError::IllegalAction);
        }
        for outcome_instance_id in &pending.outcome_instance_ids {
            let descriptor = ActionDescriptor::ResolveRandomOutcome {
                outcome_instance_id: outcome_instance_id.clone(),
            };
            let label = self.random_outcome_label(&descriptor);
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn random_outcome_label(&self, descriptor: &ActionDescriptor) -> String {
        let ActionDescriptor::ResolveRandomOutcome {
            outcome_instance_id,
        } = descriptor
        else {
            return "Lucky Charm chooses outcome".to_owned();
        };
        if let Some(pending) = &self.position.pending_random_outcome {
            if let ActionDescriptor::CastMagic {
                card_instance_id, ..
            } = &pending.action
                && let Some(card) = self.position.players[seat_index(pending.seat)]
                    .hand_spellbook
                    .iter()
                    .find(|card| card.instance_id == *card_instance_id)
                && matches!(
                    &self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Magic(facts)
                        if facts.effect == MagicEffect::SummonRandomMinionFromAnyCemetery
                )
                && let Some(dead) = self
                    .cemetery_minion_candidates()
                    .iter()
                    .find(|candidate| *candidate == outcome_instance_id)
            {
                let card_id = &self.rules.cards[usize::from(
                    [Seat::North, Seat::South]
                        .into_iter()
                        .find_map(|owner| {
                            self.position.players[seat_index(owner)]
                                .cemetery
                                .iter()
                                .find(|card| card.instance_id == *dead)
                        })
                        .expect("dead minion")
                        .card_id
                        .0,
                )]
                .id;
                return format!(
                    "Lucky Charm chooses {card_id} {}…",
                    &dead.as_str()[..15.min(dead.as_str().len())]
                );
            }
            if let ActionDescriptor::ResolveStartTurnTrigger {
                source_instance_id, ..
            } = &pending.action
            {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|candidate| candidate.card.instance_id == *source_instance_id);
                if let Some(unit) = unit {
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return "Lucky Charm chooses outcome".to_owned();
                    };
                    let candidates = self.random_site_or_void_locations_for_unit(unit, facts);
                    if let Some((_, destination)) = candidates
                        .into_iter()
                        .find(|(instance_id, _)| instance_id == outcome_instance_id)
                    {
                        return Self::random_site_or_void_outcome_label(destination);
                    }
                }
            }
        }
        format!(
            "Lucky Charm chooses {}…",
            &outcome_instance_id.as_str()[..15.min(outcome_instance_id.as_str().len())]
        )
    }
}
