//! Projectiles, attacks, defence, interception and fights.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::ability::StaticAct;

/// A unit's part in an attack. Units in any other fight have neither.
#[derive(Clone, Copy)]
pub(super) enum FightRole {
    Attacker,
    Defender,
}

impl Game {
    pub(super) fn apply_ranged_projectile_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ShootProjectile {
            direction,
            hit,
            path,
            shooter_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let movement = self.position.pending_basic_movement.as_pending().cloned();
        if !self
            .ranged_projectile_descriptors(
                seat,
                shooter_instance_id,
                self.position.phase == Phase::Movement,
            )?
            .iter()
            .any(|candidate| candidate == &action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let kind = self.shooter_kind(seat, shooter_instance_id);
        let strike = hit
            .as_ref()
            .map(|_| self.combatant_strike_stats(kind, seat, shooter_instance_id))
            .transpose()?;
        if kind == UnitKind::Avatar {
            self.position.players[seat_index(seat)].avatar.tapped = true;
        } else {
            self.position
                .units
                .iter_mut()
                .find(|unit| {
                    unit.controller == seat && unit.card.instance_id == *shooter_instance_id
                })
                .ok_or(GameError::IllegalAction)?
                .tapped = true;
        }
        if let Some(pending) = self.position.pending_basic_movement.as_pending_mut() {
            pending.ranged_strike_used = true;
        }
        outcomes.push("projectile-shot", || {
            json!({
                "direction": direction,
                "hit": hit,
                "path": path,
                "seat": seat,
                "shooterInstanceId": shooter_instance_id,
            })
        });
        let Some(target) = hit else {
            self.record_unit_interaction(kind, seat, shooter_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        };
        let strike = strike.ok_or(GameError::IllegalAction)?;
        let return_phase = if movement.is_some() {
            Phase::Movement
        } else {
            Phase::Main
        };
        let target_kind = match target {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        if strike.additive_bonus > 0
            && self
                .nearby_unit_strike_sources(target_kind, target.seat(), target.instance_id())?
                .next()
                .is_some()
        {
            let continuation = RangedDamage {
                strike,
                target: target.clone(),
                shooter: shooter_instance_id.clone(),
                seat,
                return_phase,
                step_after: self.shooter_may_step_after_ranged_strike(shooter_instance_id),
            };
            self.begin_ranged_damage_order(continuation, outcomes)?;
        } else {
            let amount = self.nearby_unit_strike_amount(
                strike.amount,
                strike.additive_bonus,
                target_kind,
                target.seat(),
                target.instance_id(),
            )?;
            self.finish_ranged_damage(
                &strike,
                target,
                (seat, shooter_instance_id),
                return_phase,
                amount,
                outcomes,
            )?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn finish_ranged_damage(
        &mut self,
        strike: &StrikeStats,
        target: &UnitTarget,
        (seat, shooter_instance_id): (Seat, &IdentityHash),
        return_phase: Phase,
        amount: u16,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let kind = self.shooter_kind(seat, shooter_instance_id);
        let target_kind = match target {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        outcomes.push("strike-damage-allocated", || {
            json!({
                "amount": amount,
                "strikerInstanceId": shooter_instance_id,
                "targetInstanceId": target.instance_id(),
            })
        });
        let damage = self.apply_simple_damage(
            target_kind,
            target.seat(),
            target.instance_id(),
            amount,
            UnitDamageSource {
                card: strike.card,
                origin: DamageOrigin::RangedStrike,
                current_power: strike.current_power,
                lethal: strike.lethal,
            },
            outcomes,
        )?;
        if strike.heals_controller_for_strike_damage {
            self.heal_avatar(
                seat,
                u64::from(damage.dealt_by_source.first().copied().unwrap_or(0)),
                shooter_instance_id,
                outcomes,
            )?;
        }
        self.consume_strike_artifacts(strike, shooter_instance_id, outcomes)?;
        if strike.lance_count > 0 {
            self.break_lance(seat, shooter_instance_id, outcomes)?;
        }
        self.consume_next_strike_double(kind, seat, shooter_instance_id, outcomes)?;
        // A hit breaks Stealth after concurrent strike effects, before Deathrites.
        // Reversion and damage must feed the same death cohort.
        if self.mark_unit_interaction(kind, seat, shooter_instance_id)? {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": shooter_instance_id, "seat": seat }),
            );
            self.revert_matching_temporary_controls_without_settlement(
                outcomes,
                |effect, stealthed| {
                    effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
                },
            )?;
        }
        let mut dead_minions = Vec::new();
        if damage.lethal_damage_dealt {
            dead_minions.push(target.instance_id().clone());
        }
        let dead_minions = self
            .finish_damage_group(dead_minions, Vec::new(), outcomes)?
            .minions;
        if !dead_minions.is_empty() || damage.avatar_defeated {
            let target_seat = target.seat();
            self.begin_minion_deaths(
                &dead_minions,
                if damage.avatar_defeated {
                    std::slice::from_ref(&target_seat)
                } else {
                    &[]
                },
                if return_phase == Phase::Movement {
                    Phase::Movement
                } else {
                    Phase::Main
                },
                seat,
                outcomes,
            )?;
        }
        if self.position.pending_deathrites.is_none() {
            self.reconcile_projectile_continuations()?;
        }
        Ok(())
    }

    fn shooter_kind(&self, seat: Seat, instance_id: &IdentityHash) -> UnitKind {
        if self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id
            == *instance_id
        {
            UnitKind::Avatar
        } else {
            UnitKind::Minion
        }
    }

    pub(super) fn queue_ranged_step(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() {
            return Ok(());
        }
        let pending = PendingRangedStep {
            seat,
            source_instance_id: source_instance_id.clone(),
        };
        if !self
            .ranged_step_descriptors(&pending)?
            .iter()
            .any(|descriptor| {
                matches!(
                    descriptor,
                    ActionDescriptor::ResolveRangedStep {
                        choice: RangedStepChoice::Step,
                        ..
                    }
                )
            })
        {
            return Ok(());
        }
        self.position.pending_ranged_step = PendingField::Pending(pending);
        if let Some(deathrites) = self.position.pending_deathrites.as_mut() {
            deathrites.return_phase = Phase::RangedStep;
            deathrites.return_decision_seat = seat;
        } else {
            self.position.phase = Phase::RangedStep;
            self.position.decision_seat = seat;
        }
        Ok(())
    }

    pub(super) fn reconcile_projectile_continuations(&mut self) -> Result<(), GameError> {
        if self.position.terminal.is_some() {
            if !matches!(self.position.pending_basic_movement, PendingField::Absent) {
                self.position.pending_basic_movement = PendingField::Resolved;
            }
            self.position.pending_ranged_step = PendingField::Absent;
            self.position.pending_combat = None;
            self.position.phase = Phase::Terminal;
            return Ok(());
        }
        self.reconcile_pending_combat();
        self.reconcile_attack_window();
        if self.position.pending_ranged_step.is_pending() {
            let pending = self
                .position
                .pending_ranged_step
                .as_pending()
                .ok_or(GameError::IllegalAction)?;
            let source_exists = self.position.units.iter().any(|unit| {
                unit.controller == pending.seat
                    && unit.card.instance_id == pending.source_instance_id
            });
            if source_exists {
                self.position.phase = Phase::RangedStep;
                self.position.decision_seat = pending.seat;
            } else {
                self.position.pending_ranged_step = PendingField::Resolved;
                self.resume_after_ranged_step();
            }
            return Ok(());
        }
        if let Some(pending) = self.position.pending_basic_movement.as_pending().cloned() {
            let source_remains = self.position.units.iter().any(|unit| {
                unit.controller == pending.seat
                    && unit.card.instance_id == pending.source_instance_id
            });
            let combat_remains = pending.purpose == BasicMovementPurpose::MoveAndAttack
                || self.position.pending_combat.is_some();
            if source_remains && combat_remains {
                self.position.phase = Phase::Movement;
                self.position.decision_seat = pending.seat;
            } else {
                self.position.pending_basic_movement = PendingField::Resolved;
                if pending.purpose == BasicMovementPurpose::Defend
                    && self.position.pending_combat.is_some()
                {
                    self.position.phase = Phase::Defend;
                    self.position.decision_seat = pending.seat;
                } else {
                    self.position.phase = Phase::Main;
                    self.position.decision_seat = self.position.active_seat;
                }
            }
        }
        Ok(())
    }

    /// Closes a combat window whose attacker settlement removed before it could be answered.
    ///
    /// A mover that dies or is banished on arrival never reaches its target, so the turn returns
    /// to its main phase instead of waiting on a combatant that is no longer in the realm.
    pub(super) fn reconcile_attack_window(&mut self) {
        if self.position.terminal.is_some()
            || !matches!(
                self.position.phase,
                Phase::Attack | Phase::Defend | Phase::Intercept
            )
        {
            return;
        }
        self.reconcile_pending_combat();
        if self.position.pending_combat.is_none() {
            self.position.phase = Phase::Main;
            self.position.decision_seat = self.position.active_seat;
        }
    }

    pub(super) fn reconcile_pending_combat(&mut self) {
        let Some(mut pending) = self.position.pending_combat.take() else {
            return;
        };
        let attacker_exists = match pending.attacker_kind {
            UnitKind::Avatar => {
                self.position.players[seat_index(pending.attacking_seat)]
                    .avatar
                    .card
                    .instance_id
                    == pending.attacker_instance_id
            }
            UnitKind::Minion => self.position.units.iter().any(|unit| {
                unit.controller == pending.attacking_seat
                    && unit.card.instance_id == pending.attacker_instance_id
            }),
        };
        // Only a declaration needs its target. Once the fight has begun it tracks its own fighters,
        // and the survivors still strike when the target is gone or has changed sides.
        let fighting = !pending.combatants.is_empty();
        let target_exists = fighting
            || pending
                .original_target
                .as_ref()
                .is_none_or(|target| match target {
                    CombatTarget::Avatar { instance_id, seat } => {
                        self.position.players[seat_index(*seat)]
                            .avatar
                            .card
                            .instance_id
                            == *instance_id
                    }
                    CombatTarget::Minion { instance_id, seat } => {
                        self.position.units.iter().any(|unit| {
                            unit.controller == *seat && unit.card.instance_id == *instance_id
                        })
                    }
                    CombatTarget::Site { instance_id, seat } => {
                        self.position.sites.iter().any(|site| {
                            site.as_ref().is_some_and(|site| {
                                site.controller == *seat && site.card.instance_id == *instance_id
                            })
                        })
                    }
                });
        pending.defenders.retain(|target| match target {
            UnitTarget::Avatar { instance_id, seat } => {
                self.position.players[seat_index(*seat)]
                    .avatar
                    .card
                    .instance_id
                    == *instance_id
            }
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .any(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id),
        });
        // A defender that already joined still fights when what it defended is gone.
        if !attacker_exists || !target_exists && pending.defenders.is_empty() {
            return;
        }
        pending.target_removed |= !target_exists;
        self.position.pending_combat = Some(pending);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one shot reads in order: validation, hit, damage, Stealth, deaths"
    )]
    pub(super) fn apply_damage_projectile_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ShootDamageProjectile {
            direction,
            hit,
            path,
            shooter_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        if !self
            .damage_projectile_descriptors(action.seat, shooter_instance_id)?
            .iter()
            .any(|candidate| candidate == &action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let shooter_index = self
            .position
            .units
            .iter()
            .position(|unit| {
                unit.controller == action.seat && unit.card.instance_id == *shooter_instance_id
            })
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) =
            &self.rules.cards[usize::from(self.position.units[shooter_index].card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let amount = u16::from(
            facts
                .tap_to_shoot_projectile_damage
                .ok_or(GameError::IllegalAction)?,
        );
        let (_, damage_source) =
            self.combatant_damage_stats(UnitKind::Minion, action.seat, shooter_instance_id)?;
        self.position.units[shooter_index].tapped = true;
        outcomes.push("projectile-shot", || {
            json!({
                "direction": direction,
                "hit": hit,
                "path": path,
                "seat": action.seat,
                "shooterInstanceId": shooter_instance_id,
            })
        });
        let shooter = RealmReference::from_card(&self.position.units[shooter_index].card);
        let Some(target) = hit else {
            self.record_unit_interaction(
                UnitKind::Minion,
                action.seat,
                shooter_instance_id,
                outcomes,
            )?;
            self.position.state_version += 1;
            return Ok(());
        };
        let target_kind = match target {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        // Fixed projectile damage is not a strike; strike-only modifiers do not apply.
        outcomes.push("projectile-damage-allocated", || {
            json!({
                "amount": amount,
                "sourceInstanceId": shooter_instance_id,
                "targetInstanceId": target.instance_id(),
            })
        });
        let damage = self.apply_simple_damage(
            target_kind,
            target.seat(),
            target.instance_id(),
            amount,
            damage_source,
            outcomes,
        )?;
        // The damage ends the shooter's Stealth before any Deathrite, even when it is prevented.
        self.end_source_stealth(&shooter, outcomes)?;
        let casualties = self.finish_damage_group(
            damage
                .lethal_damage_dealt
                .then(|| target.instance_id().clone())
                .into_iter()
                .collect(),
            damage
                .avatar_defeated
                .then_some(target.seat())
                .into_iter()
                .collect(),
            outcomes,
        )?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_drag_projectile_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ShootDragProjectile {
            direction,
            fight_on_arrival,
            hit,
            path,
            shooter_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        if !self
            .drag_projectile_descriptors(action.seat, shooter_instance_id)?
            .iter()
            .any(|candidate| candidate == &action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let shooter_index = self
            .position
            .units
            .iter()
            .position(|unit| {
                unit.controller == action.seat && unit.card.instance_id == *shooter_instance_id
            })
            .ok_or(GameError::IllegalAction)?;
        self.position.units[shooter_index].tapped = true;
        outcomes.push("projectile-shot", || {
            json!({
                "direction": direction,
                "hit": hit,
                "path": path,
                "seat": action.seat,
                "shooterInstanceId": shooter_instance_id,
            })
        });
        self.record_unit_interaction(UnitKind::Minion, action.seat, shooter_instance_id, outcomes)?;
        let Some(target) = hit else {
            self.position.state_version += 1;
            return Ok(());
        };
        let continuation = DragProjectileContinuation {
            fight_on_arrival: *fight_on_arrival,
            path: self.hauled_path(target, path)?,
            path_index: 0,
            shooter: UnitTarget::Minion {
                instance_id: shooter_instance_id.clone(),
                seat: action.seat,
            },
            target: target.clone(),
        };
        self.continue_drag_projectile(&continuation, true, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Reverses the ray so the hauled unit walks its own footprint back to the shooter's cell.
    pub(super) fn hauled_path(
        &self,
        target: &UnitTarget,
        ray: &[Location],
    ) -> Result<Vec<Location>, GameError> {
        let contacted = ray.last().copied().ok_or(GameError::IllegalAction)?;
        let anchor = self.unit_target_location(target)?;
        ray.iter()
            .rev()
            .map(|location| {
                anchor
                    .cell
                    .translated(contacted.cell, location.cell)
                    .map(|cell| Location {
                        cell,
                        region: location.region,
                    })
                    .ok_or(GameError::IllegalAction)
            })
            .collect()
    }

    pub(super) fn continue_drag_projectile(
        &mut self,
        continuation: &DragProjectileContinuation,
        emit_zero_step: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() || !self.ally_remains(&continuation.target) {
            return Ok(());
        }
        if !self.position.waiting_entries.is_empty() && self.begin_waiting_entries(outcomes)? {
            return self.continue_resolution(
                ResolutionContinuation::DragProjectile(continuation.clone()),
                outcomes,
            );
        }
        if !self.ally_remains(&continuation.target) {
            return Ok(());
        }
        let mut path_index = continuation.path_index;
        if path_index + 1 < continuation.path.len() || emit_zero_step {
            path_index = self.haul_along_path(continuation, emit_zero_step, outcomes)?;
            if self.position.pending_deathrites.is_some() {
                if path_index + 1 < continuation.path.len() || continuation.fight_on_arrival {
                    let resumed = DragProjectileContinuation {
                        path_index,
                        ..continuation.clone()
                    };
                    if let Some(pending) = self.position.pending_deathrites.as_mut() {
                        pending.continuation =
                            Some(ResolutionContinuation::DragProjectile(resumed));
                    }
                }
                return Ok(());
            }
            if !self.position.waiting_entries.is_empty() {
                let resumed = DragProjectileContinuation {
                    path_index,
                    ..continuation.clone()
                };
                return self.continue_drag_projectile(&resumed, false, outcomes);
            }
        }
        let destination = continuation
            .path
            .last()
            .copied()
            .ok_or(GameError::IllegalAction)?;
        let arrived = self.ally_remains(&continuation.target)
            && self.unit_target_location(&continuation.target)? == destination;
        if !continuation.fight_on_arrival
            || !arrived
            || !self.ally_remains(&continuation.shooter)
            || self.position.terminal.is_some()
        {
            return Ok(());
        }
        self.refuse_waiting_entries()?;
        self.position.pending_combat = Some(PendingCombat {
            allocations: Vec::new(),
            attacker_instance_id: continuation.shooter.instance_id().clone(),
            attacker_kind: UnitKind::Minion,
            attacking_seat: continuation.shooter.seat(),
            cell: destination.cell,
            combatants: Vec::new(),
            defenders: Vec::new(),
            origin: FightOrigin::Effect,
            original_target: Some(match &continuation.target {
                UnitTarget::Avatar { instance_id, seat } => CombatTarget::Avatar {
                    instance_id: instance_id.clone(),
                    seat: *seat,
                },
                UnitTarget::Minion { instance_id, seat } => CombatTarget::Minion {
                    instance_id: instance_id.clone(),
                    seat: *seat,
                },
            }),
            region: destination.region,
            struck_first: Vec::new(),
            target_removed: false,
        });
        self.begin_fight(vec![continuation.target.clone()], outcomes)
    }

    /// Walks the hauled unit one location at a time, settling after each step so a mid-path death
    /// interrupts the haul exactly where it happened.
    pub(super) fn haul_along_path(
        &mut self,
        continuation: &DragProjectileContinuation,
        emit_zero_step: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<usize, GameError> {
        let start = continuation
            .path
            .get(continuation.path_index)
            .copied()
            .ok_or(GameError::IllegalAction)?;
        if self.unit_target_location(&continuation.target)? != start {
            return Ok(continuation.path_index);
        }
        let segment_start = outcomes.len();
        let mut path_index = continuation.path_index;
        let mut walked = vec![start];
        while let Some(next) = continuation.path.get(path_index + 1).copied() {
            let from = continuation.path[path_index];
            if self.unit_target_location(&continuation.target)? != from
                || !self.haul_entry_allowed(&continuation.target, from, next)?
                || self.forced_move_barred(
                    &continuation.target,
                    next.cell,
                    continuation.shooter.instance_id(),
                )
            {
                break;
            }
            self.move_unit_target_to(&continuation.target, next, outcomes)?;
            path_index += 1;
            walked.push(next);
            self.settle_region_occupancy(outcomes)?;
            self.settle_nearby_enemy_stealth(outcomes)?;
            self.settle_static_power_deaths(outcomes)?;
            if self.position.pending_deathrites.is_some()
                || !self.ally_remains(&continuation.target)
                || !self.position.waiting_entries.is_empty()
                || self.position.terminal.is_some()
            {
                break;
            }
        }
        if walked.len() > 1 || emit_zero_step {
            let from = walked[0];
            let to = *walked.last().expect("hauled path starts nonempty");
            let steps = walked.len() - 1;
            let seat = continuation.shooter.seat();
            let source_instance_id = continuation.shooter.instance_id().clone();
            let target_instance_id = continuation.target.instance_id().clone();
            outcomes.insert(segment_start, "unit-dragged", || {
                json!({
                    "from": from,
                    "path": walked,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                    "steps": steps,
                    "targetInstanceId": target_instance_id,
                    "to": to,
                })
            });
        }
        Ok(path_index)
    }

    pub(super) fn haul_entry_allowed(
        &self,
        target: &UnitTarget,
        from: Location,
        next: Location,
    ) -> Result<bool, GameError> {
        if next.region != Region::Surface
            || from.region != Region::Surface
            || self.minion_holds_fast(target.instance_id())
        {
            return Ok(false);
        }
        let anchor = self.unit_target_location(target)?;
        let footprint = match target {
            UnitTarget::Avatar { .. } => None,
            UnitTarget::Minion { instance_id, seat } => {
                self.position
                    .units
                    .iter()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?
                    .occupied_cells
            }
        };
        let profile = self.haul_movement_profile(target)?;
        let occupied = footprint.map_or_else(|| vec![anchor.cell], Vec::from);
        let entered = match footprint {
            None => vec![next.cell],
            Some(area) => {
                match Self::translate_footprint(area, anchor.cell, next.cell, profile.joined_edges)
                {
                    None => return Ok(false),
                    Some(area) => Vec::from(area),
                }
            }
        };
        Ok(entered.into_iter().all(|cell| {
            self.surface_location_exists(cell)
                && (occupied.contains(&cell)
                    || self.unit_entry_allowed(
                        from,
                        Location {
                            cell,
                            region: Region::Surface,
                        },
                        profile,
                    ))
        }))
    }

    pub(super) fn haul_movement_profile(
        &self,
        target: &UnitTarget,
    ) -> Result<MovementProfile, GameError> {
        let (airborne, joined_edges, moving_minion, power) = match target {
            UnitTarget::Avatar { seat, .. } => (
                false,
                JoinedEdges::default(),
                false,
                self.avatar_entry_power(*seat),
            ),
            UnitTarget::Minion { instance_id, seat } => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                (
                    self.minion_has_airborne(unit, facts),
                    if self.minion_abilities_lost(unit) {
                        JoinedEdges::default()
                    } else {
                        self.edges_joined_by(facts)
                    },
                    true,
                    self.minion_entry_power(unit)?,
                )
            }
        };
        Ok(MovementProfile {
            airborne,
            cause: MovementCause::CardEffect,
            joined_edges,
            maximum_cost: None,
            moving_minion,
            occupied_cells: None,
            power,
            regions: RegionAbilities::default(),
            restriction: None,
            seat: target.seat(),
        })
    }

    pub(super) fn apply_decline_attack_action(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Attack || pending.attacking_seat != seat {
            return Err(GameError::IllegalAction);
        }
        let intercept_window_opened = !self.interceptor_candidates()?.is_empty();
        let attacker_instance_id = pending.attacker_instance_id.clone();
        if intercept_window_opened {
            self.position.phase = Phase::Intercept;
            self.position.decision_seat = other_seat(seat);
        } else {
            self.position.pending_combat = None;
            self.position.phase = Phase::Main;
            self.position.decision_seat = seat;
        }
        self.position.state_version += 1;
        outcomes.push("attack-declined", || {
            json!({
                "interceptWindowOpened": intercept_window_opened,
                "seat": seat,
                "unitInstanceId": attacker_instance_id,
            })
        });
        Ok(())
    }

    pub(super) fn minion_occupies(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
        location: Location,
    ) -> bool {
        self.position.units.iter().any(|unit| {
            unit.controller == seat
                && unit.card.instance_id == *instance_id
                && unit.location == location.cell
                && unit.region == location.region
        })
    }

    pub(super) fn minion_covers(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
        location: Location,
    ) -> bool {
        self.position.units.iter().any(|unit| {
            unit.controller == seat
                && unit.card.instance_id == *instance_id
                && unit.region == location.region
                && Self::unit_occupies_cell(unit, location.cell)
        })
    }

    /// Walks a declared minion one cell at a time, settling region occupancy after every step.
    ///
    /// Derived power deaths stay on interior steps so an aura the defender carries away kills
    /// its allies where it left them, while the arrival step still joins combat first. A Waterbound
    /// that enters the void is banished on that cell, so later path cells are never occupied.
    pub(super) fn walk_declared_defend_path(
        &mut self,
        seat: Seat,
        path: &[Location],
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<usize, GameError> {
        self.position
            .units
            .iter_mut()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
            .ok_or(GameError::IllegalAction)?
            .tapped = true;
        let mut reached = 0;
        while let Some(next) = path.get(reached + 1).copied() {
            if !self
                .position
                .units
                .iter()
                .any(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
            {
                break;
            }
            self.move_minion_to(unit_instance_id, next, None, outcomes)?;
            reached += 1;
            self.settle_region_occupancy(outcomes)?;
            if self.position.pending_deathrites.is_some() || self.position.terminal.is_some() {
                break;
            }
            if !self
                .position
                .units
                .iter()
                .any(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
            {
                break;
            }
            self.settle_nearby_enemy_stealth(outcomes)?;
            if reached + 1 >= path.len() || !self.position.waiting_entries.is_empty() {
                break;
            }
            self.settle_static_power_deaths(outcomes)?;
            if self.position.pending_deathrites.is_some() || self.position.terminal.is_some() {
                break;
            }
        }
        Ok(reached)
    }

    /// Leaves a walk open after `reached` steps, so that its controller continues it from there.
    #[expect(clippy::too_many_arguments, reason = "names one interrupted walk")]
    fn pause_walk(
        &mut self,
        seat: Seat,
        path: &[Location],
        reached: usize,
        unit_instance_id: &IdentityHash,
        purpose: BasicMovementPurpose,
        event_index: usize,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        self.position.pending_basic_movement = PendingField::Pending(PendingBasicMovement {
            path: path.to_vec(),
            path_index: reached,
            purpose,
            ranged_strike_used: false,
            seat,
            source_instance_id: unit_instance_id.clone(),
        });
        if let Some(pending) = self.position.pending_deathrites.as_mut() {
            pending.return_decision_seat = seat;
            pending.return_phase = Phase::Movement;
        } else {
            self.position.phase = Phase::Movement;
            self.position.decision_seat = seat;
        }
        self.position.state_version += 1;
        outcomes.insert(event_index, "basic-movement-started", || {
            json!({
                "from": path[0],
                "path": path,
                "purpose": purpose.as_str(),
                "seat": seat,
                "sourceInstanceId": unit_instance_id,
                "to": path[path.len() - 1],
            })
        });
    }

    /// Pauses a walk whose last step owes an entry trigger. The trigger itself goes when the
    /// action settles, before the next step and before any attack or defence opens.
    #[expect(clippy::too_many_arguments, reason = "names one interrupted walk")]
    pub(super) fn pause_walk_for_entries(
        &mut self,
        seat: Seat,
        path: &[Location],
        reached: usize,
        unit_instance_id: &IdentityHash,
        purpose: BasicMovementPurpose,
        event_index: usize,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        if reached + 1 >= path.len() {
            self.release_fire_trails()?;
        }
        let owed =
            !self.position.waiting_entries.is_empty()
                && self.position.terminal.is_none()
                && self.position.units.iter().any(|unit| {
                    unit.controller == seat && unit.card.instance_id == *unit_instance_id
                });
        if owed {
            self.pause_walk(
                seat,
                path,
                reached,
                unit_instance_id,
                purpose,
                event_index,
                outcomes,
            );
        }
        Ok(owed)
    }

    pub(super) fn begin_basic_movement(
        &mut self,
        seat: Seat,
        path: &[Location],
        unit_instance_id: &IdentityHash,
        purpose: BasicMovementPurpose,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if path
            .first()
            .is_none_or(|from| from.cell != unit.location || from.region != unit.region)
        {
            return Err(GameError::IllegalAction);
        }
        unit.tapped = true;
        self.position.pending_basic_movement = PendingField::Pending(PendingBasicMovement {
            path: path.to_vec(),
            path_index: 0,
            purpose,
            ranged_strike_used: false,
            seat,
            source_instance_id: unit_instance_id.clone(),
        });
        self.position.phase = Phase::Movement;
        self.position.decision_seat = seat;
        self.position.state_version += 1;
        outcomes.push("basic-movement-started", || {
            json!({
                "from": path[0],
                "path": path,
                "purpose": purpose.as_str(),
                "seat": seat,
                "sourceInstanceId": unit_instance_id,
                "to": path[path.len() - 1],
            })
        });
        Ok(())
    }

    pub(super) fn apply_continue_basic_movement(
        &mut self,
        seat: Seat,
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_basic_movement
            .as_pending()
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Movement
            || pending.seat != seat
            || pending.source_instance_id != *unit_instance_id
        {
            return Err(GameError::IllegalAction);
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let from = Location {
            cell: unit.location,
            region: unit.region,
        };
        // A step keeps its start. Once something else has moved the unit, none of the rest fit.
        let next = pending.path.get(pending.path_index + 1).copied();
        let Some(next) = next.filter(|_| pending.path.get(pending.path_index) == Some(&from))
        else {
            return self.finish_basic_movement(&pending, outcomes);
        };
        self.move_minion_to(unit_instance_id, next, None, outcomes)?;
        self.position
            .pending_basic_movement
            .as_pending_mut()
            .ok_or(GameError::IllegalAction)?
            .path_index += 1;
        self.position.state_version += 1;
        outcomes.push("basic-movement-continued", || {
            json!({
                "from": from,
                "purpose": pending.purpose.as_str(),
                "seat": seat,
                "sourceInstanceId": unit_instance_id,
                "to": next,
            })
        });
        self.settle_nearby_enemy_stealth(outcomes)?;
        Ok(())
    }

    pub(super) fn finish_basic_movement(
        &mut self,
        pending: &PendingBasicMovement,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| {
                unit.controller == pending.seat
                    && unit.card.instance_id == pending.source_instance_id
            })
            .ok_or(GameError::IllegalAction)?;
        let from = *pending.path.first().ok_or(GameError::IllegalAction)?;
        let to = Location {
            cell: unit.location,
            region: unit.region,
        };
        let walked = pending
            .path
            .get(..=pending.path_index)
            .ok_or(GameError::IllegalAction)?;
        let displaced = walked.last() != Some(&to);
        self.position.pending_basic_movement = PendingField::Resolved;
        match pending.purpose {
            BasicMovementPurpose::MoveAndAttack => {
                if !displaced && walked.len() != pending.path.len() {
                    return Err(GameError::IllegalAction);
                }
                self.note_attack_start(from.cell);
                self.position.pending_combat = Some(PendingCombat {
                    allocations: Vec::new(),
                    attacker_instance_id: pending.source_instance_id.clone(),
                    attacker_kind: UnitKind::Minion,
                    attacking_seat: pending.seat,
                    cell: to.cell,
                    combatants: Vec::new(),
                    defenders: Vec::new(),
                    origin: FightOrigin::Attack,
                    original_target: None,
                    region: to.region,
                    struck_first: Vec::new(),
                    target_removed: false,
                });
                self.position.phase = Phase::Attack;
                outcomes.push("move-and-attack-activated", || {
                    json!({
                        "from": from,
                        "path": walked,
                        "seat": pending.seat,
                        "steps": walked.len() - 1,
                        "to": to,
                        "unitInstanceId": pending.source_instance_id,
                    })
                });
            }
            BasicMovementPurpose::Defend => {
                let combat = self
                    .position
                    .pending_combat
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                let arrived =
                    Self::unit_occupies_cell(unit, combat.cell) && unit.region == combat.region;
                if !arrived && !displaced {
                    return Err(GameError::IllegalAction);
                }
                if !arrived {
                    self.position.phase = Phase::Defend;
                    self.position.decision_seat = pending.seat;
                    self.position.state_version += 1;
                    outcomes.push("defender-moved", || {
                        json!({
                            "from": from,
                            "instanceId": pending.source_instance_id,
                            "path": walked,
                            "seat": pending.seat,
                            "steps": walked.len() - 1,
                            "to": to,
                        })
                    });
                    return Ok(());
                }
                let defender = UnitTarget::Minion {
                    instance_id: pending.source_instance_id.clone(),
                    seat: pending.seat,
                };
                let removes_site = self.position.pending_combat.as_ref().is_some_and(|combat| {
                    !combat.target_removed
                        && matches!(combat.original_target, Some(CombatTarget::Site { .. }))
                });
                let removed_target = removes_site.then(|| {
                    self.position
                        .pending_combat
                        .as_ref()
                        .and_then(|combat| combat.original_target.as_ref())
                        .map(|target| target.instance_id().clone())
                });
                let combat = self
                    .position
                    .pending_combat
                    .as_mut()
                    .ok_or(GameError::IllegalAction)?;
                combat.defenders.push(defender);
                combat.target_removed |= removes_site;
                self.position.phase = Phase::Defend;
                outcomes.push("defender-joined", || {
                    json!({
                        "from": from,
                        "instanceId": pending.source_instance_id,
                        "path": walked,
                        "seat": pending.seat,
                        "steps": walked.len() - 1,
                        "to": to,
                    })
                });
                if let Some(Some(instance_id)) = removed_target {
                    outcomes.push(
                        "original-target-removed",
                        || json!({ "instanceId": instance_id, "kind": "site" }),
                    );
                }
            }
        }
        self.position.decision_seat = pending.seat;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_resolve_ranged_step(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_ranged_step
            .as_pending()
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::RangedStep || pending.seat != action.seat {
            return Err(GameError::IllegalAction);
        }
        let legal = self
            .legal_actions()?
            .into_iter()
            .any(|candidate| candidate.descriptor == action.descriptor);
        if !legal {
            return Err(GameError::IllegalAction);
        }
        let ActionDescriptor::ResolveRangedStep {
            choice,
            from,
            path,
            to,
            unit_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        self.position.pending_ranged_step = PendingField::Resolved;
        self.resume_after_ranged_step();
        if *choice == RangedStepChoice::Decline {
            self.position.state_version += 1;
            return Ok(());
        }
        let (Some(from), Some(path), Some(to)) = (from, path, to) else {
            return Err(GameError::IllegalAction);
        };
        if !self.position.units.iter().any(|unit| {
            unit.controller == action.seat && unit.card.instance_id == *unit_instance_id
        }) {
            return Err(GameError::IllegalAction);
        }
        self.move_minion_to(unit_instance_id, *to, None, outcomes)?;
        self.position.state_version += 1;
        outcomes.push("unit-stepped", || {
            json!({
                "from": from,
                "instanceId": unit_instance_id,
                "seat": action.seat,
                "sourceInstanceId": unit_instance_id,
                "steps": path.len() - 1,
                "to": to,
            })
        });
        self.settle_nearby_enemy_stealth(outcomes)?;
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one closed Defend transaction keeps validation, movement, and response state atomic"
    )]
    pub(super) fn apply_defend_action(
        &mut self,
        seat: Seat,
        from: Location,
        path: &[Location],
        to: Location,
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Defend || path.is_empty() || path.first() != Some(&from) {
            return Err(GameError::IllegalAction);
        }
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let pending_cell = pending.cell;
        if to
            != (Location {
                cell: pending_cell,
                region: pending.region,
            })
        {
            return Err(GameError::IllegalAction);
        }
        let final_anchor = *path.last().ok_or(GameError::IllegalAction)?;
        let (kind, _, start, profile) = self
            .defender_candidates()?
            .into_iter()
            .find(|(_, candidate, _, _)| candidate == unit_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if start != from.cell
            || !self.route_is_allowed(unit_instance_id, from, profile, path)
            || !(self.minion_rings_realm(unit_instance_id)
                && Cell::OUTER_SQUARES.contains(&pending_cell))
                && profile
                    .occupied_cells
                    .map_or(final_anchor.cell != pending_cell, |area| {
                        Self::translate_footprint(
                            area,
                            start,
                            final_anchor.cell,
                            profile.joined_edges,
                        )
                        .is_none_or(|cells| !cells.contains(&pending_cell))
                    })
        {
            return Err(GameError::IllegalAction);
        }
        let incremental = kind == UnitKind::Minion
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *unit_instance_id)
                .is_some_and(|unit| {
                    matches!(
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                        CardFacts::Minion(facts)
                            if facts.may_ranged_strike_once_during_basic_movement
                    )
                });
        if incremental {
            return self.begin_basic_movement(
                seat,
                path,
                unit_instance_id,
                BasicMovementPurpose::Defend,
                outcomes,
            );
        }
        let joined_start = outcomes.len();
        match kind {
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                avatar.location = final_anchor.cell;
                avatar.tapped = true;
                self.record_avatar_trail(seat, path);
                self.record_avatar_entry(seat, path)?;
            }
            UnitKind::Minion => {
                let reached =
                    self.walk_declared_defend_path(seat, path, unit_instance_id, outcomes)?;
                let still_present = self.position.units.iter().any(|unit| {
                    unit.controller == seat && unit.card.instance_id == *unit_instance_id
                });
                // An interrupted living defender owes the rest of its path, so the combat it was
                // joining cannot be restored until that movement finishes.
                if reached + 1 < path.len() && still_present {
                    self.pause_walk(
                        seat,
                        path,
                        reached,
                        unit_instance_id,
                        BasicMovementPurpose::Defend,
                        joined_start,
                        outcomes,
                    );
                    return Ok(());
                }
                if self.pause_walk_for_entries(
                    seat,
                    path,
                    reached,
                    unit_instance_id,
                    BasicMovementPurpose::Defend,
                    joined_start,
                    outcomes,
                )? {
                    return Ok(());
                }
                if !self.minion_covers(seat, unit_instance_id, to) {
                    let reported = &path[..=reached];
                    let reported_to = *reported.last().ok_or(GameError::IllegalAction)?;
                    outcomes.insert(joined_start, "defender-moved", || {
                        json!({
                            "from": from,
                            "instanceId": unit_instance_id,
                            "path": reported,
                            "seat": seat,
                            "steps": reached,
                            "to": reported_to,
                        })
                    });
                    self.position.state_version += 1;
                    return Ok(());
                }
            }
        }
        outcomes.insert(joined_start, "defender-joined", || {
            json!({
                "from": from,
                "instanceId": unit_instance_id,
                "path": path,
                "seat": seat,
                "steps": path.len() - 1,
                "to": final_anchor,
            })
        });
        let defender = match kind {
            UnitKind::Avatar => UnitTarget::Avatar {
                instance_id: unit_instance_id.clone(),
                seat,
            },
            UnitKind::Minion => UnitTarget::Minion {
                instance_id: unit_instance_id.clone(),
                seat,
            },
        };
        let removes_site = self
            .position
            .pending_combat
            .as_ref()
            .is_some_and(|pending| {
                !pending.target_removed
                    && matches!(pending.original_target, Some(CombatTarget::Site { .. }))
            });
        let removed_target = removes_site
            .then(|| {
                self.position
                    .pending_combat
                    .as_ref()
                    .and_then(|pending| pending.original_target.as_ref())
                    .map(|target| target.instance_id().clone())
            })
            .flatten();
        let pending = self
            .position
            .pending_combat
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        pending.defenders.push(defender);
        pending.target_removed |= removes_site;
        self.position.state_version += 1;
        if let Some(instance_id) = removed_target {
            outcomes.push(
                "original-target-removed",
                || json!({ "instanceId": instance_id, "kind": "site" }),
            );
        }
        Ok(())
    }

    pub(super) fn apply_allocate_strike_action(
        &mut self,
        seat: Seat,
        amount: u64,
        target_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let amount = u16::try_from(amount).map_err(|_| GameError::IllegalAction)?;
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Allocate || seat != pending.attacking_seat {
            return Err(GameError::IllegalAction);
        }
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
        let final_allocation = pending.allocations.len() + 1 == pending.combatants.len();
        if target.instance_id() != target_instance_id
            || amount > remaining
            || final_allocation && amount != remaining
        {
            return Err(GameError::IllegalAction);
        }
        let attacker_instance_id = pending.attacker_instance_id.clone();
        self.position
            .pending_combat
            .as_mut()
            .ok_or(GameError::IllegalAction)?
            .allocations
            .push(StrikeAllocation {
                amount,
                target_instance_id: target_instance_id.clone(),
            });
        self.position.state_version += 1;
        outcomes.push("strike-damage-allocated", || {
            json!({
                "amount": amount,
                "strikerInstanceId": attacker_instance_id,
                "targetInstanceId": target_instance_id,
            })
        });
        if final_allocation {
            self.resolve_pending_fight(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn apply_intercept_action(
        &mut self,
        seat: Seat,
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Intercept {
            return Err(GameError::IllegalAction);
        }
        let target = self
            .interceptor_candidates()?
            .into_iter()
            .find(|target| target.instance_id() == unit_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let cell = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?
            .cell;
        match &target {
            UnitTarget::Avatar { .. } => {
                self.position.players[seat_index(seat)].avatar.tapped = true;
            }
            UnitTarget::Minion { .. } => {
                self.position
                    .units
                    .iter_mut()
                    .find(|unit| {
                        unit.controller == seat && unit.card.instance_id == *unit_instance_id
                    })
                    .ok_or(GameError::IllegalAction)?
                    .tapped = true;
            }
        }
        self.position
            .pending_combat
            .as_mut()
            .ok_or(GameError::IllegalAction)?
            .defenders
            .push(target);
        self.position.state_version += 1;
        outcomes.push("interceptor-joined", || {
            json!({
                "cell": cell,
                "instanceId": unit_instance_id,
                "seat": seat,
            })
        });
        Ok(())
    }

    pub(super) fn apply_close_intercept_action(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Intercept || seat != other_seat(pending.attacking_seat) {
            return Err(GameError::IllegalAction);
        }
        let interceptor_count = pending.defenders.len();
        let defenders = pending.defenders.clone();
        outcomes.push(
            "intercept-window-closed",
            || json!({ "interceptorCount": interceptor_count }),
        );
        if defenders.is_empty() {
            let attacking_seat = pending.attacking_seat;
            self.position.pending_combat = None;
            self.position.phase = Phase::Main;
            self.position.decision_seat = attacking_seat;
        } else {
            self.position
                .pending_combat
                .as_mut()
                .ok_or(GameError::IllegalAction)?
                .origin = FightOrigin::Intercept;
            self.begin_fight(defenders, outcomes)?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_declare_attack_action(
        &mut self,
        seat: Seat,
        target: &CombatTarget,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::Attack
            || pending.attacking_seat != seat
            || !self.attack_targets()?.contains(target)
        {
            return Err(GameError::IllegalAction);
        }
        let attacker_instance_id = pending.attacker_instance_id.clone();
        let attacker_kind = pending.attacker_kind;
        let attacking_seat = pending.attacking_seat;
        let attacker_stealthed =
            self.combatant_stealthed(attacker_kind, attacking_seat, &attacker_instance_id)?;
        let undefended_here = self.claim_undefended_attack();
        let undefendable = undefended_here
            || match target {
                CombatTarget::Site { .. } => false,
                CombatTarget::Avatar { instance_id, seat }
                | CombatTarget::Minion { instance_id, seat } => {
                    let kind = if matches!(target, CombatTarget::Avatar { .. }) {
                        UnitKind::Avatar
                    } else {
                        UnitKind::Minion
                    };
                    kind == UnitKind::Avatar && self.avatar_is_trapped(*seat)
                        || self.combatant_cannot(kind, *seat, instance_id, StaticAct::BeDefended)?
                        || self.combatant_cannot(
                            attacker_kind,
                            attacking_seat,
                            &attacker_instance_id,
                            StaticAct::TargetsBeDefended,
                        )?
                }
            };
        let attacker_cells =
            self.combatant_occupied_cells(attacker_kind, attacking_seat, &attacker_instance_id)?;
        let cell = match target {
            CombatTarget::Site { instance_id, .. } => Cell::ALL.into_iter().find(|cell| {
                attacker_cells.contains(cell)
                    && self.position.sites[cell.index()]
                        .as_ref()
                        .is_some_and(|site| site.card.instance_id == *instance_id)
            }),
            CombatTarget::Avatar { instance_id, seat }
            | CombatTarget::Minion { instance_id, seat } => self
                .combatant_occupied_cells(
                    if matches!(target, CombatTarget::Avatar { .. }) {
                        UnitKind::Avatar
                    } else {
                        UnitKind::Minion
                    },
                    *seat,
                    instance_id,
                )?
                .iter()
                .copied()
                .filter(|cell| attacker_cells.contains(cell))
                .min(),
        }
        .ok_or(GameError::IllegalAction)?;
        let pending = self
            .position
            .pending_combat
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        pending.cell = cell;
        pending.original_target = Some(target.clone());
        outcomes.push("attack-declared", || {
            json!({
                "attackerInstanceId": attacker_instance_id,
                "cell": cell,
                "seat": seat,
                "target": target,
            })
        });
        if attacker_stealthed || undefendable {
            match target {
                CombatTarget::Avatar { instance_id, seat } => self.begin_fight(
                    vec![UnitTarget::Avatar {
                        instance_id: instance_id.clone(),
                        seat: *seat,
                    }],
                    outcomes,
                )?,
                CombatTarget::Minion { instance_id, seat } => self.begin_fight(
                    vec![UnitTarget::Minion {
                        instance_id: instance_id.clone(),
                        seat: *seat,
                    }],
                    outcomes,
                )?,
                CombatTarget::Site { .. } => self.resolve_undefended_site_strike(outcomes)?,
            }
        } else {
            self.position.decision_seat = target.seat();
            self.position.phase = Phase::Defend;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_close_defend_action(
        &mut self,
        seat: Seat,
        original_target_participates: bool,
        outcomes: &mut OutcomeLog<'_>,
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
        let gone = pending.target_removed || matches!(target, CombatTarget::Site { .. });
        let participation_is_legal = if gone {
            !original_target_participates
        } else if pending.defenders.is_empty() {
            original_target_participates
        } else {
            true
        };
        if self.position.phase != Phase::Defend || seat != target.seat() || !participation_is_legal
        {
            return Err(GameError::IllegalAction);
        }
        let lone = match pending.defenders.as_slice() {
            [defender] if !original_target_participates => self
                .combatant_cannot(
                    unit_target_kind(defender),
                    defender.seat(),
                    defender.instance_id(),
                    StaticAct::DefendAlone,
                )?
                .then(|| defender.instance_id().clone()),
            _ => None,
        };
        let target = target.clone();
        // One that can't defend alone is taken out of the fight, and the attack stands.
        let site = matches!(target, CombatTarget::Site { .. });
        if lone.is_some() && pending.target_removed && !site {
            return Err(GameError::UnsupportedMechanic(
                "a lone defender that cannot defend alone after the target left".to_owned(),
            ));
        }
        let original_target_participates = original_target_participates || lone.is_some() && !gone;
        if let Some(instance_id) = lone {
            let pending = self
                .position
                .pending_combat
                .as_mut()
                .ok_or(GameError::IllegalAction)?;
            pending.defenders.clear();
            pending.target_removed = false;
            outcomes.push("defender-removed", || json!({ "instanceId": instance_id }));
        }
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let defender_count = pending.defenders.len();
        outcomes.push("defend-window-closed", || {
            json!({
                "defenderCount": defender_count,
                "originalTargetParticipates": original_target_participates,
            })
        });
        match &target {
            CombatTarget::Site { .. } if defender_count == 0 => {
                self.resolve_undefended_site_strike(outcomes)?;
            }
            CombatTarget::Site { .. } => {
                let combatants = self
                    .position
                    .pending_combat
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?
                    .defenders
                    .clone();
                self.begin_fight(combatants, outcomes)?;
            }
            CombatTarget::Avatar { instance_id, seat }
            | CombatTarget::Minion { instance_id, seat } => {
                if !original_target_participates {
                    outcomes.push(
                        "original-target-removed",
                        || json!({ "instanceId": instance_id, "kind": target.kind() }),
                    );
                }
                let mut combatants = self
                    .position
                    .pending_combat
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?
                    .defenders
                    .clone();
                if original_target_participates {
                    combatants.push(match target {
                        CombatTarget::Avatar { .. } => UnitTarget::Avatar {
                            instance_id: instance_id.clone(),
                            seat: *seat,
                        },
                        CombatTarget::Minion { .. } => UnitTarget::Minion {
                            instance_id: instance_id.clone(),
                            seat: *seat,
                        },
                        CombatTarget::Site { .. } => unreachable!(),
                    });
                }
                self.position
                    .pending_combat
                    .as_mut()
                    .ok_or(GameError::IllegalAction)?
                    .target_removed = !original_target_participates;
                self.begin_fight(combatants, outcomes)?;
            }
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn resolve_undefended_site_strike(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let CombatTarget::Site {
            instance_id: site_instance_id,
            seat: target_seat,
        } = pending
            .original_target
            .as_ref()
            .ok_or(GameError::IllegalAction)?
        else {
            return Err(GameError::IllegalAction);
        };
        let attacker_id = pending.attacker_instance_id.clone();
        let attacker_kind = pending.attacker_kind;
        let attacking_seat = pending.attacking_seat;
        let cell = pending.cell;
        let site_instance_id = site_instance_id.clone();
        let target_seat = *target_seat;
        let site = self.position.sites[cell.index()]
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if site.card.instance_id != site_instance_id || site.controller != target_seat {
            return Err(GameError::IllegalAction);
        }
        // An attacker disabled since it attacked strikes nothing, as in any other fight.
        if !self.combatant_can_strike(attacker_kind, &attacker_id) {
            self.position.pending_combat = None;
            self.position.phase = Phase::Main;
            self.position.decision_seat = self.position.active_seat;
            return Ok(());
        }
        let (attack, _) =
            self.combatant_damage_stats(attacker_kind, attacking_seat, &attacker_id)?;
        let attack = attack.saturating_add(self.site_attack_bonus(&attacker_id, attacking_seat));
        let lost_stealth =
            self.mark_unit_interaction(attacker_kind, attacking_seat, &attacker_id)?;

        self.position.pending_combat = None;
        self.position.phase = Phase::Main;
        self.position.decision_seat = self.position.active_seat;
        self.hit_site(
            &attacker_id,
            attack,
            (cell, &site_instance_id, target_seat),
            outcomes,
        )?;
        if lost_stealth {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": attacker_id, "seat": attacking_seat }),
            );
            self.revert_stealth_bound_controls(outcomes)?;
        }
        Ok(())
    }

    /// One unit strikes the site it is at outside a fight, and the site's controller loses life.
    /// The attacker's Stealth ends, and the caller settles what follows.
    pub(super) fn strike_site_at(
        &mut self,
        (attacker_id, kind, seat): &(IdentityHash, UnitKind, Seat),
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let site = self.position.sites[cell.index()]
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let (site_id, target_seat) = (site.card.instance_id.clone(), site.controller);
        let (attack, _) = self.combatant_damage_stats(*kind, *seat, attacker_id)?;
        self.hit_site(attacker_id, attack, (cell, &site_id, target_seat), outcomes)?;
        if self.mark_unit_interaction(*kind, *seat, attacker_id)? {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": attacker_id, "seat": seat }),
            );
            self.revert_stealth_bound_controls(outcomes)?;
        }
        Ok(())
    }

    /// An ability deals damage to the site on `cell`; nothing if there is none.
    pub(super) fn damage_site(
        &mut self,
        source: &IdentityHash,
        amount: u16,
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(site) = &self.position.sites[cell.index()] else {
            return Ok(());
        };
        let (site_id, seat) = (site.card.instance_id.clone(), site.controller);
        outcomes.push("site-damage-allocated", || {
            json!({"amount": amount, "cell": cell, "siteInstanceId": site_id,
                "sourceInstanceId": source})
        });
        self.hit_site(source, amount, (cell, &site_id, seat), outcomes)
    }

    /// A strike lands on a site: its Ward takes it, or its controller loses that much life.
    fn hit_site(
        &mut self,
        attacker_id: &IdentityHash,
        attack: u16,
        (cell, site_id, target_seat): (Cell, &IdentityHash, Seat),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        // Ward takes the whole strike: the site is not damaged and its controller loses no life.
        // A strike for nothing leaves it no damage to stop, and attacking is not targeting.
        let warded = attack > 0 && self.consume_site_ward(cell, site_id, outcomes)?;
        let attack = if warded { 0 } else { attack };
        if attack > 0 && self.position.players[seat_index(target_seat)].avatar.life > 0 {
            self.note_life_lost(target_seat);
        }
        let avatar = &mut self.position.players[seat_index(target_seat)].avatar;
        let old_life = avatar.life;
        avatar.life = avatar.life.saturating_sub(attack);
        let lost = old_life - avatar.life;
        let reached_deaths_door = old_life > 0 && avatar.life == 0;
        if reached_deaths_door {
            avatar.death_door_turn = Some(self.position.turn_number);
        }
        let life = avatar.life;
        outcomes.push("undefended-site-struck", || {
            json!({
                "amount": attack,
                "attackerInstanceId": attacker_id,
                "cell": cell,
                "siteInstanceId": site_id,
            })
        });
        if lost > 0 {
            outcomes.push(
                "avatar-life-lost",
                || json!({ "amount": lost, "life": life, "seat": target_seat }),
            );
        }
        if reached_deaths_door {
            let turn_number = self.position.turn_number;
            outcomes.push(
                "avatar-reached-deaths-door",
                || json!({ "seat": target_seat, "turnNumber": turn_number }),
            );
        }
        Ok(())
    }

    pub(super) fn combatant_damage_stats(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<(u16, UnitDamageSource), GameError> {
        match kind {
            UnitKind::Avatar => {
                let avatar = &self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                let (attack, defense) = self.avatar_current_stats(seat)?;
                Ok((
                    attack,
                    UnitDamageSource {
                        card: avatar.card.card_id,
                        origin: DamageOrigin::Other,
                        current_power: attack.midpoint(defense),
                        lethal: self.carried_lethal(UnitKind::Avatar, seat, instance_id)?,
                    },
                ))
            }
            UnitKind::Minion => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
                    .ok_or(GameError::IllegalAction)?;
                self.minion_damage_stats(unit)
            }
        }
    }

    /// Strike damage uses attack; an effect asking for generic power uses the rounded-down
    /// average of current attack and defense, including modifiers, without overflowing the sum.
    pub(super) fn minion_damage_stats(
        &self,
        unit: &UnitPosition,
    ) -> Result<(u16, UnitDamageSource), GameError> {
        let (attack, defense, lethal) = self.minion_current_stats(unit)?;
        Ok((
            attack,
            UnitDamageSource {
                card: unit.card.card_id,
                origin: DamageOrigin::Other,
                current_power: attack.midpoint(defense),
                lethal,
            },
        ))
    }

    pub(super) fn combatant_strike_stats(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<StrikeStats, GameError> {
        self.combatant_strike_stats_with(kind, seat, instance_id, None)
    }

    /// The same, with `instead` in place of its power when something says so.
    pub(super) fn combatant_strike_stats_with(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        instead: Option<u16>,
    ) -> Result<StrikeStats, GameError> {
        let (power, damage_source) = self.combatant_damage_stats(kind, seat, instance_id)?;
        let attack = instead.unwrap_or(power);
        let lance_count = if kind == UnitKind::Minion {
            self.position
                .units
                .iter()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?
                .carried_lance_count
        } else {
            0
        };
        let mut additive_bonus = 0_u16;
        let mut consumed_artifacts = Vec::new();
        for artifact in &self.position.artifacts {
            if artifact.carried_by(kind, seat, instance_id)
                && self.artifact_source_active(artifact)
                && let Some(modifier) = self.artifact_facts(artifact)?.bearer_unit_strike
            {
                additive_bonus = additive_bonus
                    .checked_add(u16::from(modifier.damage_bonus))
                    .ok_or(GameError::IllegalAction)?;
                if modifier.destroy_after_strike {
                    consumed_artifacts.push(effect::RealmReference::from_card(&artifact.card));
                }
            }
        }
        additive_bonus = additive_bonus
            .checked_add(u16::from(lance_count))
            .ok_or(GameError::IllegalAction)?;
        let amount = attack
            .checked_add(additive_bonus)
            .ok_or(GameError::IllegalAction)?;
        let modifiers = match kind {
            UnitKind::Avatar => {
                let avatar = &self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                &avatar.temporary_modifiers
            }
            UnitKind::Minion => {
                &self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?
                    .temporary_modifiers
            }
        };
        if additive_bonus > 0 && modifiers.has(TemporaryModifierKind::NextStrikeDouble) {
            return Err(GameError::UnsupportedMechanic(
                "additive and doubling strike modifiers require a damage-order choice".to_owned(),
            ));
        }
        // Each independently granted replacement applies once, including repeated grants
        // from the same source. Multiplication leaves generic current power unchanged.
        let amount = modifiers
            .sources(TemporaryModifierKind::NextStrikeDouble)
            .try_fold(amount, |damage, _| damage.checked_mul(2))
            .ok_or(GameError::IllegalAction)?;
        Ok(StrikeStats {
            card: damage_source.card,
            amount,
            additive_bonus,
            consumed_artifacts,
            current_power: damage_source.current_power,
            lance_count,
            lethal: damage_source.lethal,
            heals_controller_for_strike_damage: match kind {
                UnitKind::Avatar => false,
                UnitKind::Minion => self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                    .is_some_and(|unit| {
                        let CardFacts::Minion(facts) =
                            &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                        else {
                            return false;
                        };
                        facts.heals_controller_for_strike_damage
                            && !self.minion_abilities_lost(unit)
                    }),
            },
        })
    }

    /// Whether a unit in a fight could strike now. A disabled minion cannot.
    pub(super) fn combatant_can_strike(&self, kind: UnitKind, instance_id: &IdentityHash) -> bool {
        kind == UnitKind::Avatar
            || self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .is_some_and(|unit| !self.minion_is_disabled(unit))
    }

    /// Whether an opponent of the fight's first unit could strike now. In a fight an attack
    /// made these are the attacked unit and the defenders, so "cannot strike back" stops them.
    fn opponent_can_strike(
        &self,
        pending: &PendingCombat,
        target: &UnitTarget,
    ) -> Result<bool, GameError> {
        let instance_id = target.instance_id();
        if !self.combatant_can_strike(unit_target_kind(target), instance_id) {
            return Ok(false);
        }
        if pending.origin != FightOrigin::Attack {
            return Ok(true);
        }
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .map_or(Ok(true), |unit| {
                self.static_forbids(unit, StaticAct::StrikeBack)
                    .map(|forbidden| !forbidden)
            })
    }

    pub(super) fn combatant_strikes_first(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        role: Option<FightRole>,
    ) -> Result<bool, GameError> {
        // This ability belongs to the artifact; bearer silence does not silence its source.
        let carried_first = self.position.artifacts.iter().any(|artifact| {
            artifact.carried_by(kind, seat, instance_id)
                && self.artifact_source_active(artifact)
                && self.artifact_facts(artifact).is_ok_and(|facts| {
                    facts
                        .bearer_unit_strike
                        .is_some_and(|modifier| modifier.first_strike)
                })
        });
        if kind == UnitKind::Avatar {
            let avatar = &self.position.players[seat_index(seat)].avatar;
            if avatar.card.instance_id != *instance_id {
                return Err(GameError::IllegalAction);
            }
            return Ok(carried_first
                || avatar
                    .temporary_modifiers
                    .has(TemporaryModifierKind::FirstStrike));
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
        Ok(carried_first
            || self.minion_has_keyword(
                unit,
                match role {
                    Some(FightRole::Attacker) => facts.strikes_first_while_attacking,
                    Some(FightRole::Defender) => facts.strikes_first_while_defending,
                    None => false,
                },
                unit.carried_lance_count > 0
                    || unit
                        .temporary_modifiers
                        .has(TemporaryModifierKind::FirstStrike),
            ))
    }

    pub(super) fn temporary_modifiers_mut(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<&mut TemporaryModifiers, GameError> {
        match kind {
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(&mut avatar.temporary_modifiers)
            }
            UnitKind::Minion => Ok(&mut self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?
                .temporary_modifiers),
        }
    }

    pub(super) fn break_lance(
        &mut self,
        seat: Seat,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let count = std::mem::take(&mut unit.carried_lance_count);
        if count > 0 {
            outcomes.push("lance-broken", || {
                json!({
                    "bearerInstanceId": instance_id,
                    "count": count,
                    "sourceInstanceId": instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn consume_strike_artifacts(
        &mut self,
        strike: &StrikeStats,
        bearer: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        for source in &strike.consumed_artifacts {
            if self
                .position
                .artifacts
                .iter()
                .any(|artifact| source.matches(&artifact.card))
            {
                outcomes.push("artifact-consumed-after-strike", || {
                    json!({
                        "instanceId": source.instance_id(), "bearerInstanceId": bearer,
                    })
                });
                self.destroy_artifact_without_settlement(
                    source.instance_id(),
                    source.instance_id(),
                    outcomes,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn consume_next_strike_double(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let sources = self
            .temporary_modifiers_mut(kind, seat, instance_id)?
            .take(TemporaryModifierKind::NextStrikeDouble);
        for source in sources {
            // One spell for every ally is good for a single strike.
            for unit in &mut self.position.units {
                unit.temporary_modifiers.forget(
                    TemporaryModifierKind::NextStrikeDouble,
                    &source.source_instance_id,
                );
            }
            for player in &mut self.position.players {
                player.avatar.temporary_modifiers.forget(
                    TemporaryModifierKind::NextStrikeDouble,
                    &source.source_instance_id,
                );
            }
            outcomes.push("next-strike-double-consumed", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source.source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn record_unit_interaction(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.mark_unit_interaction(kind, seat, instance_id)? {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": instance_id, "seat": seat }),
            );
            self.revert_stealth_bound_controls(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn mark_unit_interaction(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<bool, GameError> {
        match kind {
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                avatar.last_interacted_turn = Some(self.position.turn_number);
                Ok(false)
            }
            UnitKind::Minion => {
                let unit = self
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
                    .ok_or(GameError::IllegalAction)?;
                unit.last_interacted_turn = Some(self.position.turn_number);
                let lost_stealth = unit.stealthed;
                unit.stealthed = false;
                Ok(lost_stealth)
            }
        }
    }

    pub(super) fn begin_fight(
        &mut self,
        mut combatants: Vec<UnitTarget>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.refuse_waiting_entries()?;
        combatants.sort_unstable_by(|left, right| left.instance_id().cmp(right.instance_id()));
        if combatants.is_empty() {
            return Err(GameError::IllegalAction);
        }
        let attacker_instance_id = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?
            .attacker_instance_id
            .clone();
        let combatant_instance_ids: Vec<_> = combatants
            .iter()
            .map(|target| target.instance_id().clone())
            .collect();
        let pending = self
            .position
            .pending_combat
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        pending.allocations.clear();
        pending.combatants = combatants;
        outcomes.push("fight-started", || {
            json!({
                "attackerInstanceId": attacker_instance_id,
                "combatantInstanceIds": combatant_instance_ids,
            })
        });
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let first = self.first_strikers(pending)?;
        if !first.attacker_struck && !first.first_combatant_instance_ids.is_empty() {
            // The attacker divides its damage when it strikes, so not before these strikes land.
            return self.resolve_first_strikes(first, outcomes);
        }
        self.request_strike_allocation(outcomes)
    }

    /// Who strikes in the first window. A unit that cannot strike yet has not used its strike, so
    /// it stays for the later window.
    fn first_strikers(
        &self,
        pending: &PendingCombat,
    ) -> Result<FirstStrikeContinuation, GameError> {
        let role = |role| (pending.origin == FightOrigin::Attack).then_some(role);
        let attacker_struck = self
            .combatant_can_strike(pending.attacker_kind, &pending.attacker_instance_id)
            && self.combatant_strikes_first(
                pending.attacker_kind,
                pending.attacking_seat,
                &pending.attacker_instance_id,
                role(FightRole::Attacker),
            )?;
        let mut first_combatant_instance_ids = Vec::new();
        for target in &pending.combatants {
            let kind = unit_target_kind(target);
            if self.opponent_can_strike(pending, target)?
                && self.combatant_strikes_first(
                    kind,
                    target.seat(),
                    target.instance_id(),
                    role(FightRole::Defender),
                )?
            {
                first_combatant_instance_ids.push(target.instance_id().clone());
            }
        }
        Ok(FirstStrikeContinuation {
            attacker_struck,
            first_combatant_instance_ids,
            pending: pending.clone(),
        })
    }

    fn resolve_first_strikes(
        &mut self,
        continuation: FirstStrikeContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let interrupted = self.resolve_fight_window(
            &continuation.pending,
            continuation.attacker_struck,
            &continuation.first_combatant_instance_ids,
            Some(ResolutionContinuation::FirstStrike(continuation.clone())),
            outcomes,
        )?;
        if !interrupted {
            self.continue_after_first_strike(continuation, outcomes)?;
        }
        Ok(())
    }

    /// The attacker is about to strike: one opponent takes everything, several need a division.
    fn request_strike_allocation(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let attacker_instance_id = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?
            .attacker_instance_id
            .clone();
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let attacker_kind = pending.attacker_kind;
        if !self.combatant_can_strike(attacker_kind, &attacker_instance_id) {
            // It strikes nobody, so there is nothing to divide.
            let pending = self
                .position
                .pending_combat
                .as_mut()
                .ok_or(GameError::IllegalAction)?;
            pending.allocations = pending
                .combatants
                .iter()
                .map(|target| StrikeAllocation {
                    amount: 0,
                    target_instance_id: target.instance_id().clone(),
                })
                .collect();
            return self.resolve_pending_fight(outcomes);
        }
        if self
            .position
            .pending_combat
            .as_ref()
            .is_some_and(|pending| pending.combatants.len() == 1)
        {
            let pending = self
                .position
                .pending_combat
                .as_ref()
                .ok_or(GameError::IllegalAction)?;
            let amount = self
                .combatant_strike_stats(
                    pending.attacker_kind,
                    pending.attacking_seat,
                    &pending.attacker_instance_id,
                )?
                .amount;
            let target_instance_id = pending.combatants[0].instance_id().clone();
            self.position
                .pending_combat
                .as_mut()
                .ok_or(GameError::IllegalAction)?
                .allocations
                .push(StrikeAllocation {
                    amount,
                    target_instance_id: target_instance_id.clone(),
                });
            outcomes.push("strike-damage-allocated", || {
                json!({
                    "amount": amount,
                    "strikerInstanceId": attacker_instance_id,
                    "targetInstanceId": target_instance_id,
                })
            });
            self.resolve_pending_fight(outcomes)
        } else {
            self.position.phase = Phase::Allocate;
            self.position.decision_seat = self
                .position
                .pending_combat
                .as_ref()
                .ok_or(GameError::IllegalAction)?
                .attacking_seat;
            Ok(())
        }
    }

    pub(super) fn resolve_pending_fight(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if pending.combatants.is_empty()
            || pending.allocations.len() != pending.combatants.len()
            || pending
                .allocations
                .iter()
                .zip(&pending.combatants)
                .any(|(allocation, target)| allocation.target_instance_id != *target.instance_id())
        {
            return Err(GameError::IllegalAction);
        }
        let first = self.first_strikers(pending)?;
        let pending = pending.clone();
        if pending.struck_first.is_empty()
            && (first.attacker_struck || !first.first_combatant_instance_ids.is_empty())
        {
            return self.resolve_first_strikes(first, outcomes);
        }
        let striking_ids = pending
            .combatants
            .iter()
            .map(|target| target.instance_id().clone())
            .filter(|instance_id| !pending.struck_first.contains(instance_id))
            .collect::<Vec<_>>();
        self.resolve_fight_window(&pending, true, &striking_ids, None, outcomes)?;
        Ok(())
    }

    pub(super) fn continue_after_first_strike(
        &mut self,
        mut continuation: FirstStrikeContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        // The first strikes' consequences land before anyone divides damage or strikes again:
        // a mark or a borrowed unit lost now can change who fights and for whom.
        if self.position.terminal.is_none() && self.settle_consequences(outcomes)? {
            return self
                .continue_resolution(ResolutionContinuation::FirstStrike(continuation), outcomes);
        }
        // Each window captures its own operands. A surviving participant can have
        // changed controller during first strikes or their intervening Deathrites.
        let attacker_survived = continuation.pending.attacker_kind == UnitKind::Avatar
            || self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == continuation.pending.attacker_instance_id)
                .is_some_and(|unit| {
                    continuation.pending.attacking_seat = unit.controller;
                    true
                });
        continuation.pending.combatants.retain_mut(|target| {
            let UnitTarget::Minion { instance_id, seat } = target else {
                return true;
            };
            self.position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .is_some_and(|unit| {
                    *seat = unit.controller;
                    true
                })
        });
        if self.position.terminal.is_some()
            || !attacker_survived
            || continuation.pending.combatants.is_empty()
        {
            self.position.pending_combat = None;
            if self.position.terminal.is_none() {
                self.position.phase = Phase::Main;
                self.position.decision_seat = self.position.active_seat;
            }
            return Ok(());
        }
        if !continuation.attacker_struck {
            continuation.pending.allocations.clear();
            continuation.pending.struck_first = continuation.first_combatant_instance_ids;
            self.position.pending_combat = Some(continuation.pending);
            return self.request_strike_allocation(outcomes);
        }
        let normal_ids = continuation
            .pending
            .combatants
            .iter()
            .map(|target| target.instance_id().clone())
            .filter(|id| !continuation.first_combatant_instance_ids.contains(id))
            .collect::<Vec<_>>();
        self.position.pending_combat = Some(continuation.pending.clone());
        self.resolve_fight_window(&continuation.pending, false, &normal_ids, None, outcomes)?;
        Ok(())
    }

    /// For an attacker whose excess damage goes on to the site: what kills each unit it strikes,
    /// in their order. An Avatar takes whatever it is dealt. Empty for any other attacker.
    fn damage_needed_to_kill(
        &self,
        pending: &PendingCombat,
        lethal: bool,
    ) -> Result<Vec<Option<u16>>, GameError> {
        let attacks = pending.origin == FightOrigin::Attack
            && pending.original_target.is_some()
            && self.position.units.iter().any(|unit| {
                unit.card.instance_id == pending.attacker_instance_id
                    && self.minion_facts_of(unit).excess_attack_damage_hits_site
                    && !self.minion_abilities_lost(unit)
            });
        if !attacks {
            return Ok(Vec::new());
        }
        pending
            .combatants
            .iter()
            .map(|target| {
                self.position
                    .units
                    .iter()
                    .find(|unit| {
                        matches!(target, UnitTarget::Minion { instance_id, .. }
                            if *instance_id == unit.card.instance_id)
                    })
                    .map(|unit| {
                        let (_, defense, _) = self.minion_current_stats(unit)?;
                        let left = u16::from(defense).saturating_sub(unit.damage).max(1);
                        Ok(if lethal { 1 } else { left })
                    })
                    .transpose()
            })
            .collect()
    }

    /// Damage lands on the site the minion is on, whoever has it. Rubble takes none.
    fn hit_site_under(
        &mut self,
        instance_id: &IdentityHash,
        amount: u16,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let cell = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?
            .location;
        let Some(site) = &self.position.sites[cell.index()] else {
            return Ok(());
        };
        let (site_id, seat) = (site.card.instance_id.clone(), site.controller);
        outcomes.push("excess-damage-allocated", || {
            json!({"amount": amount, "attackerInstanceId": instance_id, "cell": cell,
                "siteInstanceId": site_id})
        });
        self.hit_site(instance_id, amount, (cell, &site_id, seat), outcomes)
    }

    pub(super) fn resolve_fight_window(
        &mut self,
        pending: &PendingCombat,
        attacker_strikes: bool,
        striking_combatant_ids: &[IdentityHash],
        continuation: Option<ResolutionContinuation>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        self.resolve_fight_window_with_damage(
            pending,
            attacker_strikes,
            striking_combatant_ids,
            continuation,
            None,
            outcomes,
        )
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one strike window keeps simultaneous damage and event order explicit"
    )]
    pub(super) fn resolve_fight_window_with_damage(
        &mut self,
        pending: &PendingCombat,
        attacker_strikes: bool,
        striking_combatant_ids: &[IdentityHash],
        continuation: Option<ResolutionContinuation>,
        ordered_damage: Option<&[u16]>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let attacker_id = pending.attacker_instance_id.clone();
        let attacker_kind = pending.attacker_kind;
        let attacking_seat = pending.attacking_seat;
        let attacker = self.combatant_strike_stats(attacker_kind, attacking_seat, &attacker_id)?;
        let attacker_can_strike =
            attacker_strikes && self.combatant_can_strike(attacker_kind, &attacker_id);
        let striking_ids = striking_combatant_ids
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let return_sources = pending
            .combatants
            .iter()
            .filter(|target| striking_ids.contains(target.instance_id()))
            .filter_map(|target| {
                let kind = unit_target_kind(target);
                self.opponent_can_strike(pending, target)
                    .and_then(|can_strike| {
                        can_strike
                            .then(|| {
                                self.combatant_strike_stats(
                                    kind,
                                    target.seat(),
                                    target.instance_id(),
                                )
                                .map(|stats| (kind, target.clone(), stats))
                            })
                            .transpose()
                    })
                    .transpose()
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        if ordered_damage.is_none() {
            let mixed_return = return_sources
                .iter()
                .any(|(_, _, strike)| strike.additive_bonus > 0)
                && self.nearby_unit_strike_multiplier(
                    attacker_kind,
                    attacking_seat,
                    &attacker_id,
                )? > 1;
            let mixed_attack = attacker_can_strike
                && attacker.additive_bonus > 0
                && pending.combatants.iter().try_fold(false, |mixed, target| {
                    let kind = match target {
                        UnitTarget::Avatar { .. } => UnitKind::Avatar,
                        UnitTarget::Minion { .. } => UnitKind::Minion,
                    };
                    self.nearby_unit_strike_multiplier(kind, target.seat(), target.instance_id())
                        .map(|multiplier| mixed || multiplier > 1)
                })?;
            if mixed_attack && pending.combatants.len() > 1 {
                return Err(GameError::UnsupportedMechanic("mixed strike modifiers across split allocations require authoritative allocation timing".to_owned()));
            }
            if mixed_return || mixed_attack {
                self.begin_fight_damage_order(
                    FightDamage {
                        pending: pending.clone(),
                        attacker_strikes,
                        striking_combatant_ids: striking_combatant_ids.to_vec(),
                        continuation,
                    },
                    &attacker,
                    attacker_can_strike,
                    &return_sources,
                    outcomes,
                )?;
                // The queue owns any first-strike continuation, even if it auto-resolved.
                return Ok(true);
            }
        }
        // Capture every recipient's prevention and incoming amount before any wake.
        let combatant_statuses = pending
            .combatants
            .iter()
            .enumerate()
            .map(|(index, target)| {
                let kind = unit_target_kind(target);
                let status = self.unit_damage_status(kind, target.seat(), target.instance_id())?;
                let amount = if !attacker_can_strike {
                    0
                } else if let Some(amounts) = ordered_damage {
                    *amounts
                        .get(return_sources.len() + index)
                        .ok_or(GameError::IllegalAction)?
                } else {
                    let allocation = pending
                        .allocations
                        .iter()
                        .find(|allocation| allocation.target_instance_id == *target.instance_id())
                        .ok_or(GameError::IllegalAction)?;
                    self.nearby_unit_strike_amount(
                        allocation.amount,
                        attacker.additive_bonus,
                        kind,
                        target.seat(),
                        target.instance_id(),
                    )?
                };
                Ok((status, amount))
            })
            .collect::<Result<Vec<_>, GameError>>()?;

        let needed = if attacker_can_strike {
            self.damage_needed_to_kill(pending, attacker.lethal)?
        } else {
            Vec::new()
        };

        let mut stealth_losses = Vec::new();
        if attacker_can_strike
            && self.mark_unit_interaction(attacker_kind, attacking_seat, &attacker_id)?
        {
            stealth_losses.push((attacker_id.clone(), attacking_seat));
        }
        for (kind, target, _) in &return_sources {
            if self.mark_unit_interaction(*kind, target.seat(), target.instance_id())? {
                stealth_losses.push((target.instance_id().clone(), target.seat()));
            }
        }
        let return_damage_sources = return_sources
            .iter()
            .enumerate()
            .map(|(index, (_, _, strike))| {
                let amount = if let Some(amounts) = ordered_damage {
                    *amounts.get(index).ok_or(GameError::IllegalAction)?
                } else {
                    self.nearby_unit_strike_amount(
                        strike.amount,
                        strike.additive_bonus,
                        attacker_kind,
                        attacking_seat,
                        &attacker_id,
                    )?
                };
                Ok((
                    amount,
                    UnitDamageSource {
                        card: strike.card,
                        origin: DamageOrigin::Other,
                        current_power: strike.current_power,
                        lethal: strike.lethal,
                    },
                ))
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        let attacker_damage = if return_damage_sources.is_empty() {
            DamageResult {
                lethal_damage_dealt: false,
                avatar_defeated: false,
                dealt_by_source: Vec::new(),
            }
        } else {
            self.apply_simultaneous_unit_damage(
                attacker_kind,
                attacking_seat,
                &attacker_id,
                &return_damage_sources,
                outcomes,
            )?
        };
        let mut combatant_results = Vec::with_capacity(pending.combatants.len());
        if attacker_can_strike {
            for (target, (status, amount)) in pending.combatants.iter().zip(combatant_statuses) {
                let kind = unit_target_kind(target);
                let result = self.apply_simple_damage_with_status(
                    kind,
                    target.seat(),
                    target.instance_id(),
                    amount,
                    UnitDamageSource {
                        card: attacker.card,
                        origin: DamageOrigin::Other,
                        current_power: attacker.current_power,
                        lethal: attacker.lethal,
                    },
                    status,
                    outcomes,
                )?;
                combatant_results.push((target.clone(), result));
            }
        }
        // Only what was really dealt counts, after Ward and prevention.
        let excess = combatant_results
            .iter()
            .zip(needed)
            .filter_map(|((_, result), needed)| {
                let dealt = result.dealt_by_source.first().copied().unwrap_or(0);
                needed.map(|needed| dealt.saturating_sub(needed))
            })
            .fold(0_u16, u16::saturating_add);
        if excess > 0 {
            self.hit_site_under(&attacker_id, excess, outcomes)?;
        }
        let lost_stealth = !stealth_losses.is_empty();
        if attacker.heals_controller_for_strike_damage {
            let amount = combatant_results
                .iter()
                .map(|(_, result)| u64::from(result.dealt_by_source.first().copied().unwrap_or(0)))
                .try_fold(0_u64, u64::checked_add)
                .ok_or(GameError::IllegalAction)?;
            self.heal_avatar(attacking_seat, amount, &attacker_id, outcomes)?;
        }
        for (index, (_, source, strike)) in return_sources.iter().enumerate() {
            if strike.heals_controller_for_strike_damage {
                self.heal_avatar(
                    source.seat(),
                    u64::from(
                        attacker_damage
                            .dealt_by_source
                            .get(index)
                            .copied()
                            .unwrap_or(0),
                    ),
                    source.instance_id(),
                    outcomes,
                )?;
            }
        }
        for (instance_id, seat) in stealth_losses {
            outcomes.push(
                "stealth-lost",
                || json!({ "instanceId": instance_id, "seat": seat }),
            );
        }
        if lost_stealth {
            self.revert_matching_temporary_controls_without_settlement(
                outcomes,
                |effect, stealthed| {
                    effect.expiry == TemporaryControlExpiry::UntilStealthLost && !stealthed
                },
            )?;
        }
        if attacker_can_strike {
            self.consume_strike_artifacts(&attacker, &attacker_id, outcomes)?;
        }
        if attacker_can_strike {
            let current_seat = match attacker_kind {
                UnitKind::Avatar => attacking_seat,
                UnitKind::Minion => {
                    self.position
                        .units
                        .iter()
                        .find(|unit| unit.card.instance_id == attacker_id)
                        .ok_or(GameError::IllegalAction)?
                        .controller
                }
            };
            if attacker.lance_count > 0 {
                self.break_lance(current_seat, &attacker_id, outcomes)?;
            }
            self.consume_next_strike_double(attacker_kind, current_seat, &attacker_id, outcomes)?;
        }
        for (kind, target, strike) in &return_sources {
            self.consume_strike_artifacts(strike, target.instance_id(), outcomes)?;
            let current_seat = match kind {
                UnitKind::Avatar => target.seat(),
                UnitKind::Minion => {
                    self.position
                        .units
                        .iter()
                        .find(|unit| unit.card.instance_id == *target.instance_id())
                        .ok_or(GameError::IllegalAction)?
                        .controller
                }
            };
            if strike.lance_count > 0 {
                self.break_lance(current_seat, target.instance_id(), outcomes)?;
            }
            self.consume_next_strike_double(*kind, current_seat, target.instance_id(), outcomes)?;
        }
        let mut dead_minions = Vec::new();
        if attacker_damage.lethal_damage_dealt {
            dead_minions.push(attacker_id);
        }
        dead_minions.extend(
            combatant_results
                .iter()
                .filter(|(_, result)| result.lethal_damage_dealt)
                .map(|(target, _)| target.instance_id().clone()),
        );
        let mut defeated_avatars = Vec::new();
        if attacker_damage.avatar_defeated {
            defeated_avatars.push(attacking_seat);
        }
        defeated_avatars.extend(
            combatant_results
                .iter()
                .filter_map(|(target, result)| result.avatar_defeated.then_some(target.seat())),
        );
        let DamageCasualties {
            minions: mut dead_minions,
            avatars: defeated_avatars,
        } = self.finish_damage_group(dead_minions, defeated_avatars, outcomes)?;
        // Preserve the fight's recipient order for simultaneous departures. This orders
        // the completed cohort; it does not check or mark any recipient early.
        dead_minions.sort_by_key(|instance_id| {
            if *instance_id == pending.attacker_instance_id {
                0
            } else {
                pending
                    .combatants
                    .iter()
                    .position(|target| target.instance_id() == instance_id)
                    .map_or(usize::MAX, |index| index + 1)
            }
        });
        self.note_fight(&pending, &dead_minions, &defeated_avatars)?;
        self.position.pending_combat = None;
        self.position.decision_seat = self.position.active_seat;
        self.position.phase = Phase::Main;
        let interrupted = !dead_minions.is_empty() || !defeated_avatars.is_empty();
        if interrupted {
            self.begin_minion_deaths_with_continuation(
                &dead_minions,
                &defeated_avatars,
                Phase::Main,
                self.position.active_seat,
                continuation,
                outcomes,
                None,
            )?;
        }
        Ok(interrupted)
    }
}
