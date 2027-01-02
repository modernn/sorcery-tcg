//! Enumerates the legal actions for the current decision.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

/// What a minion that must attack is held to.
#[derive(Clone, Copy)]
pub(super) enum RequiredAttack {
    ForcedSource,
    AnyUnit,
}

/// Who shoots, and from which layer.
#[derive(Clone, Copy)]
pub(super) struct Shooter<'a> {
    pub instance_id: &'a IdentityHash,
    pub seat: Seat,
    pub region: Region,
    /// Whether its projectiles go over the joined top and bottom edges.
    pub joined: bool,
}

impl Game {
    /// Enumerates typed legal actions in canonical order.
    ///
    /// # Errors
    ///
    /// Returns [`GameError`] if the current position cannot issue its required actions.
    pub fn legal_actions(&self) -> Result<Vec<IssuedAction>, GameError> {
        let mut actions = Vec::new();
        match self.position.phase {
            Phase::Allocate => self.append_allocate_actions(&mut actions)?,
            Phase::Attack => self.append_attack_actions(&mut actions)?,
            Phase::CemeterySummon => self.append_cemetery_summon_actions(&mut actions)?,
            Phase::ChainMagic => self.append_chain_magic_actions(&mut actions)?,
            Phase::TriggerOrder => self.append_trigger_order_actions(&mut actions)?,
            Phase::AbilityChoice => self.append_ability_choice_actions(&mut actions)?,
            Phase::DamageOrder => self.append_damage_order_actions(&mut actions)?,
            Phase::Defend => self.append_defend_actions(&mut actions)?,
            Phase::DiscardCard => self.append_discard_card_actions(&mut actions)?,
            Phase::Draw => self.append_draw_actions(&mut actions)?,
            Phase::EndTurnAura => self.append_end_turn_aura_actions(&mut actions)?,
            Phase::ArtifactEntry => self.append_artifact_entry_actions(&mut actions)?,
            Phase::FilteredSitePlay => self.append_filtered_site_play_actions(&mut actions)?,
            Phase::Genesis => self.append_genesis_actions(&mut actions)?,
            Phase::Intercept => self.append_intercept_actions(&mut actions)?,
            Phase::Mulligan => self.append_mulligan_actions(&mut actions)?,
            Phase::Main => {
                if !self.append_collection_actions(&mut actions)?
                    && !self.append_trap_reuse_actions(&mut actions)?
                {
                    self.append_main_actions(&mut actions)?;
                    self.append_held_spell_casts(self.position.decision_seat, &mut actions)?;
                }
            }
            Phase::Movement => self.append_basic_movement_actions(&mut actions)?,
            Phase::RandomChoice => self.append_random_choice_actions(&mut actions)?,
            Phase::RangedStep => self.append_ranged_step_actions(&mut actions)?,
            Phase::Route => self.append_route_actions(&mut actions)?,
            Phase::StartTurn => self.append_start_turn_actions(&mut actions)?,
            Phase::Terminal => {}
        }
        actions
            .sort_unstable_by(|left, right| compare_canonical(&left.descriptor, &right.descriptor));
        Ok(actions)
    }

