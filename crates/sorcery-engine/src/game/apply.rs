//! Applies an issued action as one transaction.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Applies an engine-issued action without authoritative serialization or hashing.
    ///
    /// # Errors
    ///
    /// Returns [`GameError::IllegalAction`] when the action is stale, belongs to
    /// another decision, or is not valid for the current phase. Returns
    /// [`GameError::UnsupportedMechanic`] if resolution needs an unsupported rule choice.
    /// Every error leaves the position unchanged.
    pub fn apply_action(&mut self, action: &IssuedAction) -> Result<(), GameError> {
        let mut random_draws = Vec::new();
        self.apply_action_transaction(action, &mut OutcomeLog::Ignore, &mut random_draws)
    }

    /// Disposable rollouts transfer ownership instead of copying a rollback position.
    /// An error drops this game and its local logs; only successful state is returned.
    pub(crate) fn apply_action_owned(mut self, action: &IssuedAction) -> Result<Self, GameError> {
        let mut random_draws = Vec::new();
        self.apply_action_with_log(
            action,
            &mut OutcomeLog::Ignore,
            Some(&mut random_draws),
            None,
        )?;
        self.ensure_supported_decision()?;
        Ok(self)
    }

    #[expect(
        clippy::type_complexity,
        reason = "the internal transition returns its two existing receipt logs together"
    )]
    pub(crate) fn apply_action_recorded(
        &mut self,
        action: &IssuedAction,
    ) -> Result<(Vec<(String, Value)>, Vec<EngineRandomDraw>), GameError> {
        let mut outcomes = Vec::new();
        let mut random_draws = Vec::new();
        self.apply_action_transaction(
            action,
            &mut OutcomeLog::Record(&mut outcomes),
            &mut random_draws,
        )?;
        Ok((outcomes, random_draws))
    }

    /// Applies an action exactly as [`Self::apply_action_recorded`] does and explains each change.
    pub(crate) fn apply_action_traced(
        &mut self,
        action: &IssuedAction,
    ) -> Result<AppliedMove<MoveCauses>, GameError> {
        let mut trace = CauseTrace::new(self.authoritative_state_without_cards());
        let mut random_draws = Vec::new();
        self.apply_action_transaction(
            action,
            &mut OutcomeLog::Trace(&mut trace),
            &mut random_draws,
        )?;
        let (outcomes, causes) = trace.finish(self.authoritative_state_without_cards());
        Ok((outcomes, random_draws, causes))
    }

    /// Costs and intermediate effects may precede an unsupported interaction. Keep the whole
    /// public transition atomic, including pending decisions and the PRNG held by Position.
    pub(super) fn apply_action_transaction(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: &mut Vec<EngineRandomDraw>,
    ) -> Result<(), GameError> {
        // Borrowed callers retain a usable game on error. Owned rollouts and internal
        // continuations do not need this snapshot.
        let before = self.position.clone();
        let result = self
            .apply_action_with_log(action, outcomes, Some(random_draws), None)
            .and_then(|()| self.ensure_supported_decision());
        if result.is_err() {
            self.position = before;
            self.program_draws.clear();
        }
        // Both public callers keep their logs local and return none of them on failure.
        result
    }

    /// Do not commit a settled decision whose required strike cannot be enumerated.
    /// Check after settlement, inside borrowed rollback or before returning an owned game.
    pub(super) fn ensure_supported_decision(&self) -> Result<(), GameError> {
        if !self.position.damage_to_recover.is_empty() {
            return Err(GameError::UnsupportedMechanic(
                "a group of damage was never closed".to_owned(),
            ));
        }
        if self.position.phase == Phase::Allocate {
            let pending = self
                .position
                .pending_combat
                .as_ref()
                .ok_or(GameError::IllegalAction)?;
            self.combatant_strike_stats(
                pending.attacker_kind,
                pending.attacking_seat,
                &pending.attacker_instance_id,
            )?;
        }
        Ok(())
    }

    pub(super) fn apply_action_with_log(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        mut random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        if self.answer_collection_cast(action)? || self.answer_trap_reuse(action)? {
            return Ok(());
        }
        let taken = match self.take_cemetery_spell(action)? {
            None if !self.position.held_spells.is_empty() => self.take_held_spell(action)?,
            taken => taken,
        };
        self.end_rest_of_actor(&action.descriptor);
        self.note_magic_on_ally(action)?;
        self.dispatch_action(
            action,
            outcomes,
            random_draws.as_deref_mut(),
            forced_random_outcome,
        )?;
        // A cast that waits for another answer keeps its card in the hand meanwhile.
        if let Some(spell) = taken
            && self.position.players[seat_index(action.seat)]
                .hand_spellbook
                .iter()
                .any(|card| card.instance_id == spell)
        {
            return Err(GameError::UnsupportedMechanic(
                "a held spell whose cast waits for another answer is unresolved".to_owned(),
            ));
        }
        self.resume_after_genesis_answer(outcomes)?;
        if let Some(random_draws) = random_draws
            && !self.program_draws.is_empty()
        {
            random_draws.append(&mut self.program_draws);
            random_draws.sort_by_key(EngineRandomDraw::sequence);
        }
        self.release_moments(outcomes)?;
        self.bury_abandoned_spells(outcomes);
        self.settle_trap_reuse()?;
        self.settle_collection_cast()?;
        self.banish_spent_spells(outcomes);
        self.settle_provided_mana()?;
        self.settle_riders();
        self.rest_minions(outcomes)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "closed typed dispatch keeps authoritative action routing explicit"
    )]
    fn dispatch_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        if action.seat != self.acting_controller()
            || action.state_version != self.position.state_version
        {
            return Err(GameError::IllegalAction);
        }
        let rewritten_action;
        let action = if action.seat == self.position.decision_seat {
            action
        } else {
            rewritten_action = IssuedAction {
                seat: self.position.decision_seat,
                ..action.clone()
            };
            &rewritten_action
        };
        if let ActionDescriptor::ResolveRandomOutcome {
            outcome_instance_id,
        } = &action.descriptor
        {
            return self.apply_resolve_random_outcome_action(
                action,
                outcome_instance_id,
                outcomes,
                random_draws,
            );
        }
        if forced_random_outcome.is_none()
            && let Some(request) =
                self.lucky_random_outcome_request(action.seat, &action.descriptor)
            && !request.candidate_instance_ids.is_empty()
        {
            let Some(random_draws) = random_draws else {
                return Err(GameError::IllegalAction);
            };
            return self.begin_random_choice(action, &request, random_draws);
        }
        if let ActionDescriptor::MoveAndAttack {
            path,
            unit_instance_id,
            ..
        }
        | ActionDescriptor::Defend {
            path,
            unit_instance_id,
            ..
        } = &action.descriptor
            && !self.close_route(path, unit_instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        let magic_completion = match &action.descriptor {
            ActionDescriptor::CastMagic {
                card_instance_id, ..
            } => self.position.players[seat_index(action.seat)]
                .hand_spellbook
                .iter()
                .find(|card| card.instance_id == *card_instance_id)
                .map(|card| DeferredMagicResolved {
                    card_id: card.card_id,
                    instance_id: card.instance_id.clone(),
                    owner: card.owner,
                }),
            ActionDescriptor::ResolveChainMagic => self
                .position
                .pending_chain_magic
                .as_pending()
                .and_then(|pending| {
                    self.position.players[seat_index(action.seat)]
                        .hand_spellbook
                        .iter()
                        .find(|card| card.instance_id == pending.card_instance_id)
                })
                .map(|card| DeferredMagicResolved {
                    card_id: card.card_id,
                    instance_id: card.instance_id.clone(),
                    owner: card.owner,
                }),
            _ => None,
        };
        let post_ranged_step = match &action.descriptor {
            ActionDescriptor::ShootProjectile {
                hit: Some(_),
                shooter_instance_id,
                ..
            } if self.shooter_may_step_after_ranged_strike(shooter_instance_id) => {
                Some(shooter_instance_id)
            }
            _ => None,
        };
        let applied = match &action.descriptor {
            ActionDescriptor::ChooseDamageModifier { modifier_index } => {
                self.apply_damage_order_action(*modifier_index, outcomes)
            }
            ActionDescriptor::ActivateProgram {
                user_instance_id: Some(_),
                ..
            } => self.apply_lent_ability_action(action, outcomes),
            ActionDescriptor::ActivateProgram {
                source_instance_id, ..
            } if self
                .position
                .artifacts
                .iter()
                .any(|artifact| artifact.card.instance_id == *source_instance_id) =>
            {
                self.apply_artifact_collection_cast_action(action, outcomes)
            }
            ActionDescriptor::ActivateProgram {
                source_instance_id, ..
            } if self.in_hand(action.seat, source_instance_id) => {
                self.apply_hand_turn_action(action, outcomes)
            }
            ActionDescriptor::ActivateProgram { .. } => {
                self.apply_activated_program_action(action, outcomes)
            }
            ActionDescriptor::ActivateAreaDamage { .. } => {
                self.apply_area_damage_action(action, outcomes)
            }
            ActionDescriptor::ActivateArtifactDamage { .. } => {
                self.apply_artifact_damage_action(action, outcomes)
            }
            ActionDescriptor::ActivateArtifactDiscardAreaDamage { .. } => {
                self.apply_artifact_discard_area_damage_action(action, outcomes)
            }
            ActionDescriptor::ActivateArtifactRollDamage { .. } => {
                self.apply_artifact_roll_damage_action(action, outcomes)
            }
            ActionDescriptor::ActivateArtifactSacrificeControl { .. } => {
                self.apply_artifact_sacrifice_control_action(action, outcomes)
            }
            ActionDescriptor::ActivateDiscardToGainControl { .. } => {
                self.apply_discard_to_gain_control_action(action, outcomes)
            }
            ActionDescriptor::ActivateDiscardRandomDamage { .. } => self
                .apply_discard_random_damage_action(
                    action,
                    outcomes,
                    random_draws,
                    forced_random_outcome,
                ),
            ActionDescriptor::ActivateSparkmage { .. } => {
                self.apply_sparkmage_action(action, outcomes, random_draws, forced_random_outcome)
            }
            ActionDescriptor::AllocateStrike {
                amount,
                target_instance_id,
            } => self.apply_allocate_strike_action(
                action.seat,
                *amount,
                target_instance_id,
                outcomes,
            ),
            ActionDescriptor::ActivateMana {
                amount,
                unit_instance_id,
            } => self.apply_mana_activation(action.seat, *amount, unit_instance_id, outcomes),
            ActionDescriptor::CastArtifact { .. } => {
                self.apply_cast_artifact_action(action, outcomes)
            }
            ActionDescriptor::CastAura { .. } => self.apply_cast_aura_action(action, outcomes),
            ActionDescriptor::CastMagic { .. } => {
                self.apply_cast_magic_action(action, outcomes, random_draws, forced_random_outcome)
            }
            ActionDescriptor::DropArtifacts { .. } => {
                self.apply_drop_artifacts_action(action, outcomes)
            }
            ActionDescriptor::PickUpArtifacts { .. } => {
                self.apply_pick_up_artifacts_action(action, outcomes)
            }
            ActionDescriptor::BeginChainMagic { .. } => self.apply_begin_chain_magic(action),
            ActionDescriptor::CloseDefend {
                original_target_participates,
            } => {
                self.apply_close_defend_action(action.seat, *original_target_participates, outcomes)
            }
            ActionDescriptor::CloseIntercept {} => {
                self.apply_close_intercept_action(action.seat, outcomes)
            }
            ActionDescriptor::ContinueBasicMovement { unit_instance_id } => {
                self.apply_continue_basic_movement(action.seat, unit_instance_id, outcomes)
            }
            ActionDescriptor::PlanRoute {
                path,
                unit_instance_id,
            } => self.apply_plan_route(path, unit_instance_id),
            ActionDescriptor::DeclareAttack { target } => {
                self.apply_declare_attack_action(action.seat, target, outcomes)
            }
            ActionDescriptor::DeclineAttack => {
                self.apply_decline_attack_action(action.seat, outcomes)
            }
            ActionDescriptor::Defend {
                from,
                path,
                to,
                unit_instance_id,
            } => {
                self.apply_defend_action(action.seat, *from, path, *to, unit_instance_id, outcomes)
            }
            ActionDescriptor::DiscardCard { .. } => {
                self.apply_discard_card_action(action, outcomes)
            }
            ActionDescriptor::Draw { zone } => {
                self.apply_draw_action(action.seat, *zone, false, outcomes)
            }
            ActionDescriptor::Mulligan {
                atlas_order,
                spellbook_order,
            } => self.apply_mulligan_action(action.seat, atlas_order, spellbook_order, outcomes),
            ActionDescriptor::PlaySite { .. } => self.apply_play_site_action(action, outcomes),
            ActionDescriptor::ChooseArtifactEntry {
                artifact_instance_id,
                cell,
            } => self.apply_choose_artifact_entry_action(
                action.seat,
                artifact_instance_id,
                *cell,
                outcomes,
            ),
            ActionDescriptor::DeclineFilteredSitePlay => {
                self.apply_decline_filtered_site_play(action, outcomes)
            }
            ActionDescriptor::ReplaceRubbleWithTopAtlasSite {
                target_cell,
                target_rubble_instance_id,
            } => self.apply_replace_rubble_action(
                action.seat,
                *target_cell,
                target_rubble_instance_id,
                outcomes,
            ),
            ActionDescriptor::ActivateSiteDestruction {
                source_site_instance_id,
                target_cell,
                target_site_instance_id,
            } => self.apply_site_destruction_action(
                action.seat,
                source_site_instance_id,
                *target_cell,
                target_site_instance_id,
                outcomes,
            ),
            ActionDescriptor::FlySite {
                source_site_instance_id,
                target_cell,
            } => self.apply_site_flight_action(
                action.seat,
                source_site_instance_id,
                *target_cell,
                outcomes,
            ),
            ActionDescriptor::ResolveGenesisSpell { choice } => {
                self.apply_resolve_genesis_spell(action.seat, *choice, outcomes)
            }
            ActionDescriptor::ResolveGenesisSpellOrder { order } => {
                self.apply_resolve_genesis_spell_order(action.seat, order, outcomes)
            }
            ActionDescriptor::ResolveGenesisToken { choice } => {
                self.apply_resolve_genesis_token(action.seat, *choice, outcomes)
            }
            ActionDescriptor::ResolveRangedStep { .. } => {
                self.apply_resolve_ranged_step(action, outcomes)
            }
            ActionDescriptor::ShootProjectile { .. } => {
                self.apply_ranged_projectile_action(action, outcomes)
            }
            ActionDescriptor::ShootDamageProjectile { .. } => {
                self.apply_damage_projectile_action(action, outcomes)
            }
            ActionDescriptor::ShootDragProjectile { .. } => {
                self.apply_drag_projectile_action(action, outcomes)
            }
            ActionDescriptor::SummonMinion { .. } => self.apply_summon_minion_action(
                action,
                outcomes,
                random_draws,
                forced_random_outcome,
            ),
            ActionDescriptor::MoveAndAttack {
                from,
                path,
                to,
                unit_instance_id,
            } => self.apply_move_and_attack_action(
                action.seat,
                *from,
                path,
                *to,
                unit_instance_id,
                outcomes,
            ),
            ActionDescriptor::OrderTriggers {
                source_instance_id,
                trigger_instance_id,
            } => self.apply_trigger_order_action(
                action.seat,
                source_instance_id,
                trigger_instance_id.as_ref(),
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityLocation {
                source_instance_id,
                location,
            } => self.apply_ability_location_choice_action(
                action.seat,
                source_instance_id,
                *location,
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityCard {
                card_instance_id,
                source_instance_id,
            } => self.apply_ability_card_choice_action(
                action.seat,
                source_instance_id,
                card_instance_id.as_ref(),
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityDirection {
                origin,
                shot_direction,
                source_instance_id,
            } => self.apply_ability_direction_choice_action(
                action.seat,
                source_instance_id,
                (*origin, *shot_direction),
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityMay {
                accept,
                source_instance_id,
            } => self.apply_ability_may_choice_action(
                action.seat,
                source_instance_id,
                *accept,
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityDrawSplit {
                sites,
                source_instance_id,
                spells,
            } => self.apply_ability_draw_split_action(
                action.seat,
                source_instance_id,
                (*sites, *spells),
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbilityDraw {
                source_instance_id,
                zone,
            } => self.apply_ability_draw_choice_action(
                action.seat,
                source_instance_id,
                *zone,
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ChooseAbility {
                source_instance_id,
                target,
            } => self.apply_ability_choice_action(
                action.seat,
                source_instance_id,
                target.as_ref(),
                outcomes,
                random_draws,
            ),
            ActionDescriptor::ResolveEndTurnAuraRandom { .. } => {
                self.apply_resolve_end_turn_aura_random_action(action, outcomes, random_draws)
            }
            ActionDescriptor::ResolveEndTurnAuraMove { .. } => {
                self.apply_resolve_end_turn_aura_move_action(action, outcomes, random_draws)
            }
            ActionDescriptor::ResolveStartTurnTrigger { .. } => self
                .apply_resolve_start_turn_trigger_action(
                    action,
                    forced_random_outcome,
                    outcomes,
                    random_draws,
                ),
            ActionDescriptor::EndTurn => {
                self.apply_end_turn_action(action.seat, outcomes, random_draws)
            }
            ActionDescriptor::ExtendChainMagic { .. } => self.apply_extend_chain_magic(action),
            ActionDescriptor::Intercept { unit_instance_id } => {
                self.apply_intercept_action(action.seat, unit_instance_id, outcomes)
            }
            ActionDescriptor::DrawSite => {
                self.apply_draw_action(action.seat, DeckZone::Atlas, true, outcomes)
            }
            ActionDescriptor::DrawSpell => {
                self.apply_draw_action(action.seat, DeckZone::Spellbook, true, outcomes)
            }
            ActionDescriptor::ResolveChainMagic => self.apply_resolve_chain_magic(action, outcomes),
            ActionDescriptor::ResolveRandomOutcome { .. } => Err(GameError::IllegalAction),
        };
        applied?;
        // A finished game or a trigger that still waits must not hide one gained by this action.
        self.reject_late_turn_triggers()?;
        if self.position.terminal.is_some() {
            self.position.turn_programs = None;
            self.position.pending_end_turn_aura = None;
            self.position.unresolved_casters.clear();
        }
        if self.position.terminal.is_some() && self.position.pending_deathrites.is_some() {
            let continuing_cast = self.action_owes_ability_choice()
                || self.position.pending_trigger_order.is_some()
                || self.position.pending_cemetery_summon.is_some()
                || self.position.pending_discard_cards.is_some()
                || self.position.pending_filtered_site_play.is_some()
                || matches!(
                    action.descriptor,
                    ActionDescriptor::CastMagic {
                        ally_destination: Some(_),
                        ..
                    }
                );
            if let (Some(completion), Some(pending)) =
                (magic_completion, &mut self.position.pending_deathrites)
                && pending.deferred_magic_resolved.is_none()
                && !continuing_cast
                && !pending
                    .continuation
                    .as_ref()
                    .is_some_and(ResolutionContinuation::owns_magic_completion)
            {
                pending.deferred_magic_resolved = Some(completion);
                outcomes.remove_first("magic-resolved");
            }
            return Ok(());
        }
        if self.position.pending_damage_order.is_some() {
            return Ok(());
        }
        let settlement_start = outcomes.len();
        // Entry equipment is part of arriving, so nothing settles while its place is being chosen.
        // The state settles once the equipment is there, before any Genesis.
        let still_arriving = self
            .position
            .pending_ability_choice
            .as_ref()
            .is_some_and(|pending| pending.frame.entry == AbilityEntry::Entry);
        if !still_arriving {
            self.settle_continuous_control(outcomes)?;
            self.settle_region_occupancy(outcomes)?;
            self.settle_nearby_enemy_stealth(outcomes)?;
            self.settle_static_power_deaths(outcomes)?;
            if self.position.terminal.is_none() {
                self.release_fire_trails()?;
                self.begin_waiting_entries(outcomes)?;
            }
        }
        self.resume_empty_ability_choice(outcomes)?;
        self.reconcile_attack_window();
        if let Some(shooter_instance_id) = post_ranged_step {
            self.queue_ranged_step(action.seat, shooter_instance_id)?;
        }
        outcomes.move_tail_before_completion(settlement_start);
        if self.position.terminal.is_some() {
            self.position.turn_programs = None;
            self.position.pending_end_turn_aura = None;
        }
        if self.position.terminal.is_some()
            && self.position.pending_deathrites.is_none()
            && let Some(pending) = self.position.pending_trigger_order.take()
        {
            self.emit_interrupted_magic_resolved(pending.continuation.as_ref(), outcomes);
        }
        if self.position.terminal.is_some()
            && self.position.pending_deathrites.is_none()
            && let Some(pending) = self.position.pending_ability_choice.take()
        {
            self.finish_effect_frame(*pending.frame, outcomes);
            self.emit_interrupted_magic_resolved(pending.continuation.as_ref(), outcomes);
        }
        // Magic that owns its own resolution event resumes through its continuation instead.
        let continuing_cast = self.action_owes_ability_choice()
            || self.position.pending_trigger_order.is_some()
            || self.position.pending_cemetery_summon.is_some()
            || self.position.pending_discard_cards.is_some()
            || self.position.pending_filtered_site_play.is_some()
            || matches!(
                action.descriptor,
                ActionDescriptor::CastMagic {
                    ally_destination: Some(_),
                    ..
                }
            );
        if let (Some(completion), Some(pending)) =
            (magic_completion, &mut self.position.pending_deathrites)
            && pending.deferred_magic_resolved.is_none()
            && !continuing_cast
            && !pending
                .continuation
                .as_ref()
                .is_some_and(ResolutionContinuation::owns_magic_completion)
        {
            pending.deferred_magic_resolved = Some(completion);
            outcomes.remove_first("magic-resolved");
        }
        if self.position.pending_deathrites.is_none()
            && self.position.pending_trigger_order.is_none()
            && self.position.pending_ability_choice.is_none()
        {
            self.reconcile_projectile_continuations()?;
        }
        self.end_spellcast_stealth(outcomes)?;
        self.close_start_turn_window()
    }
}
