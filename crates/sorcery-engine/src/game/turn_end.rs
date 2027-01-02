//! Ending a turn and starting the next one.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn apply_end_turn_action(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
        mut random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Main
            || seat != self.position.active_seat
            || !self.position.players[seat_index(seat)].domain_established
        {
            return Err(GameError::IllegalAction);
        }
        if self.open_turn_programs(
            TurnBoundary::End,
            seat,
            outcomes,
            random_draws.as_deref_mut(),
        )? {
            self.position.state_version += 1;
            return Ok(());
        }
        self.resolve_end_of_each_turn_site_controller_life_loss(seat, outcomes)?;
        self.charge_for_evil(seat, outcomes);
        let dying = self.end_turn_death_ids(seat);
        self.continue_end_turn_deaths(seat, &dying, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Minions that die as `seat`'s turn ends.
    pub(super) fn end_turn_death_ids(&self, seat: Seat) -> Vec<IdentityHash> {
        self.position
            .units
            .iter()
            .filter(|unit| {
                unit.controller == seat
                    && !self.minion_abilities_lost(unit)
                    && matches!(
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                        CardFacts::Minion(facts) if facts.dies_at_end_of_controller_turn
                    )
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect()
    }

    /// Reports an end-of-turn trigger that still resolves in a fixed slot instead of the
    /// ordered batch.
    pub(super) fn has_uncompiled_end_turn_trigger(&self, seat: Seat) -> Result<bool, GameError> {
        for artifact in &self.position.artifacts {
            match self.artifact_facts(artifact)?.effect {
                ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(_)
                    if self.position.sites[self.artifact_location(artifact)?.cell.index()]
                        .is_some() =>
                {
                    return Ok(true);
                }
                ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
                    if artifact.card.owner == seat =>
                {
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(self
            .position
            .auras
            .iter()
            .any(|aura| self.end_turn_aura_triggers(aura, seat))
            || self.position.units.iter().any(|unit| {
                unit.controller == seat
                    && matches!(
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                        CardFacts::Minion(facts)
                            if facts.dies_at_end_of_controller_turn
                                || facts.end_turn_stealth.is_some()
                                || facts.untaps_at_end_of_controller_turn
                    )
                    && !self.minion_abilities_lost(unit)
            }))
    }

    /// Closes the end-of-turn trigger window and moves on to end-phase cleanup.
    pub(super) fn finish_end_turn_programs(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.reject_late_turn_triggers()?;
        if self.settle_consequences(outcomes)? {
            return self.continue_resolution(
                ResolutionContinuation::EndTurnProgramsComplete { seat },
                outcomes,
            );
        }
        self.reject_late_turn_triggers()?;
        self.position.turn_programs = None;
        self.finish_end_turn_cleanup(seat, outcomes)
    }

    /// Charges each Artifact's current site controller the life the Artifact's card names, in the
    /// order the ending turn gives the two seats.
    ///
    /// The Artifact is the source, so a carried Artifact charges the site its bearer stands on and
    /// keeps charging while that bearer is Disabled. An Artifact standing over no site — lying on
    /// Rubble, or beside the realm in the Void — finds no controller to charge. The charge is a
    /// life loss rather than damage, so an Avatar already on Death's Door only records the trigger.
    pub(super) fn resolve_end_of_each_turn_site_controller_life_loss(
        &mut self,
        active_seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let non_active_seat = other_seat(active_seat);
        let mut triggered = Vec::new();
        for artifact in &self.position.artifacts {
            let ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(amount) =
                self.artifact_facts(artifact)?.effect
            else {
                continue;
            };
            let ordering_seat = artifact
                .bearer()
                .map_or(artifact.card.owner, UnitTarget::seat);
            triggered.push((
                ordering_seat != non_active_seat,
                artifact.card.instance_id.clone(),
                u16::from(amount),
            ));
        }
        triggered.sort_unstable();
        for (_, instance_id, amount) in triggered {
            let Some(artifact) = self
                .position
                .artifacts
                .iter()
                .find(|candidate| candidate.card.instance_id == instance_id)
            else {
                continue;
            };
            let cell = self.artifact_location(artifact)?.cell;
            let Some(site) = self.position.sites[cell.index()].as_ref() else {
                continue;
            };
            let seat = site.controller;
            let site_instance_id = site.card.instance_id.clone();
            if amount > 0 && self.position.players[seat_index(seat)].avatar.life > 0 {
                self.note_life_lost(seat);
            }
            let avatar = &mut self.position.players[seat_index(seat)].avatar;
            let old_life = avatar.life;
            avatar.life = old_life.saturating_sub(amount);
            let lost = old_life - avatar.life;
            let reached_deaths_door = old_life > 0 && avatar.life == 0;
            if reached_deaths_door {
                avatar.death_door_turn = Some(self.position.turn_number);
            }
            let life = avatar.life;
            outcomes.push("end-turn-site-life-loss-triggered", || {
                json!({
                    "amount": amount,
                    "seat": seat,
                    "siteInstanceId": site_instance_id,
                    "sourceInstanceId": instance_id,
                })
            });
            if lost > 0 {
                outcomes.push("avatar-life-lost", || {
                    json!({
                        "amount": lost,
                        "life": life,
                        "seat": seat,
                        "sourceInstanceId": instance_id,
                    })
                });
            }
            if reached_deaths_door {
                let turn_number = self.position.turn_number;
                outcomes.push("avatar-reached-deaths-door", || {
                    json!({
                        "seat": seat,
                        "sourceInstanceId": instance_id,
                        "turnNumber": turn_number,
                    })
                });
            }
        }
        Ok(())
    }

    pub(super) fn continue_end_turn_deaths(
        &mut self,
        seat: Seat,
        remaining_instance_ids: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        // The batch before this may have left a death or a returning minion behind.
        if self.settle_within_turn_programs(outcomes)? {
            return self.continue_resolution_with_draws(
                ResolutionContinuation::EndTurn(EndTurnContinuation {
                    remaining_instance_ids: remaining_instance_ids.to_vec(),
                    seat,
                }),
                outcomes,
                random_draws,
            );
        }
        self.finish_older_turn_programs()?;
        for (index, instance_id) in remaining_instance_ids.iter().enumerate() {
            let ignores_changed = self.ignores_changed_turn_triggers(TurnBoundary::End);
            if !self.position.units.iter().any(|unit| {
                unit.card.instance_id == *instance_id
                    && !(ignores_changed
                        && (unit.controller != seat || self.minion_abilities_lost(unit)))
            }) {
                continue;
            }
            return self.begin_minion_deaths_with_continuation(
                std::slice::from_ref(instance_id),
                &[],
                Phase::Main,
                seat,
                Some(ResolutionContinuation::EndTurn(EndTurnContinuation {
                    remaining_instance_ids: remaining_instance_ids[index + 1..].to_vec(),
                    seat,
                })),
                outcomes,
                random_draws,
            );
        }
        self.begin_end_turn_aura_sequence(seat, outcomes, random_draws)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one cleanup transaction preserves exact end-phase state and event ordering"
    )]
    pub(super) fn finish_end_turn_cleanup(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        outcomes.enter_rule(|| self.authoritative_state_without_cards(), "turn-end");
        let next_seat = other_seat(seat);
        for player in &mut self.position.players {
            if player.air_thresholds_cast_this_turn.is_some() {
                player.air_thresholds_cast_this_turn = Some(0);
            }
        }
        self.position.players[seat_index(seat)].mana = 0;
        self.position.players[seat_index(seat)].mana_deficit = 0;
        self.position.players[seat_index(seat)].provided_mana = 0;
        let lost_abilities: Vec<_> = self
            .position
            .units
            .iter()
            .map(|unit| self.minion_abilities_lost(unit))
            .collect();
        let end_turn_stealth_gained: Vec<_> = self
            .position
            .units
            .iter()
            .zip(&lost_abilities)
            .map(|(unit, abilities_lost)| {
                if unit.controller != seat || *abilities_lost || unit.stealthed {
                    return false;
                }
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return false;
                };
                match facts.end_turn_stealth {
                    Some(EndTurnStealth::Always) => true,
                    Some(EndTurnStealth::IfNoEnemiesNearby) => !self.has_nearby_enemy(unit),
                    None => false,
                }
            })
            .collect();
        let end_phase_untapped: Vec<_> = self
            .position
            .units
            .iter()
            .zip(&lost_abilities)
            .filter_map(|(unit, abilities_lost)| {
                if unit.controller != seat || !unit.tapped || *abilities_lost {
                    return None;
                }
                matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.untaps_at_end_of_controller_turn
                )
                .then(|| (unit.card.instance_id.clone(), unit.controller))
            })
            .collect();
        let expired_disable_effects: Vec<_> = self
            .position
            .units
            .iter()
            .flat_map(|unit| {
                let kept = self.disable_keeper(unit).is_some();
                unit.disable_effects
                    .iter()
                    .filter(move |effect| {
                        !kept && (effect.overstayed || effect.expires_at_seat == next_seat)
                    })
                    .map(|effect| {
                        (
                            unit.card.instance_id.clone(),
                            unit.controller,
                            effect.source_instance_id.clone(),
                        )
                    })
            })
            .collect();
        for (instance_id, controller) in &end_phase_untapped {
            if self.untap_forbidden(instance_id) {
                continue;
            }
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            if !unit.untap() {
                continue;
            }
            outcomes.push("minion-untapped", || {
                json!({
                    "instanceId": instance_id,
                    "seat": controller,
                    "sourceInstanceId": instance_id,
                })
            });
        }
        self.resolve_end_of_controller_turn_untap_nearby_allies(seat, outcomes)?;
        // Damage leaves before this-turn effects end, so a lapsing bonus cannot kill a
        // wounded minion and open its Deathrite inside this transaction.
        for unit in &mut self.position.units {
            unit.damage = 0;
        }
        self.revert_temporary_controls(outcomes)?;
        for (unit, gains_stealth) in self.position.units.iter_mut().zip(end_turn_stealth_gained) {
            if unit.controller == seat {
                if gains_stealth {
                    unit.stealthed = true;
                    let instance_id = unit.card.instance_id.clone();
                    outcomes.push(
                        "stealth-gained",
                        || json!({ "instanceId": instance_id, "seat": seat }),
                    );
                }
            }
            // Sickness is about having entered this turn, whoever controls the minion now.
            unit.summoning_sickness = false;
        }
        self.position.fire_trails.clear();
        self.position.new_form_sites.clear();
        let expired_modifiers = self.take_expired_modifiers(None);
        let floods_ended = self.end_this_turn_floods(outcomes);
        self.settle_nearby_enemy_stealth(outcomes)?;
        let counted_auras = self.count_controller_turn_on_auras(seat);
        let expired_aura_ids: BTreeSet<_> = counted_auras
            .iter()
            .filter(|(_, _, _, count)| *count >= AURA_CONTROLLER_TURNS)
            .map(|(instance_id, ..)| instance_id.clone())
            .collect();
        for aura in std::mem::take(&mut self.position.auras) {
            if expired_aura_ids.contains(&aura.card.instance_id) {
                self.position.players[seat_index(aura.card.owner)]
                    .cemetery
                    .push(aura.card);
            } else {
                self.position.auras.push(aura);
            }
        }
        self.position
            .immobile_areas
            .retain(|area| !expired_aura_ids.contains(&area.source_instance_id));
        let ended_turn = self.position.turn_number;
        Self::emit_expired_modifiers(expired_modifiers, outcomes);
        for (instance_id, controller, _, count) in &counted_auras {
            outcomes.push("aura-turn-counted", || {
                json!({
                    "count": count,
                    "instanceId": instance_id,
                    "seat": controller,
                    "sourceInstanceId": instance_id,
                })
            });
        }
        for (instance_id, controller, owner, count) in &counted_auras {
            if *count < AURA_CONTROLLER_TURNS {
                continue;
            }
            outcomes.push("aura-dispelled", || {
                json!({
                    "instanceId": instance_id,
                    "owner": owner,
                    "seat": controller,
                    "sourceInstanceId": instance_id,
                })
            });
        }
        outcomes.push(
            "turn-ended",
            || json!({ "seat": seat, "turnNumber": ended_turn }),
        );
        if floods_ended {
            self.settle_consequences(outcomes)?;
        }
        self.position.turn_controller = None;
        self.return_artifacts_after_turn(
            seat,
            EndTurnStartContinuation {
                expired_disable_effects,
                seat: next_seat,
            },
            outcomes,
        )
    }

    pub(super) fn finish_end_turn_start(
        &mut self,
        continuation: EndTurnStartContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let EndTurnStartContinuation {
            expired_disable_effects,
            seat: next_seat,
        } = continuation;
        outcomes.enter_rule(|| self.authoritative_state_without_cards(), "turn-start");
        // After-turn Storyline choices still belong to the ending turn's players.
        // Activate the incoming turn and its player control only once those events finish.
        self.position.turn_number += 1;
        self.position.site_activations.clear();
        self.position.damage_raises.clear();
        self.position.site_links.clear();
        self.position.affinity_grants.clear();
        let turn_number = self.position.turn_number;
        self.position
            .dearer_turns
            .retain(|dearer| dearer.turn >= turn_number);
        for player in &mut self.position.players {
            if player
                .cast_minions_up_to_power_two_to_any_site_turn
                .is_some_and(|granted_turn| granted_turn != turn_number)
            {
                player.cast_minions_up_to_power_two_to_any_site_turn = None;
            }
        }
        self.position.active_seat = next_seat;
        self.position.decision_seat = next_seat;
        self.activate_pending_player_control(next_seat, outcomes);
        // Next-turn effects end before untapping or discovering Start Phase triggers.
        for index in 0..self.position.units.len() {
            let kept = self.disable_keeper(&self.position.units[index]).is_some();
            let effects = &mut self.position.units[index].disable_effects;
            if kept {
                for effect in effects {
                    effect.overstayed |= effect.expires_at_seat == next_seat;
                }
            } else {
                effects.retain(|effect| !effect.overstayed && effect.expires_at_seat != next_seat);
            }
        }
        self.position
            .immobile_areas
            .retain(|area| area.expires_at_seat != Some(next_seat));
        self.end_suppression(next_seat, outcomes);
        let expired_next_turn = self.take_expired_modifiers(Some(next_seat));
        Self::emit_expired_modifiers(expired_next_turn, outcomes);
        for (instance_id, controller, source_instance_id) in expired_disable_effects {
            outcomes.push("minion-disable-expired", || {
                json!({
                    "instanceId": instance_id,
                    "seat": controller,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        // A disable that ended with the last turn can give a source its control back.
        self.settle_continuous_control(outcomes)?;
        let stay_tapped: BTreeSet<_> = self
            .position
            .units
            .iter()
            .filter(|unit| unit.controller == next_seat && unit.tapped)
            .filter(|unit| {
                matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.does_not_untap_during_controllers_start_phase
                ) && !self.minion_abilities_lost(unit)
                    || self.untap_forbidden(&unit.card.instance_id)
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        for unit in &mut self.position.units {
            if unit.controller == next_seat && !stay_tapped.contains(&unit.card.instance_id) {
                unit.untap();
            }
        }
        let next_mana = self
            .position
            .sites
            .iter()
            .enumerate()
            .filter(|(index, site)| {
                site.as_ref()
                    .is_some_and(|site| site.controller == next_seat)
                    && !self.site_is_disabled(Cell::ALL[*index])
            })
            .count();
        let next_mana = u16::try_from(next_mana).map_err(|_| GameError::IllegalAction)?;
        let next_player = &mut self.position.players[seat_index(next_seat)];
        next_player.avatar.tapped = false;
        next_player.mana = next_mana;
        next_player.mana_deficit = 0;
        next_player.provided_mana = 0;
        // What an answer at the end of the turn let back in.
        let last_player = &mut self.position.players[seat_index(super::other_seat(next_seat))];
        last_player.mana = 0;
        last_player.mana_deficit = 0;
        last_player.provided_mana = 0;
        self.settle_provided_mana()?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        let turn_number = self.position.turn_number;
        outcomes.push("turn-started", || {
            json!({
                "drawSkipped": false,
                "seat": next_seat,
                "turnNumber": turn_number,
            })
        });
        self.position.phase = Phase::StartTurn;
        if self.open_turn_programs(TurnBoundary::Start, next_seat, outcomes, None)? {
            return Ok(());
        }
        let start_turn_trigger_ids = self.start_turn_trigger_instance_ids(next_seat);
        if start_turn_trigger_ids.is_empty() {
            self.position.phase = Phase::Draw;
        } else {
            self.position.pending_start_turn = Some(PendingStartTurn {
                remaining_trigger_instance_ids: start_turn_trigger_ids,
                seat: next_seat,
            });
        }
        Ok(())
    }

    /// Queues each in-play Artifact's deferred end-of-turn transition to its owner.
    ///
    /// The transition removes the whole realm placement (including a carried placement) before
    /// moving the physical card to the owner's Spellbook hand. The existing return helper also
    /// handles generated token Artifacts, which are banished instead of entering a hand.
    pub(super) fn return_artifacts_after_turn(
        &mut self,
        active_seat: Seat,
        continuation: EndTurnStartContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let triggers = self
            .position
            .artifacts
            .iter()
            .filter_map(|artifact| match self.artifact_facts(artifact) {
                Ok(facts)
                    if self.artifact_source_active(artifact)
                        && facts.effect == ArtifactEffect::ReturnToOwnerHandAfterEachTurn =>
                {
                    Some(self.artifact_return_trigger(artifact))
                }
                Ok(_) => None,
                Err(error) => Some(Err(error)),
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        let Some(batch) = TriggerBatch::new(triggers, active_seat) else {
            // The end of a flood can leave Deathrites to resolve before the next turn starts.
            if self.position.pending_deathrites.is_some() {
                return self.continue_resolution(
                    ResolutionContinuation::EndTurnStart(continuation),
                    outcomes,
                );
            }
            return self.finish_end_turn_start(continuation, outcomes);
        };
        self.continue_resolution(
            ResolutionContinuation::TriggerBatch(Box::new(PendingTriggerOrder {
                batch,
                continuation: Some(ResolutionContinuation::EndTurnStart(continuation)),
                return_phase: self.position.phase,
                return_decision_seat: self.position.decision_seat,
            })),
            outcomes,
        )
    }

    pub(super) fn artifact_return_trigger(
        &self,
        artifact: &ArtifactPosition,
    ) -> Result<GenesisTrigger, GameError> {
        let location = self.artifact_location(artifact)?;
        let reference = RealmReference::from_card(&artifact.card);
        let controller = artifact
            .bearer()
            .map_or(artifact.card.owner, UnitTarget::seat);
        Ok(GenesisTrigger::ReturnArtifact {
            card_id: artifact.card.card_id,
            source: effect::EffectSource {
                instance_id: artifact.card.instance_id.clone(),
                owner: artifact.card.owner,
                controller,
                realm: Some(reference),
                actor: None,
                region: location.region,
                cells: vec![location.cell],
                damage: UnitDamageSource {
                    card: artifact.card.card_id,
                    origin: DamageOrigin::Other,
                    current_power: 0,
                    lethal: false,
                },
            },
        })
    }
}
