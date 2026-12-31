//! Minion deaths, Deathrite order and what resumes after them.

use super::ability::Effect;
#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn begin_minion_deaths(
        &mut self,
        instance_ids: &[IdentityHash],
        defeated_avatars: &[Seat],
        return_phase: Phase,
        return_decision_seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.begin_minion_deaths_with_continuation(
            instance_ids,
            defeated_avatars,
            return_phase,
            return_decision_seat,
            None,
            outcomes,
            None,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one death wave carries its return point, later work and both receipts"
    )]
    pub(super) fn begin_minion_deaths_with_continuation(
        &mut self,
        instance_ids: &[IdentityHash],
        defeated_avatars: &[Seat],
        return_phase: Phase,
        return_decision_seat: Seat,
        continuation: Option<ResolutionContinuation>,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.pending_deathrites.is_some()
            || self.position.units.iter().any(|unit| unit.death_marked)
        {
            return Err(GameError::UnsupportedMechanic(
                "unowned reentrant minion death work".to_owned(),
            ));
        }
        let (sources, marked) = self.collect_minion_deaths(instance_ids)?;
        let batch = self.make_deathrite_batch(sources);
        let mut unique_defeated = Vec::new();
        for seat in defeated_avatars {
            if !unique_defeated.contains(seat) {
                unique_defeated.push(*seat);
            }
        }
        let pending = PendingDeathrites {
            resolving: None,
            batches: batch.into_iter().collect(),
            continuation,
            marked,
            deck_losers: Vec::new(),
            deferred_magic_resolved: None,
            defeated_avatars: unique_defeated,
            return_decision_seat,
            return_phase,
        };
        if !pending.marked.is_empty() && !pending.defeated_avatars.is_empty() {
            self.finish_current_event_avatar_defeats(&pending.defeated_avatars, outcomes);
            self.position.pending_deathrites = Some(pending);
            return Ok(());
        }
        self.drive_deathrites(pending, outcomes, random_draws)
    }

    pub(super) fn apply_deathrite_order_action(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        trigger_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::TriggerOrder
            || seat != self.position.decision_seat
            || source_instance_id != trigger_instance_id
            || !self
                .pending_deathrite_order()?
                .iter()
                .any(|source| source.instance_id == *source_instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_deathrites
            .take()
            .ok_or(GameError::IllegalAction)?;
        pending
            .batches
            .first_mut()
            .ok_or(GameError::IllegalAction)?
            .commit(source_instance_id)?;
        outcomes.push(
            "trigger-order-committed",
            || json!({ "seat": seat, "sourceInstanceId": source_instance_id }),
        );
        self.drive_deathrites(pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn drive_deathrites(
        &mut self,
        mut pending: PendingDeathrites,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        loop {
            let Some(batch) = pending.batches.first_mut() else {
                return self.finish_deathrites(pending, outcomes, random_draws);
            };
            if batch.stage != TriggerOrderStage::Resolve {
                let sources = match batch.stage {
                    TriggerOrderStage::ActiveOrder => &batch.active_remaining,
                    TriggerOrderStage::NonActiveOrder => &batch.non_active_remaining,
                    TriggerOrderStage::Resolve => unreachable!(),
                };
                let seat = sources
                    .first()
                    .map(|source| source.controller)
                    .ok_or(GameError::IllegalAction)?;
                self.position.pending_deathrites = Some(pending);
                self.position.phase = Phase::TriggerOrder;
                self.position.decision_seat = seat;
                return Ok(());
            }
            if batch.resolving.is_empty() {
                pending.batches.remove(0);
                continue;
            }
            let source = batch.resolving.remove(0);
            if self
                .compiled_ability(source.unit.card.card_id, AbilityEntry::Deathrite)
                .is_some()
            {
                let frame = self.deathrite_frame(&source)?;
                pending.resolving = Some(RealmReference::from_card(&source.unit.card));
                // The chain stays in the position while its program runs, so work that the
                // deaths interrupted keeps waiting even when the program pauses on a choice.
                self.position.pending_deathrites = Some(pending);
                self.run_effect_frame(frame, outcomes)?;
                let Some(resolved) = self.take_resolved_deathrite()? else {
                    return Ok(());
                };
                pending = resolved;
                continue;
            }
            self.apply_deathrite_source(&source, &mut pending, outcomes)?;
            if self.position.terminal.is_some() {
                self.position.pending_deathrites = Some(pending);
                return Ok(());
            }
        }
    }

    /// Lowers Deathrites again after a unit test edits printed facts in place.
    #[cfg(test)]
    pub(super) fn recompile_deathrites(&mut self) {
        let rules = std::sync::Arc::get_mut(&mut self.rules).expect("unshared fixture rules");
        for card in &mut rules.cards {
            card.abilities.deathrite = CompiledAbilities::from_facts(&card.facts).deathrite;
        }
    }

    /// Whether `frame` is the Deathrite program that the pending death chain is resolving.
    pub(super) fn owns_resolving_deathrite(&self, frame: &EffectFrame) -> bool {
        frame.entry == AbilityEntry::Deathrite
            && self
                .position
                .pending_deathrites
                .as_ref()
                .and_then(|pending| pending.resolving.as_ref())
                .is_some_and(|resolving| frame.source.realm.as_ref() == Some(resolving))
    }

    /// Starts a triggered program from its live, still-marked source.
    fn deathrite_frame(&self, source: &PendingDeathriteSource) -> Result<EffectFrame, GameError> {
        let card_id = source.unit.card.card_id;
        let program = self
            .compiled_ability(card_id, AbilityEntry::Deathrite)
            .ok_or(GameError::IllegalAction)?;
        let damages = program
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Damage { .. }));
        self.check_deathrite_source(source, program.uses_source_geometry(), damages)?;
        let effect_source = self.unit_effect_source(&UnitTarget::Minion {
            instance_id: source.instance_id.clone(),
            seat: source.controller,
        })?;
        self.effect_frame(
            card_id,
            AbilityEntry::Deathrite,
            effect_source,
            None,
            None,
            None,
        )
    }

    /// A trigger whose captured source changed before it resolved has no settled answer.
    fn check_deathrite_source(
        &self,
        source: &PendingDeathriteSource,
        uses_geometry: bool,
        damages: bool,
    ) -> Result<(), GameError> {
        let reference = RealmReference::from_card(&source.unit.card);
        let live = self
            .position
            .units
            .iter()
            .find(|unit| reference.matches(&unit.card))
            .ok_or_else(|| {
                GameError::UnsupportedMechanic(
                    "Deathrite source left the realm before its event started".to_owned(),
                )
            })?;
        if live.controller != source.controller || self.minion_abilities_lost(live) {
            return Err(GameError::UnsupportedMechanic(
                "Deathrite source controller or ability status changed before resolution"
                    .to_owned(),
            ));
        }
        if uses_geometry
            && (live.location != source.unit.location
                || live.region != source.unit.region
                || live.occupied_cells != source.unit.occupied_cells)
        {
            return Err(GameError::UnsupportedMechanic(
                "Deathrite source footprint changed before resolution".to_owned(),
            ));
        }
        if damages {
            let (_, damage) = self.minion_damage_stats(live)?;
            if damage.current_power != source.current_power || damage.lethal != source.lethal {
                return Err(GameError::UnsupportedMechanic(
                    "Deathrite damage operands changed before resolution".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Reclaims the chain after its program ran, unless a choice or the end of the game holds it.
    fn take_resolved_deathrite(&mut self) -> Result<Option<PendingDeathrites>, GameError> {
        if self
            .position
            .pending_ability_choice
            .as_ref()
            .is_some_and(|choice| choice.frame.entry == AbilityEntry::Deathrite)
        {
            return Ok(None);
        }
        let terminal = self.position.terminal.is_some();
        let pending = self
            .position
            .pending_deathrites
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        pending.resolving = None;
        Ok(if terminal {
            None
        } else {
            self.position.pending_deathrites.take()
        })
    }

    /// Finishes a paused Deathrite program, then the rest of the chain that was waiting on it.
    pub(super) fn resume_deathrite_program(
        &mut self,
        frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if !self.owns_resolving_deathrite(&frame) {
            return Err(GameError::IllegalAction);
        }
        self.run_effect_frame(frame, outcomes)?;
        match self.take_resolved_deathrite()? {
            Some(pending) => self.drive_deathrites(pending, outcomes, random_draws),
            None => Ok(()),
        }
    }

    /// Joins the deaths a Deathrite caused to the chain it belongs to. The program finishes its
    /// remaining operations first; the new triggers then resolve before the older ones.
    pub(super) fn record_deathrite_casualties(
        &mut self,
        frame: &EffectFrame,
        casualties: &DamageCasualties,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if casualties.minions.is_empty() && casualties.avatars.is_empty() {
            return Ok(());
        }
        if !casualties.avatars.is_empty() && !self.is_single_effect(frame) {
            return Err(GameError::UnsupportedMechanic(
                "mixed Deathrite clause at terminal damage".to_owned(),
            ));
        }
        let (sources, marked) = self.collect_minion_deaths(&casualties.minions)?;
        let batch = self.make_deathrite_batch(sources);
        let pending = self
            .position
            .pending_deathrites
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        pending.marked.extend(marked);
        if let Some(batch) = batch {
            pending.batches.insert(0, batch);
        }
        pending.defeated_avatars.extend(&casualties.avatars);
        if !casualties.avatars.is_empty() {
            self.finish_current_event_avatar_defeats(&casualties.avatars, outcomes);
        }
        Ok(())
    }

    /// Notes the player who could not draw for a Deathrite, which has just ended the game.
    pub(super) fn record_deathrite_deck_loss(
        &mut self,
        frame: &EffectFrame,
    ) -> Result<(), GameError> {
        if frame.entry != AbilityEntry::Deathrite || self.position.terminal.is_none() {
            return Ok(());
        }
        if !self.is_single_effect(frame) {
            return Err(GameError::UnsupportedMechanic(
                "mixed Deathrite clause at terminal draw".to_owned(),
            ));
        }
        self.position
            .pending_deathrites
            .as_mut()
            .ok_or(GameError::IllegalAction)?
            .deck_losers
            .push(frame.source.controller);
        Ok(())
    }

    /// Choosing or binding units is not a clause of its own.
    fn is_single_effect(&self, frame: &EffectFrame) -> bool {
        self.compiled_ability(frame.card_id, frame.entry)
            .is_some_and(|program| {
                program
                    .effects
                    .iter()
                    .filter(|effect| {
                        !matches!(effect, Effect::ChooseUnit(_) | Effect::BindUnitSet { .. })
                    })
                    .count()
                    == 1
            })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one Deathrite transaction preserves the printed effect and event order"
    )]
    pub(super) fn apply_deathrite_source(
        &mut self,
        source: &PendingDeathriteSource,
        pending: &mut PendingDeathrites,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let CardFacts::Minion(facts) = self.rules.cards[usize::from(source.unit.card.card_id.0)]
            .facts
            .clone()
        else {
            return Err(GameError::IllegalAction);
        };
        let damages = facts.deathrite_damage_each_unit_here.is_some();
        self.check_deathrite_source(
            source,
            damages || facts.deathrite_lose_life_per_nearby_site_controlled,
            damages,
        )?;
        let mut triggered_deaths = Vec::new();
        if let Some(amount) = facts.deathrite_damage_each_unit_here {
            let targets = self.units_sharing_footprint(&source.unit, false);
            let targets = targets
                .into_iter()
                .map(|(instance_id, kind, seat)| {
                    let status = self.unit_damage_status(kind, seat, &instance_id)?;
                    Ok((instance_id, kind, seat, status))
                })
                .collect::<Result<Vec<_>, GameError>>()?;
            for (target_instance_id, _, _, _) in &targets {
                outcomes.push("deathrite-damage-allocated", || {
                    json!({
                        "amount": amount,
                        "sourceInstanceId": source.instance_id,
                        "targetInstanceId": target_instance_id,
                    })
                });
            }
            for (target_instance_id, kind, seat, status) in targets {
                let result = self.apply_simple_damage_with_status(
                    kind,
                    seat,
                    &target_instance_id,
                    u16::from(amount),
                    UnitDamageSource {
                        origin: DamageOrigin::Other,
                        current_power: source.current_power,
                        lethal: source.lethal,
                    },
                    status,
                    outcomes,
                )?;
                if result.lethal_damage_dealt {
                    triggered_deaths.push(target_instance_id);
                }
                if result.avatar_defeated && !pending.defeated_avatars.contains(&seat) {
                    pending.defeated_avatars.push(seat);
                }
            }
            triggered_deaths = self
                .finish_damage_group(triggered_deaths, Vec::new())?
                .minions;
        }
        if !pending.defeated_avatars.is_empty() {
            if !Self::deathrite_has_only_terminal_safe_clause(&facts) {
                return Err(GameError::UnsupportedMechanic(
                    "mixed Deathrite clause at terminal damage".to_owned(),
                ));
            }
            if !triggered_deaths.is_empty() {
                let (sources, marked) = self.collect_minion_deaths(&triggered_deaths)?;
                pending.marked.extend(marked);
                if let Some(batch) = self.make_deathrite_batch(sources) {
                    pending.batches.insert(0, batch);
                }
            }
            self.finish_current_event_avatar_defeats(&pending.defeated_avatars, outcomes);
            return Ok(());
        }
        if let Some(amount) = facts.deathrite_heal {
            self.heal_avatar(
                source.controller,
                u64::from(amount),
                &source.instance_id,
                outcomes,
            )?;
        }
        if facts.deathrite_lose_life_per_nearby_site_controlled {
            let mut nearby = BTreeSet::new();
            for cell in Self::unit_occupied_cells(&source.unit) {
                nearby.insert(*cell);
                nearby.extend(cell.bordering(false));
                nearby.extend(cell.diagonals(false));
            }
            for seat in [Seat::North, Seat::South] {
                let attempted = Cell::ALL
                    .into_iter()
                    .filter(|cell| {
                        nearby.contains(cell)
                            && self.location_exists_in_region(*cell, source.unit.region)
                            && self.position.sites[cell.index()]
                                .as_ref()
                                .is_some_and(|site| site.controller == seat)
                    })
                    .count();
                let attempted = u16::try_from(attempted).map_err(|_| GameError::IllegalAction)?;
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                let old_life = avatar.life;
                avatar.life = old_life.saturating_sub(attempted);
                let lost = old_life - avatar.life;
                let reached_deaths_door = old_life > 0 && avatar.life == 0;
                if reached_deaths_door {
                    avatar.death_door_turn = Some(self.position.turn_number);
                }
                let life = avatar.life;
                if lost > 0 {
                    outcomes.push("avatar-life-lost", || {
                        json!({
                            "amount": lost,
                            "life": life,
                            "seat": seat,
                            "sourceInstanceId": source.instance_id,
                        })
                    });
                }
                if reached_deaths_door {
                    let turn_number = self.position.turn_number;
                    outcomes.push("avatar-reached-deaths-door", || {
                        json!({
                            "seat": seat,
                            "sourceInstanceId": source.instance_id,
                            "turnNumber": turn_number,
                        })
                    });
                }
            }
        }
        if facts.deathrite_draw_site {
            if self.draw_private_card(source.controller, DeckZone::Atlas) {
                outcomes.push("site-drawn", || {
                    json!({
                        "seat": source.controller,
                        "sourceInstanceId": source.instance_id,
                    })
                });
            } else {
                if !Self::deathrite_has_only_terminal_safe_clause(&facts) {
                    return Err(GameError::UnsupportedMechanic(
                        "mixed Deathrite clause at terminal draw".to_owned(),
                    ));
                }
                pending.deck_losers.push(source.controller);
                self.finish_deck_empty(source.controller, outcomes);
                return Ok(());
            }
        }
        if facts.deathrite_draw_spells {
            if self.draw_private_card(source.controller, DeckZone::Spellbook) {
                outcomes.push("spell-drawn", || {
                    json!({
                        "seat": source.controller,
                        "sourceInstanceId": source.instance_id,
                    })
                });
            } else {
                if !Self::deathrite_has_only_terminal_safe_clause(&facts) {
                    return Err(GameError::UnsupportedMechanic(
                        "mixed Deathrite clause at terminal draw".to_owned(),
                    ));
                }
                pending.deck_losers.push(source.controller);
                self.finish_deck_empty(source.controller, outcomes);
                return Ok(());
            }
        }
        if facts.deathrite_mill_sites {
            self.apply_mill_library(
                source.controller,
                DeckZone::Atlas,
                1,
                &source.instance_id,
                outcomes,
            );
        }
        if facts.deathrite_mill_spells {
            self.apply_mill_library(
                source.controller,
                DeckZone::Spellbook,
                1,
                &source.instance_id,
                outcomes,
            );
        }
        if !triggered_deaths.is_empty() {
            let (sources, marked) = self.collect_minion_deaths(&triggered_deaths)?;
            pending.marked.extend(marked);
            if let Some(batch) = self.make_deathrite_batch(sources) {
                pending.batches.insert(0, batch);
            }
        }
        Ok(())
    }

    pub(super) fn deathrite_has_only_terminal_safe_clause(facts: &MinionFacts) -> bool {
        let damage = facts.deathrite_damage_each_unit_here.is_some();
        let draw_site = facts.deathrite_draw_site;
        let draw_spells = facts.deathrite_draw_spells;
        let clause_count = [
            damage,
            facts.deathrite_heal.is_some(),
            facts.deathrite_lose_life_per_nearby_site_controlled,
            draw_site,
            draw_spells,
            facts.deathrite_mill_sites,
            facts.deathrite_mill_spells,
        ]
        .into_iter()
        .filter(|enabled| *enabled)
        .count();
        clause_count == 1 && (damage || draw_site || draw_spells)
    }

    pub(super) fn finish_current_event_avatar_defeats(
        &mut self,
        defeated_avatars: &[Seat],
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let mut unique = Vec::new();
        for seat in defeated_avatars {
            if !unique.contains(seat) {
                unique.push(*seat);
            }
        }
        if unique.len() == 2 {
            self.position.phase = Phase::Terminal;
            self.position.terminal = Some(TerminalResult::Draw {
                reason: DrawReason::SimultaneousAvatarDefeat,
            });
            outcomes.push(
                "game-ended",
                || json!({ "reason": "simultaneous_avatar_defeat", "result": "draw" }),
            );
        } else if let Some(&loser) = unique.first() {
            let winner = other_seat(loser);
            self.position.phase = Phase::Terminal;
            self.position.terminal = Some(TerminalResult::Win {
                loser,
                reason: WinReason::AvatarDefeated,
                winner,
            });
            outcomes.push(
                "game-ended",
                || json!({ "loser": loser, "reason": "avatar_defeated", "winner": winner }),
            );
        }
    }

    pub(super) fn emit_deferred_magic_resolved(
        &self,
        deferred: &DeferredMagicResolved,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let card_id = &self.rules.cards[usize::from(deferred.card_id.0)].id;
        outcomes.push("magic-resolved", || {
            json!({
                "cardId": card_id,
                "instanceId": deferred.instance_id,
                "owner": deferred.owner,
            })
        });
    }

    pub(super) fn finalize_marked_minions(
        &mut self,
        pending: &mut PendingDeathrites,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if pending.marked.is_empty() {
            return Ok(());
        }
        let (prior_region_deaths, prior_banishments) = self.region_settlement_removals();
        let mut departing = Vec::with_capacity(pending.marked.len());
        for reference in std::mem::take(&mut pending.marked) {
            let Some(index) = self
                .position
                .units
                .iter()
                .position(|unit| reference.matches(&unit.card) && unit.death_marked)
            else {
                return Err(GameError::UnsupportedMechanic(
                    "marked minion occurrence is no longer live at finalization".to_owned(),
                ));
            };
            departing.push(self.position.units.remove(index));
        }
        self.position.pending_deathrites = Some(pending.clone());
        for corpse in departing {
            let card_id = self.rules.cards[usize::from(corpse.card.card_id.0)]
                .id
                .clone();
            let instance_id = corpse.card.instance_id.clone();
            let owner = corpse.card.owner;
            let token = corpse.card.source == CardSource::Token;
            let fell_at = Location {
                cell: corpse.location,
                region: corpse.region,
            };
            let controller = corpse.controller;
            if !token {
                self.position.players[seat_index(owner)]
                    .cemetery
                    .push(corpse.card.clone());
            }
            self.release_carried_artifacts(
                UnitKind::Minion,
                controller,
                &instance_id,
                fell_at,
                outcomes,
            );
            outcomes.push(
                "minion-died",
                || json!({ "cardId": card_id, "instanceId": instance_id, "owner": owner }),
            );
            if token {
                outcomes.push(
                    "minion-banished",
                    || json!({ "cardId": card_id, "instanceId": instance_id, "owner": owner }),
                );
            }
        }
        self.revert_source_bound_controls(outcomes)?;
        let owned = self
            .position
            .pending_deathrites
            .take()
            .ok_or(GameError::IllegalAction)?;
        if owned != *pending {
            return Err(GameError::IllegalAction);
        }
        let (regional_deaths, banishments) = self.region_settlement_removals();
        let new_region_death = regional_deaths
            .iter()
            .any(|instance_id| !prior_region_deaths.contains(instance_id));
        let new_banishment = banishments
            .iter()
            .any(|instance_id| !prior_banishments.contains(instance_id));
        if new_region_death || new_banishment {
            return Err(GameError::UnsupportedMechanic(
                "regional exit discovered after marked minion finalization".to_owned(),
            ));
        }
        let static_deaths = self.static_power_death_ids()?;
        if !static_deaths.is_empty() {
            let (sources, marked) = self.collect_minion_deaths(&static_deaths)?;
            pending.marked.extend(marked);
            if let Some(batch) = self.make_deathrite_batch(sources) {
                pending.batches.insert(0, batch);
            }
        }
        self.reject_late_end_turn_triggers()
    }

    /// Restores the interrupted phase and hands control back to whatever the deaths interrupted.
    #[expect(
        clippy::too_many_lines,
        reason = "keeps the explicit continuation dispatcher and return restoration together"
    )]
    pub(super) fn resume_resolution_continuation(
        &mut self,
        continuation: ResolutionContinuation,
        return_phase: Phase,
        return_decision_seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let mut restore = || {
            self.position.phase = return_phase;
            self.position.decision_seat = return_decision_seat;
        };
        match continuation {
            ResolutionContinuation::TriggerBatch(mut pending) => {
                restore();
                // A group queued behind an interruption returns to the resumed phase,
                // not to the ordering prompt that was open when it was enqueued.
                pending.return_phase = return_phase;
                pending.return_decision_seat = return_decision_seat;
                self.drive_trigger_batch(pending, outcomes)
            }
            ResolutionContinuation::Genesis(trigger) => {
                restore();
                self.resolve_genesis_trigger(trigger, outcomes)
            }
            ResolutionContinuation::Sequence(steps) => {
                restore();
                for step in steps {
                    self.continue_resolution(step, outcomes)?;
                }
                Ok(())
            }
            ResolutionContinuation::TokenEntries(entries) => {
                restore();
                self.finish_token_entries(entries, outcomes)
            }
            ResolutionContinuation::EntryGenesis {
                sources,
                settle_regions,
            } => {
                restore();
                self.finish_entry_genesis(sources, settle_regions, outcomes)
            }
            ResolutionContinuation::SiteGenesisTail(continuation) => {
                restore();
                self.finish_site_genesis_tail(continuation, outcomes)
            }
            ResolutionContinuation::LegacyGenesisTail {
                source,
                card_id,
                seat,
            } => {
                restore();
                self.finish_legacy_genesis_tail(&source, card_id, seat, outcomes)
            }
            ResolutionContinuation::MagicResolved {
                resolution,
                held_card,
            } => {
                restore();
                self.finish_magic_resolution(&resolution, held_card, outcomes);
                Ok(())
            }
            ResolutionContinuation::StartTurnTriggerComplete { source_instance_id } => {
                restore();
                self.complete_start_turn_trigger(&source_instance_id, outcomes)
            }
            ResolutionContinuation::Effect(frame) => {
                restore();
                self.run_effect_frame(*frame, outcomes)
            }
            ResolutionContinuation::Blink(continuation) => {
                restore();
                self.finish_blink(&continuation, outcomes);
                Ok(())
            }
            ResolutionContinuation::DragProjectile(continuation) => {
                restore();
                self.continue_drag_projectile(&continuation, false, outcomes)
            }
            ResolutionContinuation::EndTurn(continuation) => {
                let mut local = Vec::new();
                self.continue_end_turn_effects(
                    continuation.seat,
                    &continuation.remaining_here_damage_ids,
                    &continuation.remaining_instance_ids,
                    outcomes,
                    Some(match random_draws {
                        Some(draws) => draws,
                        None => &mut local,
                    }),
                )
            }
            ResolutionContinuation::EndTurnProgramsComplete { seat } => {
                restore();
                self.finish_end_turn_programs(seat, outcomes)
            }
            ResolutionContinuation::EndTurnAuraDispel(continuation) => {
                restore();
                self.finish_wildfire_dead_end(&continuation, outcomes, random_draws)
            }
            ResolutionContinuation::EndTurnStart(continuation) => {
                restore();
                self.finish_end_turn_start(continuation, outcomes)
            }
            ResolutionContinuation::FirstStrike(continuation) => {
                self.continue_after_first_strike(continuation, outcomes)
            }
            ResolutionContinuation::LeapAttack(continuation) => {
                restore();
                self.finish_leap_attack(&continuation, outcomes)
            }
            ResolutionContinuation::PaidSummon(continuation) => {
                restore();
                self.finish_paid_summon(continuation, outcomes)
            }
            ResolutionContinuation::SiteGenesis(continuation) => {
                self.finish_site_genesis(continuation, outcomes)
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keeps the existing deathrite settlement owner together"
    )]
    pub(super) fn finish_deathrites(
        &mut self,
        mut pending: PendingDeathrites,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() {
            self.position.pending_deathrites = Some(pending);
            return Ok(());
        }
        let ordered_resolution = self.position.phase == Phase::TriggerOrder;
        if !pending.marked.is_empty()
            && (!pending.defeated_avatars.is_empty()
                || !pending.deck_losers.is_empty()
                || self.position.terminal.is_some())
        {
            return Err(GameError::UnsupportedMechanic(
                "terminal result during marked minion work".to_owned(),
            ));
        }
        if !pending.marked.is_empty()
            && matches!(
                pending.continuation,
                Some(ResolutionContinuation::PaidSummon(_))
            )
        {
            let Some(ResolutionContinuation::PaidSummon(continuation)) =
                pending.continuation.take()
            else {
                unreachable!("paid-summon continuation checked above");
            };
            let expected = continuation
                .sacrificed_minion_instance_ids
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>();
            let held = pending
                .marked
                .iter()
                .map(|reference| reference.instance_id().clone())
                .collect::<BTreeSet<_>>();
            if expected != held {
                return Err(GameError::UnsupportedMechanic(
                    "paid summon death wave includes a non-cost minion".to_owned(),
                ));
            }
            self.position.pending_deathrites = Some(pending.clone());
            self.position.phase = pending.return_phase;
            self.position.decision_seat = pending.return_decision_seat;
            self.finish_paid_summon(continuation, outcomes)?;
            pending =
                self.position
                    .pending_deathrites
                    .take()
                    .ok_or(GameError::UnsupportedMechanic(
                        "paid summon interrupted marked cost finalization".to_owned(),
                    ))?;
            if self.position.phase == Phase::TriggerOrder
                || self.position.phase == Phase::AbilityChoice
            {
                return Err(GameError::UnsupportedMechanic(
                    "paid summon entry work interrupted marked cost finalization".to_owned(),
                ));
            }
            let new_deaths = self.static_power_death_ids()?;
            if !new_deaths.is_empty() {
                return Err(GameError::UnsupportedMechanic(
                    "paid summon created a non-cost minion death".to_owned(),
                ));
            }
        }
        loop {
            self.finalize_marked_minions(&mut pending, outcomes)?;
            if !pending.batches.is_empty() {
                return self.drive_deathrites(pending, outcomes, random_draws);
            }
            if pending.marked.is_empty() {
                break;
            }
        }
        if let Some(deferred) = &pending.deferred_magic_resolved {
            self.emit_deferred_magic_resolved(deferred, outcomes);
        }
        self.position.pending_deathrites = None;
        let continuation = pending.continuation;
        let defeated = pending.defeated_avatars;
        let deck_losers = pending.deck_losers;
        let losers: Vec<_> = [Seat::North, Seat::South]
            .into_iter()
            .filter(|seat| defeated.contains(seat) || deck_losers.contains(seat))
            .collect();
        if losers.len() == 2 {
            self.emit_interrupted_magic_resolved(continuation.as_ref(), outcomes);
            let reason = if defeated.len() == 2 && deck_losers.is_empty() {
                DrawReason::SimultaneousAvatarDefeat
            } else {
                DrawReason::SimultaneousDefeat
            };
            self.position.phase = Phase::Terminal;
            self.position.terminal = Some(TerminalResult::Draw { reason });
            outcomes.push("game-ended", || {
                json!({
                    "reason": match reason {
                        DrawReason::SimultaneousAvatarDefeat => "simultaneous_avatar_defeat",
                        DrawReason::SimultaneousDefeat => "simultaneous_defeat",
                    },
                    "result": "draw",
                })
            });
        } else if let Some(&loser) = losers.first() {
            self.emit_interrupted_magic_resolved(continuation.as_ref(), outcomes);
            let winner = other_seat(loser);
            let reason = if defeated.contains(&loser) {
                WinReason::AvatarDefeated
            } else {
                WinReason::DeckEmpty
            };
            self.position.phase = Phase::Terminal;
            self.position.terminal = Some(TerminalResult::Win {
                loser,
                reason,
                winner,
            });
            outcomes.push("game-ended", || {
                json!({
                    "loser": loser,
                    "reason": match reason {
                        WinReason::AvatarDefeated => "avatar_defeated",
                        WinReason::DeckEmpty => "deck_empty",
                    },
                    "winner": winner,
                })
            });
        } else if let Some(continuation) = continuation {
            return self.resume_resolution_continuation(
                continuation,
                pending.return_phase,
                pending.return_decision_seat,
                outcomes,
                random_draws,
            );
        } else {
            self.position.phase = pending.return_phase;
            self.position.decision_seat = pending.return_decision_seat;
            self.reconcile_attack_window();
        }
        if self.position.terminal.is_some() && ordered_resolution {
            self.clear_ordered_terminal_continuations();
        } else if self.position.terminal.is_some()
            || self.position.pending_basic_movement.is_pending()
            || self.position.pending_ranged_step.is_pending()
        {
            self.reconcile_projectile_continuations()?;
        }
        Ok(())
    }

    pub(super) fn clear_ordered_terminal_continuations(&mut self) {
        self.position.pending_basic_movement = PendingField::Absent;
        self.position.pending_cemetery_summon = None;
        self.position.pending_discard_cards = None;
        self.position.pending_filtered_site_play = None;
        self.position.pending_chain_magic = PendingField::Absent;
        self.position.pending_ranged_step = PendingField::Absent;
        self.position.pending_combat = None;
        self.position.phase = Phase::Terminal;
    }
}