    pub(super) fn append_basic_movement_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_basic_movement
            .as_pending()
            .ok_or(GameError::IllegalAction)?;
        if pending.seat != self.position.decision_seat {
            return Err(GameError::IllegalAction);
        }
        let label = pending.path.get(pending.path_index + 1).map_or_else(
            || {
                format!(
                    "Finish {}",
                    match pending.purpose {
                        BasicMovementPurpose::Defend => "Defend",
                        BasicMovementPurpose::MoveAndAttack => "Move and Attack",
                    }
                )
            },
            |destination| {
                format!(
                    "Continue {}… to {}",
                    &pending.source_instance_id.as_str()[..15],
                    destination.cell
                )
            },
        );
        self.push_action(
            actions,
            ActionDescriptor::ContinueBasicMovement {
                unit_instance_id: pending.source_instance_id.clone(),
            },
            label,
        );
        if !pending.ranged_strike_used {
            for descriptor in
                self.ranged_projectile_descriptors(pending.seat, &pending.source_instance_id, true)?
            {
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("movement Ranged action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        Ok(())
    }

    pub(super) fn append_ranged_step_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_ranged_step
            .as_pending()
            .ok_or(GameError::IllegalAction)?;
        if pending.seat != self.position.decision_seat {
            return Err(GameError::IllegalAction);
        }
        for descriptor in self.ranged_step_descriptors(pending)? {
            let label = descriptor
                .state_independent_label()
                .ok_or(GameError::IllegalAction)?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn append_chain_magic_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_chain_magic
            .as_pending()
            .ok_or(GameError::IllegalAction)?;
        if pending.seat != self.position.decision_seat || pending.targets.is_empty() {
            return Err(GameError::IllegalAction);
        }
        let player = &self.position.players[seat_index(pending.seat)];
        let card = player
            .hand_spellbook
            .iter()
            .find(|card| {
                card.card_id == pending.card_id && card.instance_id == pending.card_instance_id
            })
            .ok_or(GameError::IllegalAction)?;
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        let CardFacts::Magic(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        if facts.effect != MagicEffect::DamageChainNearbyUnits {
            return Err(GameError::IllegalAction);
        }
        let caster_kind = self
            .spellcasters(pending.seat)
            .into_iter()
            .find_map(|(kind, instance_id, element)| {
                (instance_id == pending.caster_instance_id
                    && Self::caster_element_accepts(element, facts.thresholds))
                .then_some(kind)
            })
            .ok_or(GameError::IllegalAction)?;
        let caster = match caster_kind {
            UnitKind::Avatar => UnitTarget::Avatar {
                instance_id: pending.caster_instance_id.clone(),
                seat: pending.seat,
            },
            UnitKind::Minion => UnitTarget::Minion {
                instance_id: pending.caster_instance_id.clone(),
                seat: pending.seat,
            },
        };
        let chosen_count =
            u64::try_from(pending.targets.len()).map_err(|_| GameError::IllegalAction)?;
        let cost = self.changed_cost(pending.seat, (None, facts.rarity), facts.mana_cost, None);
        let mana_paid =
            cost + CHAIN_MAGIC_EXTRA_TARGET_MANA.saturating_mul(chosen_count.saturating_sub(1));
        let can_resolve = self.spell_funds(pending.seat) >= mana_paid
            && facts
                .pay_life_as_additional_cost
                .is_none_or(|amount| player.avatar.life >= u16::from(amount))
            && (!facts.discard_card_as_additional_cost
                || pending
                    .discard_card_instance_id
                    .as_ref()
                    .is_some_and(|discard_id| {
                        self.chain_magic_discard_still_legal(
                            pending.seat,
                            &pending.card_instance_id,
                            discard_id,
                        )
                    }));
        if can_resolve {
            let finish = ActionDescriptor::ResolveChainMagic;
            self.push_action(
                actions,
                finish,
                format!(
                    "Cast {} through {} chosen unit{} ({mana_paid} mana)",
                    definition.id,
                    pending.targets.len(),
                    if pending.targets.len() == 1 { "" } else { "s" }
                ),
            );
        }
        let next_mana = cost + CHAIN_MAGIC_EXTRA_TARGET_MANA.saturating_mul(chosen_count);
        if self.spell_funds(pending.seat) >= next_mana {
            let previous = pending.targets.last().ok_or(GameError::IllegalAction)?;
            for target in
                self.chain_magic_targets(pending.seat, &caster, previous, &pending.targets)?
            {
                let descriptor = ActionDescriptor::ExtendChainMagic { target };
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("extend-chain-magic action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        Ok(())
    }

    pub(super) fn shooter_may_step_after_ranged_strike(
        &self,
        shooter_instance_id: &IdentityHash,
    ) -> bool {
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *shooter_instance_id
                && matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if facts.may_step_after_ranged_strike
                )
                // A printed follow-up: a silenced shooter may keep a granted Ranged, not this.
                && !self.minion_abilities_lost(unit)
        })
    }

    pub(super) fn resume_after_ranged_step(&mut self) {
        if let Some(pending) = self.position.pending_basic_movement.as_pending() {
            self.position.phase = Phase::Movement;
            self.position.decision_seat = pending.seat;
        } else {
            self.position.phase = Phase::Main;
            self.position.decision_seat = self.position.active_seat;
        }
    }

    pub(super) fn ranged_step_descriptors(
        &self,
        pending: &PendingRangedStep,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        let mut descriptors = vec![ActionDescriptor::ResolveRangedStep {
            choice: RangedStepChoice::Decline,
            from: None,
            path: None,
            to: None,
            unit_instance_id: pending.source_instance_id.clone(),
        }];
        let Some(unit) = self.position.units.iter().find(|unit| {
            unit.controller == pending.seat
                && unit.card.instance_id == pending.source_instance_id
                && !self.minion_abilities_lost(unit)
        }) else {
            return Ok(descriptors);
        };
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if !facts.may_step_after_ranged_strike {
            return Ok(descriptors);
        }
        let from = Location {
            cell: unit.location,
            region: unit.region,
        };
        let profile = self.minion_movement_profile(unit, facts, MovementCause::BasicMovement, 1)?;
        for path in self.single_steps(&pending.source_instance_id, from, profile) {
            let to = *path.last().ok_or(GameError::IllegalAction)?;
            descriptors.push(ActionDescriptor::ResolveRangedStep {
                choice: RangedStepChoice::Step,
                from: Some(from),
                path: Some(path),
                to: Some(to),
                unit_instance_id: pending.source_instance_id.clone(),
            });
        }
        Ok(descriptors)
    }

    pub(super) fn append_allocate_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let target = pending
            .combatants
            .get(pending.allocations.len())
            .ok_or(GameError::IllegalAction)?;
        let attack = self
            .combatant_strike_stats(
                pending.attacker_kind,
                pending.attacking_seat,
                &pending.attacker_instance_id,
            )?
            .amount;
        let assigned = pending
            .allocations
            .iter()
            .try_fold(0_u16, |total, allocation| {
                total.checked_add(allocation.amount)
            })
            .ok_or(GameError::IllegalAction)?;
        let remaining = attack
            .checked_sub(assigned)
            .ok_or(GameError::IllegalAction)?;
        let amounts = if pending.allocations.len() + 1 == pending.combatants.len() {
            remaining..=remaining
        } else {
            0..=remaining
        };
        for amount in amounts {
            let descriptor = ActionDescriptor::AllocateStrike {
                amount: u64::from(amount),
                target_instance_id: target.instance_id().clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("allocate-strike action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn pending_deathrite_order(&self) -> Result<&[PendingDeathriteSource], GameError> {
        let batch = self
            .position
            .pending_deathrites
            .as_ref()
            .and_then(|pending| pending.batches.first())
            .ok_or(GameError::IllegalAction)?;
        let sources = batch.pending_order().ok_or(GameError::IllegalAction)?;
        if sources.len() < 2
            || sources
                .first()
                .is_none_or(|source| source.controller != self.position.decision_seat)
        {
            return Err(GameError::IllegalAction);
        }
        Ok(sources)
    }

    pub(super) fn append_attack_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let must_attack_a_unit = matches!(pending.attacker_kind, UnitKind::Minion)
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == pending.attacker_instance_id)
                .and_then(|unit| {
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return None;
                    };
                    Some(facts.must_attack_a_unit_if_able)
                })
                .unwrap_or(false);
        let targets = self.attack_targets()?;
        let forced: Vec<_> = targets
            .iter()
            .filter(|target| self.combat_target_forces_attack(target))
            .cloned()
            .collect();
        let unit_targets = targets
            .iter()
            .any(|target| !matches!(target, CombatTarget::Site { .. }));
        let nearby_must_attack = matches!(pending.attacker_kind, UnitKind::Minion)
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == pending.attacker_instance_id)
                .is_some_and(|unit| self.minion_is_nearby_must_attack_artifact(unit));
        let (offered, omit_decline) = if !forced.is_empty() {
            (forced, true)
        } else if must_attack_a_unit && unit_targets {
            (
                targets
                    .into_iter()
                    .filter(|target| !matches!(target, CombatTarget::Site { .. }))
                    .collect(),
                true,
            )
        } else if nearby_must_attack && !targets.is_empty() {
            (targets, true)
        } else {
            (targets, false)
        };
        for target in offered {
            let descriptor = ActionDescriptor::DeclareAttack { target };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("declare-attack action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        if !omit_decline {
            let descriptor = ActionDescriptor::DeclineAttack;
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("decline-attack action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn append_defend_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let target = pending
            .original_target
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        self.append_all_defender_actions(actions, None)?;
        let choices: &[bool] =
            if pending.target_removed || matches!(target, CombatTarget::Site { .. }) {
                &[false]
            } else if pending.defenders.is_empty() {
                &[true]
            } else {
                &[true, false]
            };
        for original_target_participates in choices {
            let descriptor = ActionDescriptor::CloseDefend {
                original_target_participates: *original_target_participates,
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("close-defend action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn append_intercept_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        for target in self.interceptor_candidates()? {
            let descriptor = ActionDescriptor::Intercept {
                unit_instance_id: target.instance_id().clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("intercept action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        let descriptor = ActionDescriptor::CloseIntercept {};
        let label = descriptor
            .state_independent_label()
            .ok_or_else(|| invalid("close-intercept action requires a label"))?;
        self.push_action(actions, descriptor, label);
        Ok(())
    }

    pub(super) fn interceptor_candidates(&self) -> Result<Vec<UnitTarget>, GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let seat = other_seat(pending.attacking_seat);
        if self.combatant_stealthed(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )? || self.combatant_evades_interception(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )? {
            return Ok(Vec::new());
        }
        let attacker_region = self.combatant_region(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )?;
        if attacker_region == Region::Surface
            && self.unit_sheltered(
                self.combatant_occupied_cells(
                    pending.attacker_kind,
                    pending.attacking_seat,
                    &pending.attacker_instance_id,
                )?,
                pending.attacking_seat,
            )
        {
            return Ok(Vec::new());
        }
        let attacker_airborne = self.combatant_airborne(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )?;
        let unavailable: BTreeSet<_> = pending
            .defenders
            .iter()
            .map(|target| target.instance_id().clone())
            .collect();
        let mut candidates = Vec::new();
        let player = &self.position.players[seat_index(seat)];
        if attacker_region == Region::Surface
            && player.avatar.location == pending.cell
            && !player.avatar.tapped
            && !unavailable.contains(&player.avatar.card.instance_id)
            && !attacker_airborne
        {
            candidates.push(UnitTarget::Avatar {
                instance_id: player.avatar.card.instance_id.clone(),
                seat,
            });
        }
        for unit in &self.position.units {
            if unit.controller != seat
                || unit.region != attacker_region
                || !Self::unit_occupies_cell(unit, pending.cell)
                || unit.tapped
                || self.minion_is_disabled(unit)
                || unavailable.contains(&unit.card.instance_id)
            {
                continue;
            }
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                return Err(invalid("realm minion lacks Minion facts"));
            };
            if self.minion_has_keyword(unit, facts.cannot_defend_or_intercept, false)
                || unit.summoning_sickness && !self.minion_has_active_charge(unit)
                || attacker_airborne
                    && !self.minion_is_airborne(unit, facts)
                    && !self.minion_is_ranged(unit, facts)
            {
                continue;
            }
            candidates.push(UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat,
            });
        }
        Ok(candidates)
    }

    pub(super) fn combatant_stealthed(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<bool, GameError> {
        match kind {
            UnitKind::Avatar => Ok(false),
            UnitKind::Minion => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                .map(|unit| self.minion_has_active_stealth(unit))
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn combatant_airborne(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<bool, GameError> {
        if kind == UnitKind::Avatar {
            let at = self.position.players[seat_index(seat)].avatar.location;
            return Ok(self
                .carrier_at(instance_id, at, Region::Surface)
                .is_some_and(|carrier| {
                    self.minion_is_airborne(carrier, self.minion_facts_of(carrier))
                }));
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        Ok(self.minion_is_airborne(unit, facts))
    }

    pub(super) fn defender_candidates(
        &self,
    ) -> Result<Vec<(UnitKind, IdentityHash, Cell, MovementProfile)>, GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let seat = other_seat(pending.attacking_seat);
        let unavailable: BTreeSet<_> = pending
            .defenders
            .iter()
            .map(|target| target.instance_id().clone())
            .chain(
                pending
                    .original_target
                    .as_ref()
                    .filter(|target| !matches!(target, CombatTarget::Site { .. }))
                    .map(|target| target.instance_id().clone()),
            )
            .collect();
        let player = &self.position.players[seat_index(seat)];
        let mut candidates = Vec::new();
        if !player.avatar.tapped && !unavailable.contains(&player.avatar.card.instance_id) {
            candidates.push((
                UnitKind::Avatar,
                player.avatar.card.instance_id.clone(),
                player.avatar.location,
                MovementProfile {
                    airborne: false,
                    cause: MovementCause::BasicMovement,
                    joined_edges: self.static_joined_edges(self.avatar_subject(seat)),
                    maximum_cost: Some(self.avatar_basic_movement_steps(seat, &player.avatar)?),
                    moving_minion: false,
                    occupied_cells: None,
                    power: self.avatar_entry_power(seat),
                    regions: RegionAbilities::default(),
                    restriction: None,
                    seat,
                },
            ));
        }
        for unit in &self.position.units {
            if unit.controller != seat
                || unit.region != Region::Surface
                || unit.tapped
                || self.minion_is_disabled(unit)
                || unavailable.contains(&unit.card.instance_id)
            {
                continue;
            }
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                return Err(invalid("realm minion lacks Minion facts"));
            };
            if self.minion_has_keyword(unit, facts.cannot_defend_or_intercept, false) {
                continue;
            }
            if unit.summoning_sickness && !self.minion_has_active_charge(unit) {
                continue;
            }
            let mut profile = self.minion_movement_profile(
                unit,
                facts,
                MovementCause::BasicMovement,
                self.minion_basic_movement_steps(unit, facts)?,
            )?;
            if self.minion_has_keyword(unit, facts.cannot_defend, false) {
                profile.maximum_cost = None;
            }
            candidates.push((
                UnitKind::Minion,
                unit.card.instance_id.clone(),
                unit.location,
                profile,
            ));
        }
        Ok(candidates)
    }

    pub(super) fn attack_targets(&self) -> Result<Vec<CombatTarget>, GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        // Its own step may have disabled the attacker, as when a Waterbound minion lands.
        if !self.combatant_can_strike(pending.attacker_kind, &pending.attacker_instance_id) {
            return Ok(Vec::new());
        }
        let attacker_airborne = self.combatant_airborne(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )?;
        let opposing_seat = other_seat(pending.attacking_seat);
        let opposing_player = &self.position.players[seat_index(opposing_seat)];
        let attacker_cells = self.combatant_occupied_cells(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )?;
        // A fight only reaches the layer the attacker itself stands in.
        let attacker_region = self.combatant_region(
            pending.attacker_kind,
            pending.attacking_seat,
            &pending.attacker_instance_id,
        )?;
        let attacker_card = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == pending.attacker_instance_id)
            .map(|unit| unit.card.card_id);
        let mut targets = Vec::new();
        if attacker_region == Region::Surface
            && attacker_cells.contains(&opposing_player.avatar.location)
            && !self.unit_sheltered(&[opposing_player.avatar.location], opposing_seat)
            && !self.attack_forbidden(self.avatar_subject(opposing_seat))
        {
            targets.push(CombatTarget::Avatar {
                instance_id: opposing_player.avatar.card.instance_id.clone(),
                seat: opposing_seat,
            });
        }
        for unit in &self.position.units {
            if unit.controller != opposing_seat
                || unit.region != attacker_region
                || !Self::unit_occupied_cells(unit)
                    .iter()
                    .any(|cell| attacker_cells.contains(cell))
                || self.minion_has_active_stealth(unit)
                || unit.region == Region::Surface
                    && self.unit_sheltered(Self::unit_occupied_cells(unit), unit.controller)
                || self.attack_forbidden(Self::minion_subject(unit, self.minion_facts_of(unit)))
                || attacker_card.is_some_and(|card| self.minion_shuns(card, &unit.card.instance_id))
            {
                continue;
            }
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                return Err(invalid("realm minion lacks Minion facts"));
            };
            if !self.minion_is_airborne(unit, facts) || attacker_airborne {
                targets.push(CombatTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: opposing_seat,
                });
            }
        }
        if attacker_region == Region::Surface && self.attacker_can_target_sites(pending)? {
            for cell in attacker_cells {
                if let Some(site) = &self.position.sites[cell.index()]
                    && site.controller == opposing_seat
                    && !self.sheltered(&[*cell])
                    && !self.site_cannot_be_attacked(*cell)
                {
                    targets.push(CombatTarget::Site {
                        instance_id: site.card.instance_id.clone(),
                        seat: opposing_seat,
                    });
                }
            }
        }
        Ok(targets)
    }

    pub(super) fn append_discard_card_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_discard_cards
            .as_ref()
            .ok_or_else(|| invalid("discard-card phase lacks a pending Magic"))?;
        if pending.seat != self.position.decision_seat {
            return Err(invalid("discard-card choice belongs to another seat"));
        }
        let player = &self.position.players[seat_index(pending.seat)];
        let mut cards: Vec<_> = player
            .hand_atlas
            .iter()
            .map(|card| (DeckZone::Atlas, card))
            .chain(
                player
                    .hand_spellbook
                    .iter()
                    .map(|card| (DeckZone::Spellbook, card)),
            )
            .collect();
        cards.sort_unstable_by(|left, right| left.1.instance_id.cmp(&right.1.instance_id));
        for (zone, card) in cards {
            let card_id = &self.rules.cards[usize::from(card.card_id.0)].id;
            let identity = card.instance_id.as_str();
            self.push_action(
                actions,
                ActionDescriptor::DiscardCard {
                    card_instance_id: card.instance_id.clone(),
                    zone,
                },
                format!(
                    "Discard {card_id} {} from {}",
                    &identity[..15.min(identity.len())],
                    zone.as_str()
                ),
            );
        }
        Ok(())
    }

    pub(super) fn append_draw_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        for zone in [DeckZone::Atlas, DeckZone::Spellbook] {
            let descriptor = ActionDescriptor::Draw { zone };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("draw action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    /// Issues the free placements owed by an already selected cemetery minion.
    pub(super) fn append_cemetery_summon_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let seat = self.position.decision_seat;
        let pending = self
            .position
            .pending_cemetery_summon
            .as_ref()
            .ok_or_else(|| invalid("cemetery summon phase lacks its selected minion"))?;
        if pending.seat != seat {
            return Err(invalid("cemetery summon placement belongs to another seat"));
        }
        let card = self.position.players[seat_index(pending.card_owner)]
            .cemetery
            .iter()
            .find(|card| card.instance_id == pending.card_instance_id)
            .ok_or_else(|| invalid("selected cemetery minion left its cemetery"))?;
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        let CardFacts::Minion(facts) = &definition.facts else {
            return Err(invalid("selected cemetery minion lacks minion facts"));
        };
        for destination in self.free_summon_destinations(seat, facts) {
            self.push_action(
                actions,
                ActionDescriptor::SummonMinion {
                    card_id: definition.id.clone(),
                    card_instance_id: card.instance_id.clone(),
                    caster_instance_id: pending.caster_instance_id.clone(),
                    cell: destination.cell,
                    cells: destination.cells,
                    mana_cost: 0,
                    payment_mode: None,
                    region: destination.region,
                    sacrificed_minion_instance_ids: None,
                },
                format!(
                    "Raise {} at {} (free)",
                    definition.id,
                    Self::summon_destination_label(&destination)
                ),
            );
        }
        Ok(())
    }

    pub(super) fn append_pending_genesis_token_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        pending: &PendingGenesisToken,
    ) -> Result<(), GameError> {
        let seat = self.position.decision_seat;
        if pending.seat != seat {
            return Err(invalid("Genesis token choice belongs to another seat"));
        }
        self.push_action(
            actions,
            ActionDescriptor::ResolveGenesisToken {
                choice: GenesisTokenChoice::Decline,
            },
            "Decline the optional Genesis token".to_owned(),
        );
        if self.position.players[seat_index(pending.seat)].mana > 0 {
            let site = self.position.sites[pending.cell.index()]
                .as_ref()
                .ok_or_else(|| invalid("pending Genesis token source is missing"))?;
            let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
            else {
                return Err(invalid("pending Genesis token source is not a site"));
            };
            let token_card_id = facts
                .genesis_pay_one_mana_to_summon_token
                .as_deref()
                .ok_or_else(|| invalid("pending Genesis site lacks its token fact"))?;
            if !self.site_abilities_lost(pending.cell)
                && self.token_may_enter_cell(pending.seat, token_card_id, pending.cell)?
            {
                self.push_action(
                    actions,
                    ActionDescriptor::ResolveGenesisToken {
                        choice: GenesisTokenChoice::PayOneMana,
                    },
                    format!("Pay 1 to summon {token_card_id}"),
                );
            }
        }
        Ok(())
    }

    pub(super) fn append_genesis_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let seat = self.position.decision_seat;
        if let PendingField::Pending(pending) = &self.position.pending_genesis_spell_order {
            if pending.seat != seat {
                return Err(invalid("Genesis spell order belongs to another seat"));
            }
            let player = &self.position.players[seat_index(seat)];
            let count = usize::from(pending.count);
            if player.spellbook.len() < count {
                return Err(invalid("pending Genesis spell order exceeds its Spellbook"));
            }
            let indices: Vec<_> = (0..pending.count).collect();
            for order in permutations(&indices) {
                let label = order
                    .iter()
                    .map(|index| {
                        let card = &player.spellbook[usize::from(*index)];
                        self.rules.cards[usize::from(card.card_id.0)].id.as_str()
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.push_action(
                    actions,
                    ActionDescriptor::ResolveGenesisSpellOrder { order },
                    format!("Order next spells {label}"),
                );
            }
            return Ok(());
        }
        if let PendingField::Pending(pending) = &self.position.pending_genesis_token {
            return self.append_pending_genesis_token_actions(actions, pending);
        }
        let PendingField::Pending(pending) = &self.position.pending_genesis_spell else {
            return Err(invalid("Genesis phase lacks its pending choice"));
        };
        if pending.seat != seat {
            return Err(invalid("Genesis spell choice belongs to another seat"));
        }
        let top = self.position.players[seat_index(seat)]
            .spellbook
            .first()
            .ok_or_else(|| invalid("pending Genesis spell lacks a top card"))?;
        let card_id = &self.rules.cards[usize::from(top.card_id.0)].id;
        for choice in [GenesisSpellChoice::KeepNext, GenesisSpellChoice::BottomNext] {
            let label = match choice {
                GenesisSpellChoice::BottomNext => format!("Put {card_id} on bottom"),
                GenesisSpellChoice::KeepNext => format!("Keep {card_id} on top"),
            };
            self.push_action(
                actions,
                ActionDescriptor::ResolveGenesisSpell { choice },
                label,
            );
        }
        Ok(())
    }

    pub(super) fn append_mulligan_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let seat = self.position.decision_seat;
        let player = &self.position.players[seat_index(seat)];
        let hand: Vec<_> = player
            .hand_atlas
            .iter()
            .chain(&player.hand_spellbook)
            .collect();
        actions.reserve(76);
        for mask in 0_u8..(1_u8 << hand.len()) {
            if mask.count_ones() > 3 {
                continue;
            }
            let selected: Vec<_> = hand
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, card)| *card)
                .collect();
            let atlas: Vec<_> = selected
                .iter()
                .filter(|card| card.source == CardSource::Atlas)
                .map(|card| card.instance_id.clone())
                .collect();
            let spellbook: Vec<_> = selected
                .iter()
                .filter(|card| card.source == CardSource::Spellbook)
                .map(|card| card.instance_id.clone())
                .collect();
            for atlas_order in permutations(&atlas) {
                for spellbook_order in permutations(&spellbook) {
                    let descriptor = ActionDescriptor::Mulligan {
                        atlas_order: atlas_order.clone(),
                        spellbook_order,
                    };
                    let label = descriptor
                        .state_independent_label()
                        .ok_or_else(|| invalid("mulligan action requires a label"))?;
                    self.push_action(actions, descriptor, label);
                }
            }
        }
        Ok(())
    }

    pub(super) fn append_filtered_site_play_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_filtered_site_play
            .as_ref()
            .ok_or_else(|| invalid("filtered-site-play phase lacks a pending Magic"))?;
        if pending.seat != self.position.decision_seat {
            return Err(invalid("filtered-site-play choice belongs to another seat"));
        }
        self.append_play_site_actions(actions, pending.seat, Some(pending.water))?;
        self.push_action(
            actions,
            ActionDescriptor::DeclineFilteredSitePlay,
            "Decline the extra site play".to_owned(),
        );
        Ok(())
    }

    pub(super) fn append_play_site_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
        water: Option<bool>,
    ) -> Result<(), GameError> {
        let player = &self.position.players[seat_index(seat)];
        let CardFacts::Avatar(avatar) =
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(invalid("player Avatar lacks Avatar facts"));
        };
        let ordinary_cells = self.ordinary_site_cells(seat);
        for card in &player.hand_atlas {
            let definition = &self.rules.cards[usize::from(card.card_id.0)];
            let card_id = &definition.id;
            let CardFacts::Site(site_facts) = &definition.facts else {
                return Err(invalid("Atlas hand card lacks Site facts"));
            };
            if water.is_some_and(|want_water| {
                site_facts.elements.contains(Element::Water) != want_water
            }) {
                continue;
            }
            let cells = self.with_allowed_corners(seat, ordinary_cells.clone(), site_facts);
            let creates_rubble = avatar.earth_site_play_creates_adjacent_rubble
                && site_facts.elements.contains(Element::Earth);
            for cell in &cells {
                let rubble_choices: Vec<_> = if creates_rubble {
                    let candidates: Vec<_> = player
                        .avatar
                        .location
                        .bordering(crate::board::JoinedEdges::default())
                        .filter(|candidate| {
                            candidate != cell
                                && self.position.sites[candidate.index()].is_none()
                                && self.position.rubble[candidate.index()].is_none()
                        })
                        .map(Some)
                        .collect();
                    if candidates.is_empty() {
                        vec![None]
                    } else {
                        candidates
                    }
                } else {
                    vec![None]
                };
                let token_choices = if let Some(token_card_id) =
                    site_facts.genesis_pay_one_mana_to_summon_token.as_deref()
                {
                    let mut choices = vec![Some(GenesisTokenChoice::Decline)];
                    if !self.site_facts_abilities_lost(*cell, site_facts)
                        && self.can_pay_played_site_token(seat, *cell, card.card_id, site_facts)
                        && self.token_may_enter_played_site(
                            seat,
                            token_card_id,
                            *cell,
                            site_facts,
                        )?
                    {
                        choices.push(Some(GenesisTokenChoice::PayOneMana));
                    }
                    choices
                } else {
                    vec![None]
                };
                for genesis_token_choice in token_choices {
                    let token_suffix = match genesis_token_choice {
                        Some(GenesisTokenChoice::Decline) => " (decline Genesis)",
                        Some(GenesisTokenChoice::PayOneMana) => " (pay 1 for Genesis)",
                        None => "",
                    };
                    for create_rubble_at in &rubble_choices {
                        let rubble_suffix = create_rubble_at
                            .map_or_else(String::new, |cell| format!(" — create Rubble at {cell}"));
                        self.push_action(
                            actions,
                            ActionDescriptor::PlaySite {
                                card_id: card_id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                cell: *cell,
                                create_rubble_at: *create_rubble_at,
                                genesis_token_choice,
                            },
                            format!("Play {card_id} at {cell}{token_suffix}{rubble_suffix}"),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "main-phase legality keeps each engine-issued action filter together"
    )]
    pub(super) fn append_main_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let seat = self.position.decision_seat;
        let player = &self.position.players[seat_index(seat)];
        let CardFacts::Avatar(avatar) =
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(invalid("player Avatar lacks Avatar facts"));
        };
        if !player.avatar.tapped {
            self.append_play_site_actions(actions, seat, None)?;
            if avatar.replace_adjacent_rubble_with_top_atlas_site && !player.atlas.is_empty() {
                for target_cell in player
                    .avatar
                    .location
                    .bordering(crate::board::JoinedEdges::default())
                {
                    let Some(target_rubble_instance_id) =
                        self.position.rubble[target_cell.index()].as_ref()
                    else {
                        continue;
                    };
                    let descriptor = ActionDescriptor::ReplaceRubbleWithTopAtlasSite {
                        target_cell,
                        target_rubble_instance_id: target_rubble_instance_id.clone(),
                    };
                    let label = descriptor
                        .state_independent_label()
                        .ok_or_else(|| invalid("Rubble replacement requires a label"))?;
                    self.push_action(actions, descriptor, label);
                }
            }
            if avatar
                .tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn
            {
                let amount = player.air_thresholds_cast_this_turn.unwrap_or(0);
                let source_instance_id = player.avatar.card.instance_id.clone();
                let cells = std::iter::once(player.avatar.location)
                    .chain(
                        player
                            .avatar
                            .location
                            .bordering(crate::board::JoinedEdges::default()),
                    )
                    .chain(
                        player
                            .avatar
                            .location
                            .diagonals(crate::board::JoinedEdges::default()),
                    )
                    .filter(|cell| self.surface_location_exists(*cell))
                    .collect::<BTreeSet<_>>();
                for cell in cells {
                    self.push_action(
                        actions,
                        ActionDescriptor::ActivateSparkmage {
                            source_instance_id: source_instance_id.clone(),
                            target_location: Location {
                                cell,
                                region: Region::Surface,
                            },
                        },
                        format!("Tap Sparkmage to deal {amount} to a random other unit at {cell}"),
                    );
                }
            }
        }
        if !player.domain_established {
            return Ok(());
        }
        for source_cell in Cell::ALL {
            let Some(source) = self.position.sites[source_cell.index()].as_ref() else {
                continue;
            };
            let CardFacts::Site(source_facts) =
                &self.rules.cards[usize::from(source.card.card_id.0)].facts
            else {
                return Err(invalid("realm site lacks Site facts"));
            };
            if source.controller != seat
                || !source_facts.sacrifice_to_destroy_nearby_site
                || self.site_abilities_lost(source_cell)
            {
                continue;
            }
            let nearby = std::iter::once(source_cell)
                .chain(source_cell.bordering(crate::board::JoinedEdges::default()))
                .chain(source_cell.diagonals(crate::board::JoinedEdges::default()))
                .collect::<BTreeSet<_>>();
            for target_cell in Cell::ALL {
                if !nearby.contains(&target_cell) {
                    continue;
                }
                let target_site_instance_id = self.position.sites[target_cell.index()]
                    .as_ref()
                    .map(|site| site.card.instance_id.clone())
                    .or_else(|| self.position.rubble[target_cell.index()].clone());
                let Some(target_site_instance_id) = target_site_instance_id else {
                    continue;
                };
                let descriptor = ActionDescriptor::ActivateSiteDestruction {
                    source_site_instance_id: source.card.instance_id.clone(),
                    target_cell,
                    target_site_instance_id,
                };
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("site destruction action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        self.push_site_flight_actions(seat, actions)?;
        for descriptor in self.aura_cast_descriptors(seat) {
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("cast-aura action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        for card in &player.hand_spellbook {
            let definition = &self.rules.cards[usize::from(card.card_id.0)];
            let CardFacts::Magic(facts) = &definition.facts else {
                continue;
            };
            if self.spell_funds(seat)
                < self.changed_cost(seat, (None, facts.rarity), facts.mana_cost, None)
                || !self.thresholds_met(seat, facts.thresholds)
                || facts
                    .pay_life_as_additional_cost
                    .is_some_and(|amount| player.avatar.life < u16::from(amount))
            {
                continue;
            }
            for (caster_kind, caster_instance_id) in &self.magic_casters(seat, facts)? {
                if facts.effect == MagicEffect::DamageChainNearbyUnits {
                    let discard_ids = if facts.discard_card_as_additional_cost {
                        let options = self.chain_magic_discard_options(seat, &card.instance_id);
                        if options.is_empty() {
                            continue;
                        }
                        options
                    } else {
                        Vec::new()
                    };
                    let caster = match caster_kind {
                        UnitKind::Avatar => UnitTarget::Avatar {
                            instance_id: caster_instance_id.clone(),
                            seat,
                        },
                        UnitKind::Minion => UnitTarget::Minion {
                            instance_id: caster_instance_id.clone(),
                            seat,
                        },
                    };
                    for target in self.chain_magic_targets(seat, &caster, &caster, &[])? {
                        let discard_variants = if facts.discard_card_as_additional_cost {
                            discard_ids
                                .iter()
                                .map(|discard_id| Some(discard_id.clone()))
                                .collect::<Vec<_>>()
                        } else {
                            vec![None]
                        };
                        for discard_card_instance_id in discard_variants {
                            let descriptor = ActionDescriptor::BeginChainMagic {
                                card_id: definition.id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                caster_instance_id: caster_instance_id.clone(),
                                discard_card_instance_id,
                                target: target.clone(),
                            };
                            let label = descriptor.state_independent_label().ok_or_else(|| {
                                invalid("begin-chain-magic action requires a label")
                            })?;
                            self.push_action(actions, descriptor, label);
                        }
                    }
                    continue;
                }
                let mut choices = self.magic_choices(seat, caster_instance_id, card.card_id)?;
                if facts.discard_card_as_additional_cost {
                    choices = self.with_chosen_hand_discard(seat, &card.instance_id, choices);
                }
                for choice in choices {
                    let descriptor = ActionDescriptor::CastMagic {
                        ally: choice.ally.clone(),
                        ally_destination: choice.ally_destination,
                        ally_destination_cells: choice.ally_destination_cells,
                        ally_strike_location: choice.ally_strike_location,
                        card_id: definition.id.clone(),
                        card_instance_id: card.instance_id.clone(),
                        caster_instance_id: caster_instance_id.clone(),
                        cemetery_minion_instance_id: choice.cemetery_minion_instance_id.clone(),
                        cemetery_card_instance_ids: choice.cemetery_card_instance_ids.clone(),
                        discard_card_instance_id: choice.discard_card_instance_id.clone(),
                        discard_site_instance_id: choice.discard_site_instance_id.clone(),
                        draw_zone: choice.draw_zone,
                        target: choice.target.clone(),
                        target_artifact_instance_id: choice.target_artifact_instance_id.clone(),
                        target_aura_instance_id: choice.target_aura_instance_id.clone(),
                        target_location: choice.target_location,
                        target_site_instance_id: choice.target_site_instance_id.clone(),
                        tempted_destination: choice.tempted_destination,
                        tempted_enemy: choice.tempted_enemy.clone(),
                    };
                    let label = (if matches!(
                        facts.effect,
                        MagicEffect::GrantLethalToAllyThisTurn
                            | MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell
                    ) {
                        let ActionDescriptor::CastMagic {
                            ally: Some(ally), ..
                        } = &descriptor
                        else {
                            return Err(invalid("Lethal grant action requires an ally"));
                        };
                        format!(
                            "Cast {} to grant Lethal{} to {} {}…",
                            definition.id,
                            if matches!(
                                facts.effect,
                                MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell
                            ) {
                                " and draw"
                            } else {
                                ""
                            },
                            ally.kind(),
                            &ally.instance_id().as_str()[..15]
                        )
                    } else if matches!(
                        facts.effect,
                        MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn
                    ) {
                        let ActionDescriptor::CastMagic {
                            ally: Some(ally), ..
                        } = &descriptor
                        else {
                            return Err(invalid(
                                "next-strike double grant action requires an ally",
                            ));
                        };
                        format!(
                            "Cast {} to grant double damage on the next strike to {} {}…",
                            definition.id,
                            ally.kind(),
                            &ally.instance_id().as_str()[..15]
                        )
                    } else if matches!(
                        facts.effect,
                        MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell
                    ) {
                        if let ActionDescriptor::CastMagic {
                            ally: Some(ally), ..
                        } = &descriptor
                        {
                            format!(
                                "Cast {} to grant Stealth and draw to {} {}…",
                                definition.id,
                                ally.kind(),
                                &ally.instance_id().as_str()[..15]
                            )
                        } else {
                            descriptor
                                .state_independent_label()
                                .ok_or_else(|| invalid("cast-magic action requires a label"))?
                        }
                    } else if matches!(facts.effect, MagicEffect::GrantRangedToAllyThisTurn) {
                        let ActionDescriptor::CastMagic {
                            ally: Some(ally), ..
                        } = &descriptor
                        else {
                            return Err(invalid("Ranged grant action requires an ally"));
                        };
                        format!(
                            "Cast {} to grant Ranged to {} {}…",
                            definition.id,
                            ally.kind(),
                            &ally.instance_id().as_str()[..15]
                        )
                    } else if matches!(
                        facts.effect,
                        MagicEffect::GrantAirborneToAllyThisTurn
                            | MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell
                    ) {
                        let ActionDescriptor::CastMagic {
                            ally: Some(ally), ..
                        } = &descriptor
                        else {
                            return Err(invalid("Airborne grant action requires an ally"));
                        };
                        format!(
                            "Cast {} to grant Airborne{} to {} {}…",
                            definition.id,
                            if matches!(
                                facts.effect,
                                MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell
                            ) {
                                " and draw"
                            } else {
                                ""
                            },
                            ally.kind(),
                            &ally.instance_id().as_str()[..15]
                        )
                    } else if matches!(facts.effect, MagicEffect::LeapAttackAlly) {
                        let ActionDescriptor::CastMagic {
                            ally: Some(ally),
                            ally_destination: Some(destination),
                            ally_strike_location,
                            ..
                        } = &descriptor
                        else {
                            return Err(invalid("Leap Attack action requires an ally destination"));
                        };
                        let from = self.unit_target_location(ally)?;
                        let stays = from == *destination;
                        let strike = ally_strike_location.unwrap_or(*destination);
                        format!(
                            "Cast {}: {} {}… {} and strikes enemies at {}",
                            definition.id,
                            ally.kind(),
                            &ally.instance_id().as_str()[..15],
                            if stays {
                                "stays".to_owned()
                            } else {
                                format!("steps to {}", destination.cell)
                            },
                            strike.cell
                        )
                    } else {
                        descriptor
                            .state_independent_label()
                            .ok_or_else(|| invalid("cast-magic action requires a label"))?
                    }) + &self.minion_caster_suffix(seat, caster_instance_id);
                    self.push_action(actions, descriptor, label);
                }
            }
        }
        let spellcasters = self.spellcasters(seat);
        for card in &player.hand_spellbook {
            let definition = &self.rules.cards[usize::from(card.card_id.0)];
            let CardFacts::Minion(facts) = &definition.facts else {
                continue;
            };
            for destination in self.summon_destinations(seat, facts) {
                let can_discard_random_card = facts.alternative_summon_payment
                    == Some(AlternativeSummonPayment::DiscardRandomCardInsteadOfMana)
                    && (!player.hand_atlas.is_empty()
                        || player
                            .hand_spellbook
                            .iter()
                            .any(|candidate| candidate.instance_id != card.instance_id));
                let payments = [
                    (destination.mana_cost <= self.spell_funds(seat)).then_some((
                        destination.mana_cost,
                        None,
                        None,
                    )),
                    can_discard_random_card.then_some((
                        0,
                        Some(SummonPaymentMode::RandomCardDiscard),
                        None,
                    )),
                ];
                let mut sacrifice_payments = Vec::new();
                if facts.alternative_summon_payment
                    == Some(
                        AlternativeSummonPayment::SacrificeMinionAtSummoningLocationForManaDiscountTwo,
                    )
                {
                    let sacrifice_candidates = self.sacrifice_minions_at_summoning_location(
                        seat,
                        destination.cell,
                        destination.cells.as_ref(),
                    );
                    let useful_count = usize::try_from(destination.mana_cost.div_ceil(2))
                        .unwrap_or(usize::MAX)
                        .min(sacrifice_candidates.len());
                    for sacrificed in
                        nonempty_identity_combinations(&sacrifice_candidates, useful_count)
                    {
                        let count = u64::try_from(sacrificed.len())
                            .map_err(|_| GameError::IllegalAction)?;
                        let mana_cost = destination
                            .mana_cost
                            .saturating_sub(count.saturating_mul(2));
                        if mana_cost <= self.spell_funds(seat) {
                            sacrifice_payments.push((mana_cost, None, Some(sacrificed)));
                        }
                    }
                }
                for (mana_cost, payment_mode, sacrificed_minion_instance_ids) in
                    payments.into_iter().flatten().chain(sacrifice_payments)
                {
                    for (caster_kind, caster_instance_id, element) in &spellcasters {
                        if !Self::caster_element_accepts(*element, facts.thresholds)
                            || self.caster_refuses(
                                caster_instance_id,
                                facts.thresholds,
                                facts.rarity,
                            )
                        {
                            continue;
                        }
                        let caster_suffix = if *caster_kind == UnitKind::Minion {
                            self.minion_caster_suffix(seat, caster_instance_id)
                        } else {
                            String::new()
                        };
                        let payment = if payment_mode == Some(SummonPaymentMode::RandomCardDiscard)
                        {
                            "discard random card".to_owned()
                        } else if let Some(sacrificed) = &sacrificed_minion_instance_ids {
                            format!(
                                "{mana_cost} mana + sacrifice {} minion{}",
                                sacrificed.len(),
                                if sacrificed.len() == 1 { "" } else { "s" }
                            )
                        } else {
                            format!("{mana_cost} mana")
                        };
                        self.push_action(
                            actions,
                            ActionDescriptor::SummonMinion {
                                card_id: definition.id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                caster_instance_id: caster_instance_id.clone(),
                                cell: destination.cell,
                                cells: destination.cells,
                                mana_cost,
                                payment_mode,
                                region: destination.region,
                                sacrificed_minion_instance_ids: sacrificed_minion_instance_ids
                                    .clone(),
                            },
                            format!(
                                "Summon {} at {} ({payment}){caster_suffix}",
                                definition.id,
                                Self::summon_destination_label(&destination)
                            ),
                        );
                    }
                }
            }
        }
        for unit in &self.position.units {
            let Some(amount) = self.mana_activation_amount(seat, &unit.card.instance_id) else {
                continue;
            };
            let descriptor = ActionDescriptor::ActivateMana {
                amount: u64::from(amount),
                unit_instance_id: unit.card.instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("activate-mana action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        let avatar_id = &self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id;
        for descriptor in self.ranged_projectile_descriptors(seat, avatar_id, false)? {
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("shoot-projectile action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        for unit in &self.position.units {
            for descriptor in
                self.ranged_projectile_descriptors(seat, &unit.card.instance_id, false)?
            {
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("shoot-projectile action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
            for descriptor in self.damage_projectile_descriptors(seat, &unit.card.instance_id)? {
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("shoot-damage-projectile action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
            for descriptor in self.drag_projectile_descriptors(seat, &unit.card.instance_id)? {
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("shoot-drag-projectile action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        self.append_activated_program_actions(actions, seat)?;
        self.append_lent_ability_actions(actions, seat)?;
        self.append_hand_turns(actions, seat)?;
        self.append_area_damage_actions(actions, seat);
        self.append_discard_random_damage_actions(actions, seat);
        self.append_discard_to_gain_control_actions(actions, seat)?;
        if !player.avatar.tapped {
            let avatar = &player.avatar.card.instance_id;
            self.append_unit_move_actions(actions, seat, avatar, &[], &|_| true)?;
        }
        for unit in self
            .position
            .units
            .iter()
            .filter(|unit| self.minion_can_move_and_attack(unit, seat))
        {
            let minion = &unit.card.instance_id;
            self.append_unit_move_actions(actions, seat, minion, &[], &|_| true)?;
        }
        self.append_artifact_actions(actions, seat)?;
        if !player.avatar.tapped {
            let descriptor = ActionDescriptor::DrawSite;
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("draw-site action requires a label"))?;
            self.push_action(actions, descriptor, label);
            if avatar.draw_spell {
                let descriptor = ActionDescriptor::DrawSpell;
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("draw-spell action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        self.push_action(actions, ActionDescriptor::EndTurn, "End turn".to_owned());
        self.retain_mandatory_actions(actions)
    }

    /// A required action that is possible comes before anything else its player could do: an
    /// attack a minion must make, or a site under an Avatar in the void. With both, the player
    /// picks the order.
    fn retain_mandatory_actions(&self, actions: &mut Vec<IssuedAction>) -> Result<(), GameError> {
        let avatar_cell = self.position.players[seat_index(self.position.decision_seat)]
            .avatar
            .location;
        let under_avatar: Vec<_> = if self.surface_location_exists(avatar_cell) {
            Vec::new()
        } else {
            actions
                .iter()
                .filter(|action| {
                    matches!(&action.descriptor,
                        ActionDescriptor::PlaySite { cell, .. } if *cell == avatar_cell)
                })
                .cloned()
                .collect()
        };
        let attack_required = self.retain_mandatory_unit_attacks(actions)?;
        if under_avatar.is_empty() {
            return Ok(());
        }
        if !attack_required {
            actions.clear();
        }
        actions.extend(under_avatar);
        Ok(())
    }

    /// Returns whether some minion must attack.
    pub(super) fn retain_mandatory_unit_attacks(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<bool, GameError> {
        let seat = self.position.decision_seat;
        let mandatory: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| self.minion_must_attack_now(unit, seat, actions))
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        if mandatory.is_empty() {
            return Ok(false);
        }
        let forced_movers: Vec<_> = mandatory
            .iter()
            .filter(|instance_id| self.mover_has_forced_attack_path(instance_id, actions))
            .cloned()
            .collect();
        let unit_movers: Vec<_> = mandatory
            .iter()
            .filter(|instance_id| self.mover_has_printed_unit_attack_path(instance_id, actions))
            .cloned()
            .collect();
        // Which routes still lead to the attack is only known to the search, so a minion with
        // too many to list gets its list again with that duty in mind.
        let planners: Vec<_> = mandatory
            .iter()
            .filter(|instance_id| Self::mover_plans_routes(instance_id, actions))
            .collect();
        actions.retain(|action| {
            !matches!(&action.descriptor,
                ActionDescriptor::MoveAndAttack { unit_instance_id, .. }
                    if planners.contains(&unit_instance_id))
                && self.keep_mandatory_attack_action(
                    action,
                    &mandatory,
                    &forced_movers,
                    &unit_movers,
                )
        });
        for unit in &self.position.units {
            let minion = &unit.card.instance_id;
            if planners.contains(&minion) {
                let required = self.required_attack(unit);
                self.append_unit_move_actions(actions, seat, minion, &[], &|end| {
                    required.is_none_or(|required| self.attack_is_required(unit, required, end))
                })?;
            }
        }
        Ok(true)
    }

    fn mover_plans_routes(instance_id: &IdentityHash, actions: &[IssuedAction]) -> bool {
        actions.iter().any(|action| {
            matches!(&action.descriptor,
                ActionDescriptor::PlanRoute { unit_instance_id, .. }
                    if unit_instance_id == instance_id)
        })
    }

    /// Whether some move of the minion, listed or still to be planned, ends where `ends` allows.
    fn mover_can_end(
        &self,
        unit: &UnitPosition,
        actions: &[IssuedAction],
        ends: &dyn Fn(Location) -> bool,
    ) -> bool {
        let instance_id = &unit.card.instance_id;
        actions.iter().any(|action| {
            matches!(&action.descriptor,
                ActionDescriptor::MoveAndAttack { unit_instance_id, to, .. }
                    if unit_instance_id == instance_id && ends(*to))
        }) || Self::mover_plans_routes(instance_id, actions)
            && self.minion_route_can_end(unit, ends)
    }

    /// The attack a minion that must make one is held to, when only some squares allow it.
    pub(super) fn required_attack(&self, unit: &UnitPosition) -> Option<RequiredAttack> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return None;
        };
        if self.minion_route_can_end(unit, &|end| {
            self.attack_is_required(unit, RequiredAttack::ForcedSource, end)
        }) {
            Some(RequiredAttack::ForcedSource)
        } else if facts.must_attack_a_unit_if_able
            && self.minion_route_can_end(unit, &|end| {
                self.attack_is_required(unit, RequiredAttack::AnyUnit, end)
            })
        {
            Some(RequiredAttack::AnyUnit)
        } else {
            None
        }
    }

    pub(super) fn attack_is_required(
        &self,
        unit: &UnitPosition,
        required: RequiredAttack,
        end: Location,
    ) -> bool {
        match required {
            RequiredAttack::ForcedSource => self.minion_would_attack_forced_source(unit, end),
            RequiredAttack::AnyUnit => self.minion_would_have_unit_attack_target(unit, end),
        }
    }

    pub(super) fn minion_must_attack_now(
        &self,
        unit: &UnitPosition,
        seat: Seat,
        actions: &[IssuedAction],
    ) -> bool {
        if !self.minion_can_move_and_attack(unit, seat) {
            return false;
        }
        self.mover_has_forced_attack_path(&unit.card.instance_id, actions)
            || self.mover_has_printed_unit_attack_path(&unit.card.instance_id, actions)
            || (self.minion_is_nearby_must_attack_artifact(unit)
                && self.mover_can_end(unit, actions, &|end| {
                    self.minion_would_have_any_attack_target(unit, end)
                }))
    }

    pub(super) fn mover_has_forced_attack_path(
        &self,
        instance_id: &IdentityHash,
        actions: &[IssuedAction],
    ) -> bool {
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return false;
        };
        self.mover_can_end(unit, actions, &|end| {
            self.minion_would_attack_forced_source(unit, end)
        })
    }

    pub(super) fn mover_has_printed_unit_attack_path(
        &self,
        instance_id: &IdentityHash,
        actions: &[IssuedAction],
    ) -> bool {
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return false;
        };
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        facts.must_attack_a_unit_if_able
            && self.mover_can_end(unit, actions, &|end| {
                self.minion_would_have_unit_attack_target(unit, end)
            })
    }

    pub(super) fn keep_mandatory_attack_action(
        &self,
        action: &IssuedAction,
        mandatory: &[IdentityHash],
        forced_movers: &[IdentityHash],
        unit_movers: &[IdentityHash],
    ) -> bool {
        let ActionDescriptor::MoveAndAttack {
            unit_instance_id,
            to,
            ..
        } = &action.descriptor
        else {
            return false;
        };
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *unit_instance_id)
        else {
            return false;
        };
        if !mandatory
            .iter()
            .any(|instance_id| instance_id == unit_instance_id)
        {
            return false;
        }
        if forced_movers
            .iter()
            .any(|instance_id| instance_id == unit_instance_id)
        {
            self.minion_would_attack_forced_source(unit, *to)
        } else if unit_movers
            .iter()
            .any(|instance_id| instance_id == unit_instance_id)
        {
            self.minion_would_have_unit_attack_target(unit, *to)
        } else {
            true
        }
    }

    pub(super) fn minion_is_nearby_must_attack_artifact(&self, unit: &UnitPosition) -> bool {
        let unit_cells = Self::unit_occupied_cells(unit);
        self.position.artifacts.iter().any(|artifact| {
            let Ok(facts) = self.artifact_facts(artifact) else {
                return false;
            };
            if !self.artifact_source_active(artifact)
                || facts.effect != ArtifactEffect::NearbyMinionsMustAttackIfAble
            {
                return false;
            }
            let Ok(location) = self.artifact_location(artifact) else {
                return false;
            };
            location.region == unit.region
                && Self::footprints_nearby(unit_cells, std::slice::from_ref(&location.cell))
        })
    }

    pub(super) fn artifact_doubles_nearby_unit_strikes(&self, artifact: &ArtifactPosition) -> bool {
        let Ok(facts) = self.artifact_facts(artifact) else {
            return false;
        };
        self.artifact_source_active(artifact)
            && (facts.nearby_strikes_against_units_deal_double_damage
                || facts.effect == ArtifactEffect::NearbyStrikesAgainstUnitsDealDoubleDamage)
    }

    pub(super) fn nearby_unit_strike_multiplier(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<u16, GameError> {
        let doubles = self
            .nearby_unit_strike_sources(kind, seat, instance_id)?
            .count();
        1_u16
            .checked_shl(u32::try_from(doubles).map_err(|_| GameError::IllegalAction)?)
            .ok_or(GameError::IllegalAction)
    }

    pub(super) fn nearby_unit_strike_sources(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<impl Iterator<Item = &ArtifactPosition>, GameError> {
        let region = self.combatant_region(kind, seat, instance_id)?;
        let cells = self.combatant_occupied_cells(kind, seat, instance_id)?;
        Ok(self.position.artifacts.iter().filter(move |artifact| {
            self.artifact_doubles_nearby_unit_strikes(artifact)
                && self.artifact_location(artifact).is_ok_and(|location| {
                    location.region == region
                        && Self::footprints_nearby(cells, std::slice::from_ref(&location.cell))
                })
        }))
    }

    pub(super) fn nearby_unit_strike_amount(
        &self,
        amount: u16,
        additive_bonus: u16,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<u16, GameError> {
        let multiplier = self.nearby_unit_strike_multiplier(kind, seat, instance_id)?;
        if additive_bonus > 0 && multiplier > 1 {
            return Err(GameError::UnsupportedMechanic(
                "additive and nearby doubling strike modifiers require a damage-order choice"
                    .to_owned(),
            ));
        }
        amount
            .checked_mul(multiplier)
            .ok_or(GameError::IllegalAction)
    }

    /// Whether an Aura keeps what is atop any of these sites from being attacked or intercepted.
    pub(super) fn sheltered(&self, cells: &[Cell]) -> bool {
        let view = continuous::EffectiveView::new(self);
        cells.iter().any(|cell| {
            self.surface_location_exists(*cell)
                && view.aura_covers_cell(*cell, AuraEffect::ShelterAffectedSitesUntilControllerTurn)
        })
    }

    fn attack_forbidden(&self, subject: super::statics::StaticSubject<'_>) -> bool {
        // Manifest validation rules out an unanswerable recipient query.
        self.static_cannot(subject, crate::ability::StaticAct::BeAttacked)
            .unwrap_or(false)
    }

    /// Whether projectiles pass the unit without hitting it.
    pub(super) fn projectiles_pass(&self, subject: super::statics::StaticSubject<'_>) -> bool {
        // Manifest validation rules out an unanswerable recipient query.
        self.static_cannot(subject, crate::ability::StaticAct::BeHitByProjectiles)
            .unwrap_or(false)
    }

    /// The same for a unit on the surface there, unless the Aura can't affect it.
    pub(super) fn unit_sheltered(&self, cells: &[Cell], seat: Seat) -> bool {
        self.sheltered(cells) && !self.shielded_from_all_but_units((Region::Surface, cells, seat))
    }

    pub(super) fn minion_would_have_any_attack_target(
        &self,
        unit: &UnitPosition,
        destination: Location,
    ) -> bool {
        self.minion_would_have_unit_attack_target(unit, destination)
            || self.minion_would_have_site_attack_target(unit, destination)
    }

    pub(super) fn minion_would_have_site_attack_target(
        &self,
        unit: &UnitPosition,
        destination: Location,
    ) -> bool {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        let attacker = Self::unit_arrived_at(unit, facts, destination);
        if self.minion_has_keyword(&attacker, facts.cannot_attack_sites, false)
            || destination.region != Region::Surface
        {
            return false;
        }
        let attacker_cells = Self::unit_occupied_cells(&attacker);
        let opposing_seat = other_seat(unit.controller);
        attacker_cells.iter().any(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| site.controller == opposing_seat)
                && !self.sheltered(&[*cell])
                && !self.site_cannot_be_attacked(*cell)
        })
    }

    pub(super) fn minion_would_have_unit_attack_target(
        &self,
        unit: &UnitPosition,
        destination: Location,
    ) -> bool {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        let attacker = Self::unit_arrived_at(unit, facts, destination);
        let attacker_airborne = self.minion_is_airborne(&attacker, facts);
        let attacker_cells = Self::unit_occupied_cells(&attacker);
        let opposing_seat = other_seat(unit.controller);
        let opposing_player = &self.position.players[seat_index(opposing_seat)];
        if destination.region == Region::Surface
            && attacker_cells.contains(&opposing_player.avatar.location)
            && !self.unit_sheltered(&[opposing_player.avatar.location], opposing_seat)
            && !self.attack_forbidden(self.avatar_subject(opposing_seat))
        {
            return true;
        }
        self.position.units.iter().any(|enemy| {
            if enemy.controller != opposing_seat
                || enemy.region != destination.region
                || enemy.card.instance_id == unit.card.instance_id
                || !Self::unit_occupied_cells(enemy)
                    .iter()
                    .any(|cell| attacker_cells.contains(cell))
                || self.minion_has_active_stealth(enemy)
                || enemy.region == Region::Surface
                    && self.unit_sheltered(Self::unit_occupied_cells(enemy), enemy.controller)
                || self.attack_forbidden(Self::minion_subject(enemy, self.minion_facts_of(enemy)))
                || self.minion_shuns(unit.card.card_id, &enemy.card.instance_id)
            {
                return false;
            }
            let CardFacts::Minion(enemy_facts) =
                &self.rules.cards[usize::from(enemy.card.card_id.0)].facts
            else {
                return false;
            };
            !self.minion_is_airborne(enemy, enemy_facts) || attacker_airborne
        })
    }

    pub(super) fn minion_would_attack_forced_source(
        &self,
        unit: &UnitPosition,
        destination: Location,
    ) -> bool {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        let attacker = Self::unit_arrived_at(unit, facts, destination);
        let attacker_airborne = self.minion_is_airborne(&attacker, facts);
        let attacker_cells = Self::unit_occupied_cells(&attacker);
        let opposing_seat = other_seat(unit.controller);
        self.position.units.iter().any(|enemy| {
            if enemy.controller != opposing_seat
                || enemy.region != destination.region
                || enemy.card.instance_id == unit.card.instance_id
                || !Self::unit_occupied_cells(enemy)
                    .iter()
                    .any(|cell| attacker_cells.contains(cell))
                || self.minion_has_active_stealth(enemy)
                || enemy.region == Region::Surface
                    && self.unit_sheltered(Self::unit_occupied_cells(enemy), enemy.controller)
                || self.attack_forbidden(Self::minion_subject(enemy, self.minion_facts_of(enemy)))
                || self.minion_shuns(unit.card.card_id, &enemy.card.instance_id)
            {
                return false;
            }
            let CardFacts::Minion(enemy_facts) =
                &self.rules.cards[usize::from(enemy.card.card_id.0)].facts
            else {
                return false;
            };
            enemy_facts.enemies_must_attack_this_if_able
                && (!self.minion_is_airborne(enemy, enemy_facts) || attacker_airborne)
        })
    }

    pub(super) fn combat_target_forces_attack(&self, target: &CombatTarget) -> bool {
        let CombatTarget::Minion { instance_id, seat } = target else {
            return false;
        };
        self.position
            .units
            .iter()
            .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
            .and_then(|unit| {
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return None;
                };
                Some(facts.enemies_must_attack_this_if_able)
            })
            .unwrap_or(false)
    }

    /// Whether the minion can tap for a cost: summoning sickness stops that unless it has Charge.
    fn minion_can_pay_tap(&self, unit: &UnitPosition) -> bool {
        !unit.tapped && (!unit.summoning_sickness || self.minion_has_active_charge(unit))
    }

    pub(super) fn mana_activation_amount(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Option<u8> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return None;
        }
        let unit = self.position.units.iter().find(|unit| {
            unit.card.instance_id == *instance_id
                && unit.controller == seat
                && self.minion_can_pay_tap(unit)
        })?;
        if self.minion_abilities_lost(unit) {
            return None;
        }
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return None;
        };
        facts.tap_for_mana
    }

    /// Offers each adjacent location a ready area-damage minion can currently blanket.
    pub(super) fn append_area_damage_actions(&self, actions: &mut Vec<IssuedAction>, seat: Seat) {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return;
        }
        for unit in &self.position.units {
            if unit.controller != seat
                || !self.minion_can_pay_tap(unit)
                || self.minion_abilities_lost(unit)
                || !matches!(
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts)
                        if facts.tap_to_damage_each_unit_at_adjacent_location
                )
            {
                continue;
            }
            let Some(SelectionSpec::Location {
                relation,
                or_near: None,
            }) = self.rules.cards[usize::from(unit.card.card_id.0)]
                .abilities
                .activated
                .as_ref()
                .and_then(|ability| ability.selection)
            else {
                continue;
            };
            let occupied = Self::unit_occupied_cells(unit);
            for target_location in self.selected_locations(unit.region, occupied, relation) {
                let cell = target_location.cell;
                self.push_action(
                    actions,
                    ActionDescriptor::ActivateAreaDamage {
                        source_instance_id: unit.card.instance_id.clone(),
                        target_location,
                    },
                    format!(
                        "Tap {}… to damage every unit at {cell}",
                        &unit.card.instance_id.as_str()[..15]
                    ),
                );
            }
        }
    }

    /// Offers each discard-funded random damage activation the controller can currently pay for.
    pub(super) fn append_discard_random_damage_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return;
        }
        let player = &self.position.players[seat_index(seat)];
        let mut discards: Vec<_> = player.hand_spellbook.iter().collect();
        discards.sort_unstable_by(|left, right| left.instance_id.cmp(&right.instance_id));
        if discards.is_empty() {
            return;
        }
        for unit in &self.position.units {
            if unit.controller != seat || self.minion_abilities_lost(unit) {
                continue;
            }
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                continue;
            };
            if facts
                .discard_spell_to_damage_random_other_unit_here
                .is_none()
            {
                continue;
            }
            for discard in &discards {
                let card_id = &self.rules.cards[usize::from(discard.card_id.0)].id;
                self.push_action(
                    actions,
                    ActionDescriptor::ActivateDiscardRandomDamage {
                        discard_card_instance_id: discard.instance_id.clone(),
                        source_instance_id: unit.card.instance_id.clone(),
                    },
                    format!(
                        "Discard {card_id} to activate {}…",
                        &unit.card.instance_id.as_str()[..15]
                    ),
                );
            }
        }
    }

    /// Offers each nearby-Avatar discard that can steal a granting enemy minion.
    pub(super) fn append_discard_to_gain_control_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) -> Result<(), GameError> {
        for descriptor in self.discard_to_gain_control_descriptors(seat)? {
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("discard-to-gain-control action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn discard_to_gain_control_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return Ok(Vec::new());
        }
        let player = &self.position.players[seat_index(seat)];
        let avatar = UnitTarget::Avatar {
            instance_id: player.avatar.card.instance_id.clone(),
            seat,
        };
        let avatar_region = self.unit_target_region(&avatar)?;
        let avatar_cells = self.unit_target_occupied_cells(&avatar)?.to_vec();
        let discards: Vec<_> = [
            (DeckZone::Atlas, &player.hand_atlas),
            (DeckZone::Spellbook, &player.hand_spellbook),
        ]
        .into_iter()
        .flat_map(|(zone, hand)| {
            hand.iter()
                .map(move |card| (card.instance_id.clone(), zone))
        })
        .collect();
        if discards.is_empty() {
            return Ok(Vec::new());
        }
        let mut descriptors = Vec::new();
        for unit in &self.position.units {
            // Its present controller may do it too, so that borrowed control lasts.
            if unit.region != avatar_region {
                continue;
            }
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                continue;
            };
            if !facts.nearby_avatars_may_discard_card_to_gain_control_of_this
                || self.minion_abilities_lost(unit)
            {
                continue;
            }
            if !Self::footprints_nearby(&avatar_cells, Self::unit_occupied_cells(unit)) {
                continue;
            }
            for (discard_card_instance_id, discard_zone) in &discards {
                descriptors.push(ActionDescriptor::ActivateDiscardToGainControl {
                    discard_card_instance_id: discard_card_instance_id.clone(),
                    discard_zone: *discard_zone,
                    minion_instance_id: unit.card.instance_id.clone(),
                });
            }
        }
        Ok(descriptors)
    }

    pub(super) fn damage_projectile_descriptors(
        &self,
        seat: Seat,
        shooter_instance_id: &IdentityHash,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return Ok(Vec::new());
        }
        let Some(shooter) =
            self.position.units.iter().find(|unit| {
                unit.controller == seat && unit.card.instance_id == *shooter_instance_id
            })
        else {
            return Ok(Vec::new());
        };
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(shooter.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if facts.tap_to_shoot_projectile_damage.is_none()
            || shooter.region != Region::Surface
            || self.minion_abilities_lost(shooter)
            || !self.minion_can_pay_tap(shooter)
        {
            return Ok(Vec::new());
        }

        Ok(self
            .projectile_options(shooter, usize::MAX)
            .into_iter()
            .map(|option| ActionDescriptor::ShootDamageProjectile {
                direction: option.direction,
                hit: option.hit,
                path: option.path,
                shooter_instance_id: shooter_instance_id.clone(),
            })
            .collect())
    }

    pub(super) fn drag_projectile_descriptors(
        &self,
        seat: Seat,
        shooter_instance_id: &IdentityHash,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return Ok(Vec::new());
        }
        let Some(shooter) =
            self.position.units.iter().find(|unit| {
                unit.controller == seat && unit.card.instance_id == *shooter_instance_id
            })
        else {
            return Ok(Vec::new());
        };
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(shooter.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if !facts.shoots_drag_projectile
            || shooter.region != Region::Surface
            || self.minion_abilities_lost(shooter)
            || !self.minion_can_pay_tap(shooter)
        {
            return Ok(Vec::new());
        }
        Ok(self
            .projectile_options(shooter, usize::MAX)
            .into_iter()
            .flat_map(|option| {
                // A miss leaves nothing to haul back, so only a hit offers the fight choice.
                let arrivals: &[bool] = if option.hit.is_some() {
                    &[false, true]
                } else {
                    &[false]
                };
                arrivals
                    .iter()
                    .map(|fight_on_arrival| ActionDescriptor::ShootDragProjectile {
                        direction: option.direction,
                        fight_on_arrival: *fight_on_arrival,
                        hit: option.hit.clone(),
                        path: option.path.clone(),
                        shooter_instance_id: shooter_instance_id.clone(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect())
    }

    pub(super) fn ranged_projectile_descriptors(
        &self,
        seat: Seat,
        shooter_instance_id: &IdentityHash,
        allow_tapped: bool,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        let main = self.position.phase == Phase::Main
            && self.position.active_seat == seat
            && self.position.decision_seat == seat;
        let movement = allow_tapped
            && self.position.phase == Phase::Movement
            && self
                .position
                .pending_basic_movement
                .as_pending()
                .is_some_and(|pending| {
                    pending.seat == seat
                        && pending.source_instance_id == *shooter_instance_id
                        && !pending.ranged_strike_used
                });
        if !main && !movement {
            return Ok(Vec::new());
        }
        let avatar = &self.position.players[seat_index(seat)].avatar;
        if avatar.card.instance_id == *shooter_instance_id {
            return Ok(self.avatar_shots(seat));
        }
        let Some(shooter) =
            self.position.units.iter().find(|unit| {
                unit.controller == seat && unit.card.instance_id == *shooter_instance_id
            })
        else {
            return Ok(Vec::new());
        };
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(shooter.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if !self.minion_is_ranged(shooter, facts)
            || movement
                && (!facts.may_ranged_strike_once_during_basic_movement
                    || self.minion_abilities_lost(shooter))
            || self.minion_is_disabled(shooter)
            || shooter.tapped && !allow_tapped
            // Readiness counted when the movement began.
            || main && shooter.summoning_sickness && !self.minion_has_active_charge(shooter)
        {
            return Ok(Vec::new());
        }
        let maximum_steps = self.ranged_projectile_range(shooter);
        Ok(self
            .projectile_options(shooter, maximum_steps)
            .into_iter()
            .map(|option| ActionDescriptor::ShootProjectile {
                direction: option.direction,
                hit: option.hit,
                path: option.path,
                shooter_instance_id: shooter_instance_id.clone(),
            })
            .collect())
    }

    /// The shots of an Avatar a continuous effect makes Ranged, in the Main phase.
    fn avatar_shots(&self, seat: Seat) -> Vec<ActionDescriptor> {
        let avatar = &self.position.players[seat_index(seat)].avatar;
        if self.position.phase != Phase::Main || avatar.tapped {
            return Vec::new();
        }
        let Some(steps) = self.static_ranged_steps(self.avatar_subject(seat)) else {
            return Vec::new();
        };
        let range = usize::from(steps) + usize::from(self.site_extends_range(avatar.location));
        let shooter = Shooter {
            instance_id: &avatar.card.instance_id,
            seat,
            region: Region::Surface,
            joined: false,
        };
        self.projectile_options_from(shooter, avatar.location, range)
            .into_iter()
            .map(|option| ActionDescriptor::ShootProjectile {
                direction: option.direction,
                hit: option.hit,
                path: option.path,
                shooter_instance_id: avatar.card.instance_id.clone(),
            })
            .collect()
    }

    /// Whether Ranged units atop the site on `cell` shoot one step further.
    fn site_extends_range(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.ranged_units_here_range_bonus
                ) && !self.site_abilities_lost(cell)
            })
    }

    /// One cardinal step or the printed number, and one more for each range-bonus site the shooter is on.
    pub(super) fn ranged_projectile_range(&self, shooter: &UnitPosition) -> usize {
        let printed = match &self.rules.cards[usize::from(shooter.card.card_id.0)].facts {
            CardFacts::Minion(facts) if !self.minion_abilities_lost(shooter) => {
                usize::from(facts.ranged_steps.unwrap_or(1))
            }
            _ => 1,
        };
        // Ranged values don't add up.
        let printed = self
            .static_ranged_steps(Self::minion_subject(shooter, self.minion_facts_of(shooter)))
            .filter(|_| !self.minion_is_disabled(shooter))
            .map_or(printed, |steps| printed.max(usize::from(steps)));
        if shooter.region != Region::Surface {
            return printed;
        }
        printed
            + Self::unit_occupied_cells(shooter)
                .iter()
                .filter(|cell| self.site_extends_range(**cell))
                .count()
    }

    pub(super) fn projectile_options(
        &self,
        shooter: &UnitPosition,
        maximum_steps: usize,
    ) -> Vec<ProjectileOption> {
        let from = Shooter {
            instance_id: &shooter.card.instance_id,
            seat: shooter.controller,
            region: shooter.region,
            joined: self.projectiles_join_top_bottom(shooter),
        };
        Self::unit_occupied_cells(shooter)
            .iter()
            .flat_map(|cell| self.projectile_options_from(from, *cell, maximum_steps))
            .collect()
    }

    /// A projectile stays in the region it was shot from.
    pub(super) fn projectile_options_from(
        &self,
        shooter: Shooter<'_>,
        origin_cell: Cell,
        maximum_steps: usize,
    ) -> Vec<ProjectileOption> {
        let Shooter {
            instance_id: shooter_instance_id,
            seat,
            joined,
            ..
        } = shooter;
        let origin = Location {
            cell: origin_cell,
            region: shooter.region,
        };
        // An ally on the square the shot starts from is behind it, whatever else that ally covers.
        // A large shooter's other squares are ordinary path.
        let ignored = |unit: &UnitPosition| {
            unit.controller == seat && Self::unit_occupies_cell(unit, origin_cell)
        };
        let denied = self.projectile_denied(origin_cell, origin.region, seat);
        let mut options = Vec::new();
        for direction in [
            ProjectileDirection::East,
            ProjectileDirection::North,
            ProjectileDirection::South,
            ProjectileDirection::West,
        ] {
            let mut path = vec![origin];
            if denied {
                options.push(ProjectileOption {
                    direction,
                    hit: None,
                    path,
                });
                continue;
            }
            loop {
                let location = path.last().copied().unwrap_or(origin);
                let mut hits = Vec::new();
                for target_seat in [Seat::North, Seat::South] {
                    let avatar = &self.position.players[seat_index(target_seat)].avatar;
                    if origin.region == Region::Surface
                        && avatar.card.instance_id != *shooter_instance_id
                        && avatar.location == location.cell
                        && (location.cell != origin_cell || target_seat != seat)
                        && !self.projectiles_pass(self.avatar_subject(target_seat))
                    {
                        hits.push(UnitTarget::Avatar {
                            instance_id: avatar.card.instance_id.clone(),
                            seat: target_seat,
                        });
                    }
                }
                hits.extend(
                    self.position
                        .units
                        .iter()
                        .filter(|unit| {
                            unit.card.instance_id != *shooter_instance_id
                                && unit.region == origin.region
                                && Self::unit_occupies_cell(unit, location.cell)
                                && !self.minion_has_active_stealth(unit)
                                && !ignored(unit)
                                && !self.projectiles_pass(Self::minion_subject(
                                    unit,
                                    self.minion_facts_of(unit),
                                ))
                        })
                        .map(|unit| UnitTarget::Minion {
                            instance_id: unit.card.instance_id.clone(),
                            seat: unit.controller,
                        }),
                );
                if !hits.is_empty() {
                    hits.sort_unstable_by(|left, right| {
                        left.instance_id().cmp(right.instance_id())
                    });
                    options.extend(hits.into_iter().map(|hit| ProjectileOption {
                        direction,
                        hit: Some(hit),
                        path: path.clone(),
                    }));
                    break;
                }
                if path.len() > maximum_steps {
                    options.push(ProjectileOption {
                        direction,
                        hit: None,
                        path,
                    });
                    break;
                }
                let Some(next) =
                    Self::joined_projectile_step(joined, (origin_cell, location.cell), direction)
                        .filter(|next| !self.projectile_kept_out(*next, origin.region, seat))
                else {
                    options.push(ProjectileOption {
                        direction,
                        hit: None,
                        path,
                    });
                    break;
                };
                if !self.location_exists_in_region(next, origin.region) {
                    options.push(ProjectileOption {
                        direction,
                        hit: None,
                        path,
                    });
                    break;
                }
                path.push(Location {
                    cell: next,
                    region: origin.region,
                });
            }
        }
        options
    }

    /// Whether the unit's own projectiles go over the joined top and bottom edges.
    pub(super) fn projectiles_join_top_bottom(&self, shooter: &UnitPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(shooter.card.card_id.0)].facts,
            CardFacts::Minion(facts) if facts.projectiles_join_top_bottom && !self.edges_sealed()
        ) && !self.minion_abilities_lost(shooter)
    }

    /// The next location of a projectile shot from `origin`. One that goes all the way around
    /// ends before it is back where it left.
    pub(super) fn joined_projectile_step(
        joined: bool,
        (origin, cell): (Cell, Cell),
        direction: ProjectileDirection,
    ) -> Option<Cell> {
        let next = Self::projectile_step(cell, direction).or_else(|| match direction {
            ProjectileDirection::North if joined => Some(Cell::ALL[cell.index() - 3]),
            ProjectileDirection::South if joined => Some(Cell::ALL[cell.index() + 3]),
            _ => None,
        })?;
        (next != origin).then_some(next)
    }

    pub(super) fn projectile_step(cell: Cell, direction: ProjectileDirection) -> Option<Cell> {
        let index = cell.index();
        match direction {
            ProjectileDirection::East if cell.file_index() < 4 => Some(Cell::ALL[index + 4]),
            ProjectileDirection::North if cell.rank_index() < 3 => Some(Cell::ALL[index + 1]),
            ProjectileDirection::South if cell.rank_index() > 0 => Some(Cell::ALL[index - 1]),
            ProjectileDirection::West if cell.file_index() > 0 => Some(Cell::ALL[index - 4]),
            _ => None,
        }
    }

    pub(super) fn spellcasters(
        &self,
        seat: Seat,
    ) -> Vec<(UnitKind, IdentityHash, Option<ElementSet>)> {
        let view = continuous::EffectiveView::new(self);
        std::iter::once((
            UnitKind::Avatar,
            self.position.players[seat_index(seat)]
                .avatar
                .card
                .instance_id
                .clone(),
            None,
        ))
        .chain(self.position.units.iter().filter_map(|unit| {
            if unit.controller != seat {
                return None;
            }
            view.caster(unit)
                .map(|elements| (UnitKind::Minion, unit.card.instance_id.clone(), elements))
        }))
        .collect()
    }

    /// Who can cast this Magic: the seat's Spellcasters, and minions it names itself.
    pub(super) fn magic_casters(
        &self,
        seat: Seat,
        facts: &crate::facts::MagicFacts,
    ) -> Result<Vec<(UnitKind, IdentityHash)>, GameError> {
        let mut casters: Vec<_> = self
            .spellcasters(seat)
            .into_iter()
            .filter(|(_, instance_id, elements)| {
                Self::caster_element_accepts(*elements, facts.thresholds)
                    && !self.caster_refuses(instance_id, facts.thresholds, facts.rarity)
            })
            .map(|(kind, instance_id, _)| (kind, instance_id))
            .collect();
        if facts.also_cast_by.is_empty() {
            return Ok(casters);
        }
        for unit in &self.position.units {
            let any_ally = facts.also_cast_by.iter().any(|subtype| subtype == "*");
            if unit.controller != seat
                || self.minion_is_disabled(unit)
                || !any_ally && self.minion_abilities_lost(unit)
                || casters
                    .iter()
                    .any(|(_, instance_id)| *instance_id == unit.card.instance_id)
            {
                continue;
            }
            for subtype in &facts.also_cast_by {
                if any_ally || self.minion_has_subtype(unit, subtype)? {
                    casters.push((UnitKind::Minion, unit.card.instance_id.clone()));
                    break;
                }
            }
        }
        Ok(casters)
    }

    /// Elemental Spellcaster uses the spell's threshold, not the caster's identity.
    pub(super) fn caster_element_accepts(
        elements: Option<ElementSet>,
        thresholds: Thresholds,
    ) -> bool {
        elements.is_none_or(|elements| elements.iter().any(|element| thresholds.get(element) > 0))
    }

    pub(super) fn spellcaster_can_cast(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
        thresholds: Thresholds,
    ) -> bool {
        if self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id
            == *instance_id
        {
            return true;
        }
        let view = continuous::EffectiveView::new(self);
        self.position.units.iter().any(|unit| {
            unit.controller == seat
                && unit.card.instance_id == *instance_id
                && view
                    .caster(unit)
                    .is_some_and(|elements| Self::caster_element_accepts(elements, thresholds))
        })
    }

    pub(super) fn spellcaster_kind(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Option<UnitKind> {
        if self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id
            == *instance_id
        {
            return Some(UnitKind::Avatar);
        }
        let view = continuous::EffectiveView::new(self);
        self.position
            .units
            .iter()
            .find(|unit| {
                unit.controller == seat
                    && unit.card.instance_id == *instance_id
                    && view.caster(unit).is_some()
            })
            .map(|_| UnitKind::Minion)
    }

    pub(super) fn append_artifact_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) -> Result<(), GameError> {
        let descriptors = self
            .artifact_cast_descriptors(seat)
            .into_iter()
            .chain(self.pick_up_artifact_descriptors(seat)?)
            .chain(self.drop_artifact_descriptors(seat)?)
            .chain(self.artifact_damage_descriptors(seat)?)
            .chain(self.artifact_discard_area_damage_descriptors(seat)?)
            .chain(self.artifact_roll_damage_descriptors(seat)?)
            .chain(self.artifact_sacrifice_control_descriptors(seat)?)
            .chain(self.artifact_collection_descriptors(seat)?);
        for descriptor in descriptors {
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("artifact action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn artifact_cast_descriptors(&self, seat: Seat) -> Vec<ActionDescriptor> {
        let player = &self.position.players[seat_index(seat)];
        let spellcasters = self.spellcasters(seat);
        let bearers = self.seat_unit_targets(seat);
        let cells: Vec<_> = self.controlled_site_cells(seat).collect();
        let mut descriptors = Vec::new();
        for card in &player.hand_spellbook {
            let definition = &self.rules.cards[usize::from(card.card_id.0)];
            let CardFacts::Artifact(facts) = &definition.facts else {
                continue;
            };
            let Some(printed) = facts.mana_cost.filter(|_| !facts.token) else {
                continue;
            };
            let mana_cost = self.changed_cost(seat, (None, facts.rarity), printed, None);
            if !artifact_effect_supported(facts.effect)
                || self.spell_funds(seat) < mana_cost
                || !self.thresholds_met(seat, facts.thresholds)
            {
                continue;
            }
            for (_, caster_instance_id, element) in &spellcasters {
                if !Self::caster_element_accepts(*element, facts.thresholds)
                    || self.caster_refuses(caster_instance_id, facts.thresholds, facts.rarity)
                {
                    continue;
                }
                let conjure = |bearer, bearer_cell, cell| ActionDescriptor::CastArtifact {
                    bearer,
                    bearer_cell,
                    card_id: definition.id.clone(),
                    card_instance_id: card.instance_id.clone(),
                    caster_instance_id: caster_instance_id.clone(),
                    cell,
                    mana_cost,
                };
                if facts.cast_entry.is_some() {
                    // The opponent picks the site afterwards; without one it cannot be cast.
                    if self.artifact_entry_cells(seat).next().is_some() {
                        descriptors.push(conjure(None, None, None));
                    }
                    continue;
                }
                descriptors.extend(cells.iter().map(|cell| conjure(None, None, Some(*cell))));
                if facts.cannot_be_carried {
                    continue;
                }
                for bearer in &bearers {
                    let Ok(occupied) = self.unit_target_occupied_cells(bearer) else {
                        continue;
                    };
                    if occupied.len() <= 1 {
                        descriptors.push(conjure(Some(bearer.clone()), None, None));
                        continue;
                    }
                    descriptors.extend(
                        occupied
                            .iter()
                            .map(|cell| conjure(Some(bearer.clone()), Some(*cell), None)),
                    );
                }
            }
        }
        descriptors
    }

    pub(super) fn pick_up_artifact_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        let turn = Some(self.position.turn_number);
        let mut descriptors = Vec::new();
        for unit in self.seat_unit_targets(seat) {
            let turns = self.unit_target_artifact_turns(&unit)?;
            if turns.picked_up_artifacts == turn || self.unit_target_is_disabled(&unit)? {
                continue;
            }
            let region = self.unit_target_region(&unit)?;
            let cells = self.unit_target_occupied_cells(&unit)?.to_vec();
            for cell in &cells {
                let mut instance_ids = Vec::new();
                let mut reachable = self.loose_artifact_instance_ids(*cell, region);
                if let Some(cost) = self.steals_artifacts_costing(&unit) {
                    for other in self.units_at(*cell, region) {
                        if other.instance_id() == unit.instance_id() {
                            continue;
                        }
                        for artifact in &self.position.artifacts {
                            if artifact.bearer() == Some(&other)
                                && self
                                    .artifact_facts(artifact)?
                                    .mana_cost
                                    .is_none_or(|mana| mana <= u64::from(cost))
                            {
                                reachable.push(artifact.card.instance_id.clone());
                            }
                        }
                    }
                }
                for instance_id in reachable {
                    let artifact = self
                        .position
                        .artifacts
                        .iter()
                        .find(|artifact| artifact.card.instance_id == instance_id)
                        .ok_or(GameError::IllegalAction)?;
                    if self.artifact_facts(artifact)?.cannot_be_carried {
                        continue;
                    }
                    instance_ids.push(instance_id);
                }
                instance_ids.sort_unstable();
                let count = instance_ids.len();
                let (units, room) = self.units_to_pick_up(&unit, *cell, region)?;
                let mut artifacts = nonempty_identity_combinations(&instance_ids, count);
                let mut passengers = nonempty_identity_combinations(&units, room.min(units.len()));
                artifacts.insert(0, Vec::new());
                passengers.insert(0, Vec::new());
                for unit_instance_ids in passengers {
                    for artifact_instance_ids in &artifacts {
                        if artifact_instance_ids.is_empty() && unit_instance_ids.is_empty() {
                            continue;
                        }
                        descriptors.push(ActionDescriptor::PickUpArtifacts {
                            artifact_instance_ids: artifact_instance_ids.clone(),
                            cell: (cells.len() > 1).then_some(*cell),
                            unit: unit.clone(),
                            unit_instance_ids: unit_instance_ids.clone(),
                        });
                    }
                }
            }
        }
        Ok(descriptors)
    }

    /// The dearest artifact this unit may take from another one, while it has its abilities.
    fn steals_artifacts_costing(&self, unit: &UnitTarget) -> Option<u8> {
        self.position
            .units
            .iter()
            .find(|minion| minion.card.instance_id == *unit.instance_id())
            .filter(|minion| !self.minion_abilities_lost(minion))
            .and_then(|minion| self.minion_facts_of(minion).steals_artifacts_costing)
    }

    /// Every unit at one place, whoever controls it.
    fn units_at(&self, cell: Cell, region: Region) -> Vec<UnitTarget> {
        self.selected_units(
            UnitQuery {
                region: Some(region),
                cells: Some(&[cell]),
                kind: None,
                controller: None,
                exclude: None,
            },
            crate::ability::SpatialRelation::Here,
            None,
        )
    }

    pub(super) fn drop_artifact_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        let turn = Some(self.position.turn_number);
        let mut descriptors = Vec::new();
        for unit in self.seat_unit_targets(seat) {
            let turns = self.unit_target_artifact_turns(&unit)?;
            if turns.dropped_artifacts == turn
                || turns.interacted == turn
                || self.unit_target_is_disabled(&unit)?
            {
                continue;
            }
            let mut instance_ids = self.carried_artifact_instance_ids(&unit);
            instance_ids.sort_unstable();
            let count = instance_ids.len();
            let mut units: Vec<_> = self
                .carried_units(unit.instance_id())
                .iter()
                .map(|carried| carried.instance_id().clone())
                .collect();
            units.sort_unstable();
            let mut artifacts = nonempty_identity_combinations(&instance_ids, count);
            let mut passengers = nonempty_identity_combinations(&units, units.len());
            artifacts.insert(0, Vec::new());
            passengers.insert(0, Vec::new());
            for unit_instance_ids in passengers {
                for artifact_instance_ids in &artifacts {
                    if artifact_instance_ids.is_empty() && unit_instance_ids.is_empty() {
                        continue;
                    }
                    descriptors.push(ActionDescriptor::DropArtifacts {
                        artifact_instance_ids: artifact_instance_ids.clone(),
                        unit: unit.clone(),
                        unit_instance_ids: unit_instance_ids.clone(),
                    });
                }
            }
        }
        Ok(descriptors)
    }

    /// Whether the seat may activate a carried Artifact ability at all right now.
    pub(super) fn artifact_activation_window(&self, seat: Seat) -> bool {
        self.position.phase == Phase::Main
            && self.position.active_seat == seat
            && self.position.decision_seat == seat
    }

    /// The ready bearer, the Artifact's region, and every other ready ally standing with that
    /// bearer that can pay the second tap.
    ///
    /// "Standing with" is footprint overlap in the Artifact's region, not only the remembered
    /// carried cell. Measured range then walks from every occupied bearer cell. A loose
    /// Artifact has no bearer to tap, a spent bearer cannot pay the first tap, and a lone
    /// bearer has nobody to pay the second, so each of those yields nothing.
    pub(super) fn artifact_tap_pair_helpers(
        &self,
        artifact: &ArtifactPosition,
        seat: Seat,
        effect: ArtifactEffect,
        allies: &[UnitTarget],
    ) -> Result<Option<(UnitTarget, Location, Vec<UnitTarget>)>, GameError> {
        let Some(bearer) = artifact.bearer() else {
            return Ok(None);
        };
        if !self.artifact_source_active(artifact)
            || bearer.seat() != seat
            || self.artifact_facts(artifact)?.effect != effect
            || !self.unit_target_is_ready(bearer)?
        {
            return Ok(None);
        }
        let carried_at = self.artifact_location(artifact)?;
        let bearer_cells = self.unit_target_occupied_cells(bearer)?;
        let mut helpers = Vec::new();
        for helper in allies {
            if helper.instance_id() != bearer.instance_id()
                && self.unit_target_is_ready(helper)?
                && self.unit_target_region(helper)? == carried_at.region
                && self
                    .unit_target_occupied_cells(helper)?
                    .iter()
                    .any(|cell| bearer_cells.contains(cell))
            {
                helpers.push(helper.clone());
            }
        }
        Ok((!helpers.is_empty()).then(|| (bearer.clone(), carried_at, helpers)))
    }

    /// Offers each measured Artifact damage activation the seat can pay for right now.
    pub(super) fn artifact_damage_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if !self.artifact_activation_window(seat) {
            return Ok(Vec::new());
        }
        let allies = self.seat_unit_targets(seat);
        let mut descriptors = Vec::new();
        for artifact in &self.position.artifacts {
            let Some((bearer, carried_at, helpers)) = self.artifact_tap_pair_helpers(
                artifact,
                seat,
                ArtifactEffect::TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree,
                &allies,
            )?
            else {
                continue;
            };
            let Some(SelectionSpec::Unit { kind, relation, .. }) = self.rules.cards
                [usize::from(artifact.card.card_id.0)]
            .abilities
            .activated
            .as_ref()
            .and_then(|ability| ability.selection) else {
                return Err(GameError::IllegalAction);
            };
            let targets = self.selected_units(
                UnitQuery {
                    region: Some(carried_at.region),
                    cells: Some(self.unit_target_occupied_cells(&bearer)?),
                    kind,
                    controller: None,
                    exclude: None,
                },
                relation,
                Some(seat),
            );
            for helper in &helpers {
                descriptors.extend(targets.iter().map(|target| {
                    ActionDescriptor::ActivateArtifactDamage {
                        artifact_instance_id: artifact.card.instance_id.clone(),
                        helper: helper.clone(),
                        target: target.clone(),
                    }
                }));
            }
        }
        Ok(descriptors)
    }

    /// Offers each measured Artifact area activation whose discard cost the seat can still pay.
    ///
    /// The chosen location is targeted, not the units on it, so the offer does not depend on who
    /// stands there and never skips a Stealthed occupant.
    pub(super) fn artifact_discard_area_damage_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if !self.artifact_activation_window(seat) {
            return Ok(Vec::new());
        }
        let player = &self.position.players[seat_index(seat)];
        let discards: Vec<_> = [
            (DeckZone::Atlas, &player.hand_atlas),
            (DeckZone::Spellbook, &player.hand_spellbook),
        ]
        .into_iter()
        .flat_map(|(zone, hand)| {
            hand.iter()
                .map(move |card| (card.instance_id.clone(), zone))
        })
        .collect();
        if discards.is_empty() {
            return Ok(Vec::new());
        }
        let allies = self.seat_unit_targets(seat);
        let mut descriptors = Vec::new();
        for artifact in &self.position.artifacts {
            let Some((bearer, carried_at, helpers)) = self.artifact_tap_pair_helpers(
                artifact,
                seat,
                ArtifactEffect::TapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps,
                &allies,
            )?
            else {
                continue;
            };
            let target_locations = self.locations_within_measured_steps_from_cells(
                self.unit_target_occupied_cells(&bearer)?,
                carried_at.region,
                3,
            );
            for helper in &helpers {
                for (discard_card_instance_id, discard_zone) in &discards {
                    descriptors.extend(target_locations.iter().map(|target_location| {
                        ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                            artifact_instance_id: artifact.card.instance_id.clone(),
                            discard_card_instance_id: discard_card_instance_id.clone(),
                            discard_zone: *discard_zone,
                            helper: helper.clone(),
                            target_location: *target_location,
                        }
                    }));
                }
            }
        }
        Ok(descriptors)
    }

    /// Offers each Rolling Boulder push the seat can pay for right now.
    ///
    /// Any ready co-located unit may tap to roll the Boulder maximally in one cardinal direction.
    /// No bearer is required, and the pusher is excluded from path damage.
    pub(super) fn artifact_roll_damage_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if !self.artifact_activation_window(seat) {
            return Ok(Vec::new());
        }
        let pushers = self.seat_unit_targets(seat);
        let directions = [
            ProjectileDirection::East,
            ProjectileDirection::North,
            ProjectileDirection::South,
            ProjectileDirection::West,
        ];
        let mut descriptors = Vec::new();
        for artifact in &self.position.artifacts {
            if !self.artifact_source_active(artifact) || self.artifact_facts(artifact)?.effect
                != ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour
            {
                continue;
            }
            let origin = self.artifact_location(artifact)?;
            for pusher in &pushers {
                if !self.unit_target_is_ready(pusher)?
                    || !self.granted_unit_ability_available(pusher)?
                    || self.unit_target_region(pusher)? != origin.region
                    || !self
                        .unit_target_occupied_cells(pusher)?
                        .contains(&origin.cell)
                {
                    continue;
                }
                for direction in directions {
                    let path = self.maximal_roll_path(origin, direction);
                    descriptors.push(ActionDescriptor::ActivateArtifactRollDamage {
                        artifact_instance_id: artifact.card.instance_id.clone(),
                        direction,
                        path,
                        pusher: pusher.clone(),
                    });
                }
            }
        }
        Ok(descriptors)
    }

    /// Offers each carried sacrifice-to-steal activation whose bearer can still use the ability.
    pub(super) fn artifact_sacrifice_control_descriptors(
        &self,
        seat: Seat,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if !self.artifact_activation_window(seat) {
            return Ok(Vec::new());
        }
        let mut descriptors = Vec::new();
        for artifact in &self.position.artifacts {
            if !self.artifact_source_active(artifact) || self.artifact_facts(artifact)?.effect
                != ArtifactEffect::SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves
            {
                continue;
            }
            let Some(bearer) = artifact.bearer() else {
                continue;
            };
            if bearer.seat() != seat || !self.granted_unit_ability_available(bearer)? {
                continue;
            }
            for target in self.enemy_minions_sharing_unit_footprint(bearer, seat)? {
                descriptors.push(ActionDescriptor::ActivateArtifactSacrificeControl {
                    artifact_instance_id: artifact.card.instance_id.clone(),
                    target,
                });
            }
        }
        Ok(descriptors)
    }

    pub(super) fn granted_unit_ability_available(
        &self,
        bearer: &UnitTarget,
    ) -> Result<bool, GameError> {
        match bearer {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(true)
            }
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                // An ability an artifact grants survives Silence; Disable removes it.
                .map(|unit| !self.minion_is_disabled(unit))
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn enemy_minions_sharing_unit_footprint(
        &self,
        bearer: &UnitTarget,
        seat: Seat,
    ) -> Result<Vec<UnitTarget>, GameError> {
        let region = self.unit_target_region(bearer)?;
        let cells = self.unit_target_occupied_cells(bearer)?;
        let enemy = other_seat(seat);
        let mut targets = Vec::new();
        for unit in &self.position.units {
            if unit.controller != enemy || unit.region != region {
                continue;
            }
            if self.combatant_stealthed(
                UnitKind::Minion,
                unit.controller,
                &unit.card.instance_id,
            )? {
                continue;
            }
            if Self::unit_occupied_cells(unit)
                .iter()
                .any(|cell| cells.contains(cell))
            {
                targets.push(UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: unit.controller,
                });
            }
        }
        targets.sort_unstable_by(|left, right| left.instance_id().cmp(right.instance_id()));
        Ok(targets)
    }

    /// The maximal cardinal roll path from one location without revisiting a cell or leaving the
    /// starting region.
    pub(super) fn maximal_roll_path(
        &self,
        origin: Location,
        direction: ProjectileDirection,
    ) -> Vec<Location> {
        let mut path = vec![origin];
        let mut seen = BTreeSet::from([origin.cell]);
        loop {
            let location = *path.last().expect("roll path always starts at origin");
            let Some(next_cell) = Self::projectile_step(location.cell, direction) else {
                break;
            };
            if seen.contains(&next_cell)
                || !self.location_exists_in_region(next_cell, origin.region)
            {
                break;
            }
            path.push(Location {
                cell: next_cell,
                region: origin.region,
            });
            seen.insert(next_cell);
        }
        path
    }
}
