//! Ending a turn and starting the next one.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn apply_end_turn_action(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Main
            || seat != self.position.active_seat
            || !self.position.players[seat_index(seat)].domain_established
        {
            return Err(GameError::IllegalAction);
        }
        if self
            .rules
            .cards
            .iter()
            .any(|card| card.abilities.end_of_controller_turn.is_some())
        {
            let sources = self.end_turn_program_sources(seat);
            let batch = TriggerBatch::new(self.end_turn_program_triggers(seat, &sources)?, seat);
            self.position.end_turn_programs = Some(EndTurnPrograms {
                sources: sources
                    .into_iter()
                    .map(|(_, reference)| reference)
                    .collect(),
                batched: batch.is_some(),
            });
            if let Some(batch) = batch {
                self.begin_end_turn_programs(seat, batch, outcomes)?;
                self.position.state_version += 1;
                return Ok(());
            }
        }
        self.resolve_end_of_each_turn_site_controller_life_loss(seat, outcomes)?;
        self.resolve_end_of_controller_turn_controller_life(seat, outcomes)?;
        let pulses: Vec<_> = self
            .position
            .units
            .iter()
            .filter_map(|unit| {
                if unit.controller != seat || self.minion_is_disabled(unit) {
                    return None;
                }
                matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts)
                        if facts.at_end_of_controller_turn_damage_each_other_unit_here.is_some()
                )
                .then(|| unit.card.instance_id.clone())
            })
            .collect();
        let triggered: Vec<_> = self
            .position
            .units
            .iter()
            .filter_map(|unit| {
                if unit.controller != seat || self.minion_is_disabled(unit) {
                    return None;
                }
                matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.dies_at_end_of_controller_turn
                )
                .then(|| unit.card.instance_id.clone())
            })
            .collect();
        self.continue_end_turn_effects(seat, &pulses, &triggered, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Minions whose authored program triggers at the end of `seat`'s turn.
    fn end_turn_program_sources(&self, seat: Seat) -> Vec<(CardId, RealmReference)> {
        self.position
            .units
            .iter()
            .filter(|unit| {
                unit.controller == seat
                    && self
                        .compiled_ability(unit.card.card_id, AbilityEntry::EndOfControllerTurn)
                        .is_some()
                    && !self.minion_abilities_lost(unit)
            })
            .map(|unit| (unit.card.card_id, RealmReference::from_card(&unit.card)))
            .collect()
    }

    /// Reports an end-of-turn trigger that still resolves in a fixed slot instead of the
    /// ordered batch.
    fn has_uncompiled_end_turn_trigger(&self, seat: Seat) -> Result<bool, GameError> {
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
                            if facts.at_end_of_controller_turn_controller_gains_life.is_some()
                                || facts.at_end_of_controller_turn_controller_loses_life.is_some()
                                || facts
                                    .at_end_of_controller_turn_damage_each_other_unit_here
                                    .is_some()
                                || facts.dies_at_end_of_controller_turn
                                // Mirrors the fixed slots: cleanup skips these two for a
                                // silenced source, while the slots above still run.
                                || ((facts.end_turn_stealth.is_some()
                                    || facts.untaps_at_end_of_controller_turn)
                                    && !self.minion_abilities_lost(unit))
                    )
                    && !self.minion_is_disabled(unit)
            }))
    }

    /// Builds the triggers that can go on the batch.
    ///
    /// A program with a declared target and no legal candidate cannot be used, so it never
    /// joins and never competes with another trigger.
    fn end_turn_program_triggers(
        &self,
        seat: Seat,
        sources: &[(CardId, RealmReference)],
    ) -> Result<Vec<GenesisTrigger>, GameError> {
        let mut triggers = Vec::with_capacity(sources.len());
        for (card_id, reference) in sources {
            let source = self.unit_effect_source(&UnitTarget::Minion {
                seat,
                instance_id: reference.instance_id().clone(),
            })?;
            let selection = self
                .compiled_ability(*card_id, AbilityEntry::EndOfControllerTurn)
                .ok_or(GameError::IllegalAction)?
                .selection;
            if self
                .selection_choices(seat, source.region, &source.cells, selection)
                .is_empty()
            {
                continue;
            }
            triggers.push(GenesisTrigger::Compiled(self.effect_frame(
                *card_id,
                AbilityEntry::EndOfControllerTurn,
                source,
                None,
                None,
                None,
            )?));
        }
        Ok(triggers)
    }

    /// The controller orders the batch and declares its targets while ordering.
    fn begin_end_turn_programs(
        &mut self,
        seat: Seat,
        batch: TriggerBatch<GenesisTrigger>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.has_uncompiled_end_turn_trigger(seat)? {
            return Err(GameError::UnsupportedMechanic(
                "ordering an authored end-of-turn program with an uncompiled end-of-turn trigger"
                    .to_owned(),
            ));
        }
        self.continue_resolution(
            ResolutionContinuation::TriggerBatch(Box::new(PendingTriggerOrder {
                batch,
                continuation: Some(ResolutionContinuation::EndTurnProgramsComplete { seat }),
                return_phase: self.position.phase,
                return_decision_seat: self.position.decision_seat,
            })),
            outcomes,
        )
    }

    /// Closes the end-of-turn trigger window and moves on to end-phase cleanup.
    pub(super) fn finish_end_turn_programs(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.reject_late_end_turn_triggers()?;
        if self.settle_turn_trigger_consequences(outcomes)? {
            return self.continue_resolution(
                ResolutionContinuation::EndTurnProgramsComplete { seat },
                outcomes,
            );
        }
        self.reject_late_end_turn_triggers()?;
        self.position.end_turn_programs = None;
        self.finish_end_turn_cleanup(seat, outcomes)
    }

    /// Whether an authored end-of-turn batch is resolving.
    pub(super) fn turn_programs_resolving(&self) -> bool {
        self.position
            .end_turn_programs
            .as_ref()
            .is_some_and(|programs| programs.batched)
    }

    /// Settles between the steps of an authored end-of-turn batch, nested Genesis included.
    ///
    /// Outside such a batch, and inside a death chain that settles for itself, this does nothing.
    pub(super) fn settle_within_turn_programs(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        Ok(self.turn_programs_resolving()
            && self.position.pending_deathrites.is_none()
            && self.settle_turn_trigger_consequences(outcomes)?)
    }

    /// Settles what the last turn trigger changed before the turn moves past it.
    ///
    /// Cleanup removes damage, so a death that a trigger caused has to happen first. Returns
    /// whether that opened work the caller must wait behind.
    pub(super) fn settle_turn_trigger_consequences(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let marks = |game: &Self| {
            let units = game.position.units.iter();
            units
                .map(|unit| (unit.controller, unit.stealthed, unit.warded))
                .collect::<Vec<_>>()
        };
        loop {
            let before = marks(self);
            self.settle_region_occupancy(outcomes)?;
            self.settle_nearby_enemy_stealth(outcomes)?;
            self.settle_static_power_deaths(outcomes)?;
            if self.position.terminal.is_some() || self.position.pending_deathrites.is_some() {
                return Ok(true);
            }
            // A death can end control of a unit whose return changes something else.
            if marks(self) == before {
                return Ok(false);
            }
        }
    }

    /// The rules do not say whether a source that arrives or regains its ability during the end
    /// phase still triggers in it. One that has no legal target could not trigger either way.
    ///
    /// Runs wherever such a source can appear and before anything can remove or suppress it, so
    /// one that is gone again by the end of the phase is still reported.
    pub(super) fn reject_late_end_turn_triggers(&self) -> Result<(), GameError> {
        let Some(programs) = &self.position.end_turn_programs else {
            return Ok(());
        };
        let seat = self.position.active_seat;
        let mut late = self.end_turn_program_sources(seat);
        late.retain(|(_, reference)| !programs.sources.contains(reference));
        if !self.end_turn_program_triggers(seat, &late)?.is_empty()
            // An authored batch starts only when no uncompiled trigger is due.
            || (programs.batched && self.has_uncompiled_end_turn_trigger(seat)?)
        {
            return Err(GameError::UnsupportedMechanic(
                "end-of-turn trigger gained during the end phase is unresolved".to_owned(),
            ));
        }
        Ok(())
    }

    /// Whether a waiting turn trigger still resolves: a departed source leaves it ignored.
    ///
    /// The rules do not settle a source that stays but loses its ability or changes
    /// controller first.
    pub(super) fn waiting_turn_trigger_resolves(
        &self,
        source: &effect::EffectSource,
    ) -> Result<bool, GameError> {
        let Some(unit) = source.realm.as_ref().and_then(|reference| {
            self.position
                .units
                .iter()
                .find(|unit| reference.matches(&unit.card))
        }) else {
            return Ok(false);
        };
        if unit.controller != source.controller || self.minion_abilities_lost(unit) {
            return Err(GameError::UnsupportedMechanic(
                "turn trigger whose source lost its ability or changed controller is unresolved"
                    .to_owned(),
            ));
        }
        Ok(true)
    }

    pub(super) fn resolve_end_of_controller_turn_controller_life(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let sources: Vec<_> = self
            .position
            .units
            .iter()
            .filter_map(|unit| {
                if unit.controller != seat || self.minion_is_disabled(unit) {
                    return None;
                }
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return None;
                };
                Some((
                    unit.card.instance_id.clone(),
                    facts.at_end_of_controller_turn_controller_gains_life,
                    facts.at_end_of_controller_turn_controller_loses_life,
                ))
            })
            .collect();
        for (instance_id, gain, loss) in sources {
            if let Some(amount) = gain {
                self.heal_avatar(seat, u64::from(amount), &instance_id, outcomes)?;
            }
            if let Some(amount) = loss {
                self.apply_avatar_life_loss(seat, u16::from(amount), &instance_id, outcomes);
            }
        }
        Ok(())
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

    pub(super) fn continue_end_turn_effects(
        &mut self,
        seat: Seat,
        remaining_pulse_ids: &[IdentityHash],
        remaining_death_ids: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
        mut random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        for (index, instance_id) in remaining_pulse_ids.iter().enumerate() {
            let Some(amount) = self.end_turn_here_damage_amount(seat, instance_id) else {
                continue;
            };
            let began_deaths = self.apply_here_area_damage(
                instance_id,
                u16::from(amount),
                "end-turn-damage-allocated",
                Some(ResolutionContinuation::EndTurn(EndTurnContinuation {
                    remaining_here_damage_ids: remaining_pulse_ids[index + 1..].to_vec(),
                    remaining_instance_ids: remaining_death_ids.to_vec(),
                    seat,
                })),
                outcomes,
                false,
                random_draws.as_deref_mut(),
            )?;
            if began_deaths || self.position.terminal.is_some() {
                return Ok(());
            }
        }
        self.continue_end_turn_deaths(seat, remaining_death_ids, outcomes, random_draws)
    }

    pub(super) fn end_turn_here_damage_amount(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Option<u8> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)?;
        if unit.controller != seat || self.minion_is_disabled(unit) {
            return None;
        }
        match &self.rules.cards[usize::from(unit.card.card_id.0)].facts {
            CardFacts::Minion(facts) => facts.at_end_of_controller_turn_damage_each_other_unit_here,
            _ => None,
        }
    }

    pub(super) fn continue_end_turn_deaths(
        &mut self,
        seat: Seat,
        remaining_instance_ids: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        for (index, instance_id) in remaining_instance_ids.iter().enumerate() {
            if !self
                .position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *instance_id)
            {
                continue;
            }
            return self.begin_minion_deaths_with_continuation(
                std::slice::from_ref(instance_id),
                &[],
                Phase::Main,
                seat,
                Some(ResolutionContinuation::EndTurn(EndTurnContinuation {
                    remaining_here_damage_ids: Vec::new(),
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
        let next_seat = other_seat(seat);
        for player in &mut self.position.players {
            if player.air_thresholds_cast_this_turn.is_some() {
                player.air_thresholds_cast_this_turn = Some(0);
            }
        }
        self.position.players[seat_index(seat)].mana = 0;
        self.position.players[seat_index(seat)].mana_deficit = 0;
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
                unit.disable_effects
                    .iter()
                    .filter(|effect| effect.expires_at_seat == next_seat)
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
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            unit.tapped = false;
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
                unit.summoning_sickness = false;
            }
        }
        let expired_modifiers = self.take_expired_modifiers(None);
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
        // After-turn Storyline choices still belong to the ending turn's players.
        // Activate the incoming turn and its player control only once those events finish.
        self.position.turn_number += 1;
        let turn_number = self.position.turn_number;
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
        for unit in &mut self.position.units {
            unit.disable_effects
                .retain(|effect| effect.expires_at_seat != next_seat);
        }
        self.position
            .immobile_areas
            .retain(|area| area.expires_at_seat != Some(next_seat));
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
        let stay_tapped: BTreeSet<_> = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.controller == next_seat && unit.tapped && !self.minion_abilities_lost(unit)
            })
            .filter(|unit| {
                matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.does_not_untap_during_controllers_start_phase
                )
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        for unit in &mut self.position.units {
            if unit.controller == next_seat && !stay_tapped.contains(&unit.card.instance_id) {
                unit.tapped = false;
            }
        }
        let next_mana = self
            .position
            .sites
            .iter()
            .flatten()
            .filter(|site| site.controller == next_seat)
            .count();
        let next_mana = u16::try_from(next_mana).map_err(|_| GameError::IllegalAction)?;
        let next_player = &mut self.position.players[seat_index(next_seat)];
        next_player.avatar.tapped = false;
        next_player.mana = next_mana;
        next_player.mana_deficit = 0;
        self.settle_nearby_enemy_stealth(outcomes)?;
        let turn_number = self.position.turn_number;
        outcomes.push("turn-started", || {
            json!({
                "drawSkipped": false,
                "seat": next_seat,
                "turnNumber": turn_number,
            })
        });
        let start_turn_trigger_ids = self.start_turn_trigger_instance_ids(next_seat);
        if start_turn_trigger_ids.is_empty() {
            self.position.phase = Phase::Draw;
        } else {
            self.position.pending_start_turn = Some(PendingStartTurn {
                remaining_trigger_instance_ids: start_turn_trigger_ids,
                seat: next_seat,
            });
            self.position.phase = Phase::StartTurn;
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
                    origin: DamageOrigin::Other,
                    current_power: 0,
                    lethal: false,
                },
            },
        })
    }
}
