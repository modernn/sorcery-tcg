//! Casting artifacts and magic, and resolving magic effects.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn apply_cast_artifact_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::CastArtifact {
            bearer,
            bearer_cell,
            card_id,
            card_instance_id,
            caster_instance_id,
            cell,
            mana_cost,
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
                .artifact_cast_descriptors(seat)
                .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let placement = match (bearer, cell) {
            (Some(bearer), _) => ArtifactPlacement::Carried {
                bearer: bearer.clone(),
                cell: *bearer_cell,
            },
            (None, Some(cell)) => ArtifactPlacement::Loose {
                location: *cell,
                region: Region::Surface,
            },
            (None, None) => return Err(GameError::IllegalAction),
        };
        let player_index = seat_index(seat);
        let hand_index = self.position.players[player_index]
            .hand_spellbook
            .iter()
            .position(|card| card.instance_id == *card_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let compact_card_id =
            self.position.players[player_index].hand_spellbook[hand_index].card_id;
        let CardFacts::Artifact(facts) = &self.rules.cards[usize::from(compact_card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let air = u16::try_from(facts.thresholds.get(Element::Air))
            .map_err(|_| GameError::IllegalAction)?;
        let paid_mana = u16::try_from(*mana_cost).map_err(|_| GameError::IllegalAction)?;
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
        self.record_unit_interaction(caster_kind, seat, caster_instance_id, outcomes)?;
        let instance_id = card.instance_id.clone();
        let owner = card.owner;
        let mut card = card;
        card.enter_realm()?;
        self.position
            .artifacts
            .push(ArtifactPosition { card, placement });
        outcomes.push("artifact-conjured", || {
            let mut payload = json!({
                "cardId": card_id,
                "casterInstanceId": caster_instance_id,
                "instanceId": instance_id,
                "manaPaid": paid_mana,
                "owner": owner,
                "seat": seat,
            });
            match (bearer, cell) {
                (Some(bearer), _) => {
                    payload["bearerInstanceId"] = json!(bearer.instance_id());
                    payload["bearerKind"] = json!(bearer.kind());
                    payload["bearerSeat"] = json!(bearer.seat());
                    if let Some(cell) = bearer_cell {
                        payload["cell"] = json!(cell);
                    }
                }
                (None, Some(cell)) => {
                    payload["cell"] = json!(cell);
                    payload["region"] = json!(Region::Surface);
                }
                (None, None) => {}
            }
            payload
        });
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_pick_up_artifacts_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::PickUpArtifacts {
            artifact_instance_ids,
            cell,
            unit,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if self.position.phase != Phase::Main
            || !self
                .pick_up_artifact_descriptors(seat)?
                .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let selected: BTreeSet<_> = artifact_instance_ids.iter().cloned().collect();
        for artifact in &mut self.position.artifacts {
            if selected.contains(&artifact.card.instance_id) {
                artifact.placement = ArtifactPlacement::Carried {
                    bearer: unit.clone(),
                    cell: *cell,
                };
            }
        }
        let turn = self.position.turn_number;
        self.record_artifact_turn(unit, |tracked| *tracked = Some(turn), true)?;
        outcomes.push("artifacts-picked-up", || {
            json!({
                "artifactInstanceIds": artifact_instance_ids,
                "seat": seat,
                "unitInstanceId": unit.instance_id(),
                "unitKind": unit.kind(),
            })
        });
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_drop_artifacts_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::DropArtifacts {
            artifact_instance_ids,
            unit,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if self.position.phase != Phase::Main
            || !self
                .drop_artifact_descriptors(seat)?
                .contains(&action.descriptor)
        {
            return Err(GameError::IllegalAction);
        }
        let fell_at = self.unit_target_location(unit)?;
        let selected: BTreeSet<_> = artifact_instance_ids.iter().cloned().collect();
        for artifact in &mut self.position.artifacts {
            if selected.contains(&artifact.card.instance_id) {
                let location = match &artifact.placement {
                    ArtifactPlacement::Carried { cell, .. } => cell.unwrap_or(fell_at.cell),
                    ArtifactPlacement::Loose { location, .. } => *location,
                };
                artifact.placement = ArtifactPlacement::Loose {
                    location,
                    region: fell_at.region,
                };
            }
        }
        let turn = self.position.turn_number;
        self.record_artifact_turn(unit, |tracked| *tracked = Some(turn), false)?;
        outcomes.push("artifacts-dropped", || {
            json!({
                "artifactInstanceIds": artifact_instance_ids,
                "seat": seat,
                "unitInstanceId": unit.instance_id(),
                "unitKind": unit.kind(),
            })
        });
        // Losing a power Artifact can leave the bearer lethally wounded; shared settlement kills it.
        self.position.state_version += 1;
        Ok(())
    }

    /// Stamps the unit's most recent Artifact Pick Up or Drop turn.
    pub(super) fn record_artifact_turn(
        &mut self,
        unit: &UnitTarget,
        stamp: impl FnOnce(&mut Option<u64>),
        picked_up: bool,
    ) -> Result<(), GameError> {
        let tracked = match unit {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &mut self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                if picked_up {
                    &mut avatar.last_picked_up_artifacts_turn
                } else {
                    &mut avatar.last_dropped_artifacts_turn
                }
            }
            UnitTarget::Minion { instance_id, seat } => {
                let minion = self
                    .position
                    .units
                    .iter_mut()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                if picked_up {
                    &mut minion.last_picked_up_artifacts_turn
                } else {
                    &mut minion.last_dropped_artifacts_turn
                }
            }
        };
        stamp(tracked);
        Ok(())
    }

    /// Releases every Artifact the unit carried onto the cell it occupied, or the bearer's cell.
    pub(super) fn release_carried_artifacts(
        &mut self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        fell_at: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let mut dropped = Vec::new();
        for artifact in &mut self.position.artifacts {
            if artifact.carried_by(kind, seat, instance_id) {
                let cell = match &artifact.placement {
                    ArtifactPlacement::Carried { cell, .. } => cell.unwrap_or(fell_at.cell),
                    ArtifactPlacement::Loose { location, .. } => *location,
                };
                artifact.placement = ArtifactPlacement::Loose {
                    location: cell,
                    region: fell_at.region,
                };
                dropped.push((artifact.card.clone(), cell));
            }
        }
        for (card, cell) in dropped {
            let card_id = self.rules.cards[usize::from(card.card_id.0)].id.clone();
            outcomes.push("artifact-dropped", || {
                json!({
                    "bearerInstanceId": instance_id,
                    "cardId": card_id,
                    "cell": cell,
                    "instanceId": card.instance_id,
                    "owner": card.owner,
                    "region": fell_at.region,
                })
            });
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the closed Magic transaction keeps validation, payment, and effects atomic"
    )]
    pub(super) fn apply_cast_magic_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::CastMagic {
            ally,
            ally_destination,
            ally_destination_cells,
            ally_strike_location,
            card_id,
            card_instance_id,
            caster_instance_id,
            cemetery_minion_instance_id,
            cemetery_card_instance_ids,
            discard_card_instance_id,
            discard_site_instance_id,
            draw_zone,
            target,
            target_artifact_instance_id,
            target_aura_instance_id,
            target_location,
            target_site_instance_id,
            tempted_destination,
            tempted_enemy,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let player_index = seat_index(seat);
        let player = &self.position.players[player_index];
        let caster_kind = self.spellcaster_kind(seat, caster_instance_id);
        if self.position.phase != Phase::Main || !player.domain_established || caster_kind.is_none()
        {
            return Err(GameError::IllegalAction);
        }
        let hand_index = player
            .hand_spellbook
            .iter()
            .position(|card| {
                card.instance_id == *card_instance_id
                    && self.rules.cards[usize::from(card.card_id.0)].id == card_id.as_str()
            })
            .ok_or(GameError::IllegalAction)?;
        let definition =
            &self.rules.cards[usize::from(player.hand_spellbook[hand_index].card_id.0)];
        let CardFacts::Magic(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        let compiled_magic = definition.abilities.magic.is_some();
        if !self.spellcaster_can_cast(seat, caster_instance_id, facts.thresholds)
            || facts.mana_cost > u64::from(player.mana)
            || !self.thresholds_met(seat, facts.thresholds)
            || facts
                .pay_life_as_additional_cost
                .is_some_and(|amount| player.avatar.life < u16::from(amount))
            || !{
                let mut choices = self.magic_choices(
                    seat,
                    caster_instance_id,
                    player.hand_spellbook[hand_index].card_id,
                )?;
                if facts.discard_card_as_additional_cost {
                    choices = self.with_chosen_hand_discard(seat, card_instance_id, choices);
                }
                choices.contains(&MagicChoice {
                    ally: ally.clone(),
                    ally_destination: *ally_destination,
                    ally_destination_cells: *ally_destination_cells,
                    ally_strike_location: *ally_strike_location,
                    cemetery_minion_instance_id: cemetery_minion_instance_id.clone(),
                    cemetery_card_instance_ids: cemetery_card_instance_ids.clone(),
                    discard_card_instance_id: discard_card_instance_id.clone(),
                    discard_site_instance_id: discard_site_instance_id.clone(),
                    draw_zone: *draw_zone,
                    target: target.clone(),
                    target_artifact_instance_id: target_artifact_instance_id.clone(),
                    target_aura_instance_id: target_aura_instance_id.clone(),
                    target_location: *target_location,
                    target_site_instance_id: target_site_instance_id.clone(),
                    tempted_destination: *tempted_destination,
                    tempted_enemy: tempted_enemy.clone(),
                })
            }
        {
            return Err(GameError::IllegalAction);
        }
        let effect = facts.effect.clone();
        let holds_magic_for_destroy_cohort = matches!(
            effect,
            MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
                | MagicEffect::DestroyTargetSiteWithDamageGrid(_)
        );
        let thresholds = facts.thresholds;
        let magic_origin = DamageOrigin::magic(thresholds);
        let mana_paid = u16::try_from(facts.mana_cost).map_err(|_| GameError::IllegalAction)?;
        let life_paid = facts.pay_life_as_additional_cost;
        let next_air_thresholds_cast_this_turn = player
            .air_thresholds_cast_this_turn
            .map(|cast_air| {
                let added = u16::try_from(thresholds.get(Element::Air))
                    .map_err(|_| GameError::IllegalAction)?;
                cast_air.checked_add(added).ok_or(GameError::IllegalAction)
            })
            .transpose()?;
        let token_units = match &effect {
            MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(token_card_id) => self
                .magic_token_summon_cells(seat, token_card_id)?
                .into_iter()
                .enumerate()
                .map(|(ordinal, cell)| {
                    self.create_token_unit(
                        seat,
                        token_card_id,
                        card_instance_id,
                        Location {
                            cell,
                            region: Region::Surface,
                        },
                        ordinal,
                        self.position.state_version,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?,
            _ => Vec::new(),
        };
        let duel = if effect == MagicEffect::FightAllyWithAdjacentEnemy {
            let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
            let target = target.as_ref().ok_or(GameError::IllegalAction)?;
            let attacker_kind = match ally {
                UnitTarget::Avatar { .. } => UnitKind::Avatar,
                UnitTarget::Minion { .. } => UnitKind::Minion,
            };
            let region = self.unit_target_region(ally)?;
            let cell = match ally {
                UnitTarget::Avatar { instance_id, seat } => {
                    let avatar = &self.position.players[seat_index(*seat)].avatar;
                    if avatar.card.instance_id != *instance_id {
                        return Err(GameError::IllegalAction);
                    }
                    avatar.location
                }
                UnitTarget::Minion { instance_id, seat } => self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .map(|unit| unit.location)
                    .ok_or(GameError::IllegalAction)?,
            };
            let (original_target, warded_target_index) = match target {
                UnitTarget::Avatar { instance_id, seat } => {
                    let avatar = &self.position.players[seat_index(*seat)].avatar;
                    if avatar.card.instance_id != *instance_id {
                        return Err(GameError::IllegalAction);
                    }
                    (
                        CombatTarget::Avatar {
                            instance_id: instance_id.clone(),
                            seat: *seat,
                        },
                        None,
                    )
                }
                UnitTarget::Minion { instance_id, seat } => {
                    let index = self
                        .position
                        .units
                        .iter()
                        .position(|unit| {
                            unit.controller == *seat && unit.card.instance_id == *instance_id
                        })
                        .ok_or(GameError::IllegalAction)?;
                    (
                        CombatTarget::Minion {
                            instance_id: instance_id.clone(),
                            seat: *seat,
                        },
                        self.position.units[index].warded.then_some(index),
                    )
                }
            };
            Some((
                PendingCombat {
                    allocations: Vec::new(),
                    attacker_instance_id: ally.instance_id().clone(),
                    attacker_kind,
                    attacking_seat: seat,
                    cell,
                    combatants: vec![target.clone()],
                    defenders: Vec::new(),
                    original_target: Some(original_target),
                    region,
                    target_removed: false,
                },
                warded_target_index,
            ))
        } else {
            None
        };
        // The additional site discard is a cost, so it is paid before the cast is announced.
        if let Some(discard_site_instance_id) = discard_site_instance_id {
            let player = &mut self.position.players[player_index];
            let atlas_index = player
                .hand_atlas
                .iter()
                .position(|card| card.instance_id == *discard_site_instance_id)
                .ok_or(GameError::IllegalAction)?;
            let discarded = player.hand_atlas.remove(atlas_index);
            outcomes.push("card-discarded", || {
                json!({
                    "cardId": self.rules.cards[usize::from(discarded.card_id.0)].id,
                    "instanceId": discarded.instance_id,
                    "owner": discarded.owner,
                    "seat": seat,
                    "sourceInstanceId": card_instance_id,
                    "zone": "atlas",
                })
            });
            self.position.players[player_index].cemetery.push(discarded);
        }
        if let Some(discard_card_instance_id) = discard_card_instance_id {
            self.pay_chosen_hand_discard(
                seat,
                discard_card_instance_id,
                card_instance_id,
                outcomes,
            )?;
        }
        if let Some(amount) = life_paid {
            self.pay_avatar_life(seat, amount, card_instance_id, outcomes)?;
        }
        let card = {
            let player = &mut self.position.players[player_index];
            let hand_index = player
                .hand_spellbook
                .iter()
                .position(|card| card.instance_id == *card_instance_id)
                .ok_or(GameError::IllegalAction)?;
            player.hand_spellbook.remove(hand_index)
        };
        let compact_card_id = card.card_id;
        let owner = card.owner;
        let player = &mut self.position.players[player_index];
        player.mana -= mana_paid;
        player.air_thresholds_cast_this_turn = next_air_thresholds_cast_this_turn;
        let mut held_magic = if compiled_magic
            || holds_magic_for_destroy_cohort
            || matches!(
                effect,
                MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(_)
            ) {
            Some(card)
        } else {
            self.position.players[seat_index(owner)].cemetery.push(card);
            None
        };
        outcomes.push("magic-cast", || {
            let mut payload = json!({
                "cardId": card_id,
                "casterInstanceId": caster_instance_id,
                "instanceId": card_instance_id,
                "manaPaid": mana_paid,
                "seat": seat,
            });
            if let Some(selected_id) = cemetery_minion_instance_id {
                payload["cemeteryMinionInstanceId"] = json!(selected_id);
            }
            if !cemetery_card_instance_ids.is_empty() {
                payload["cemeteryCardInstanceIds"] = json!(cemetery_card_instance_ids);
            }
            if let Some(discard_card_instance_id) = discard_card_instance_id {
                payload["discardCardInstanceId"] = json!(discard_card_instance_id);
            }
            if let Some(discard_site_instance_id) = discard_site_instance_id {
                payload["discardSiteInstanceId"] = json!(discard_site_instance_id);
            }
            if let Some(amount) = life_paid {
                payload["lifePaid"] = json!(amount);
            }
            if let Some(ally) = ally {
                payload["allyInstanceId"] = json!(ally.instance_id());
                payload["allySeat"] = json!(ally.seat());
            }
            if let Some(destination) = ally_destination {
                payload["allyDestination"] = json!(destination);
            }
            if let Some(strike) = ally_strike_location {
                payload["allyStrikeLocation"] = json!(strike);
            }
            if let Some(target) = target {
                payload["targetInstanceId"] = json!(target.instance_id());
                payload["targetSeat"] = json!(target.seat());
            }
            if let Some(target_artifact_instance_id) = target_artifact_instance_id {
                payload["targetArtifactInstanceId"] = json!(target_artifact_instance_id);
            }
            if let Some(target_aura_instance_id) = target_aura_instance_id {
                payload["targetAuraInstanceId"] = json!(target_aura_instance_id);
            }
            if let Some(target_location) = target_location {
                payload["targetLocation"] = json!(target_location);
            }
            if let Some(target_site_instance_id) = target_site_instance_id {
                payload["targetSiteInstanceId"] = json!(target_site_instance_id);
            }
            payload
        });
        // Bind the declared objects before casting reveals Stealth and may revert control.
        let compiled_frame = if compiled_magic {
            let mut source =
                self.unit_effect_source(&self.recorded_caster(seat, caster_instance_id))?;
            source.instance_id = card_instance_id.clone();
            source.owner = owner;
            // The retained actor gates pre-resolution caster departure; Magic itself is not
            // a unit damage source and must never inherit the caster's power or Lethal.
            source.realm = None;
            source.damage = UnitDamageSource {
                origin: magic_origin,
                current_power: 0,
                lethal: false,
            };
            Some(self.effect_frame(
                compact_card_id,
                AbilityEntry::Magic,
                source,
                target.as_ref(),
                *target_location,
                held_magic.take(),
            )?)
        } else {
            None
        };
        self.record_unit_interaction(
            caster_kind.ok_or(GameError::IllegalAction)?,
            seat,
            caster_instance_id,
            outcomes,
        )?;
        if let Some(frame) = compiled_frame {
            self.run_effect_frame(frame, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let protects_location = matches!(
            &effect,
            MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps
                | MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
                | MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
                | MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps
                | MagicEffect::DamageRandomUnitAtLocation(_)
        ) && self.protect_warded_location(
            target_location.ok_or(GameError::IllegalAction)?,
            seat,
            outcomes,
        );
        let leap_attack = matches!(
            effect,
            MagicEffect::LeapAttackAlly | MagicEffect::AllyStrikesEachEnemyAtItsLocation
        );
        let blink = effect == MagicEffect::TeleportNearbyAllyThenDrawCard;
        // A raised minion resolves its Magic from the free placement it still owes.
        let mut raising = false;
        match effect {
            MagicEffect::DamageRandomUnitAtLocation(_)
            | MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps
            | MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
            | MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
            | MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps
                if protects_location => {}
            MagicEffect::HealController(amount) => {
                self.heal_avatar(seat, u64::from(amount), card_instance_id, outcomes)?;
            }
            MagicEffect::HealTargetMinion(amount) => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                self.apply_heal_target_minion(
                    instance_id,
                    *target_seat,
                    amount,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::GrantAirborneToTargetMinion => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                self.position
                    .units
                    .iter_mut()
                    .find(|unit| {
                        unit.card.instance_id == *instance_id && unit.controller == *target_seat
                    })
                    .ok_or(GameError::IllegalAction)?
                    .temporary_modifiers
                    .grant(TemporaryModifierKind::Airborne, 1, card_instance_id.clone());
                outcomes.push("airborne-granted", || {
                    json!({
                        "instanceId": instance_id,
                        "seat": target_seat,
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell => {
                if let Some(ally) = ally.as_ref() {
                    let UnitTarget::Minion {
                        instance_id,
                        seat: ally_seat,
                    } = ally
                    else {
                        return Err(GameError::IllegalAction);
                    };
                    if !self.minion_target_occupies_enemy_site(ally) {
                        return Err(GameError::IllegalAction);
                    }
                    self.apply_grant_stealth_minion(
                        instance_id,
                        *ally_seat,
                        card_instance_id,
                        outcomes,
                    )?;
                }
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Spellbook, 1, outcomes);
            }
            MagicEffect::GrantWardToTargetMinion => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                self.apply_grant_ward_minion(
                    instance_id,
                    *target_seat,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::WardNearbyMinionOrSite => {
                if let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                {
                    self.apply_grant_ward_minion(
                        instance_id,
                        *target_seat,
                        card_instance_id,
                        outcomes,
                    )?;
                } else {
                    let cell = target_location.ok_or(GameError::IllegalAction)?.cell;
                    let target_site_instance_id = target_site_instance_id
                        .as_ref()
                        .ok_or(GameError::IllegalAction)?;
                    self.apply_grant_ward_site(
                        cell,
                        target_site_instance_id,
                        card_instance_id,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::WardEachAlliedMinionAtTargetWaterSite => {
                let Some(Location {
                    cell,
                    region: Region::Surface,
                }) = target_location
                else {
                    return Err(GameError::IllegalAction);
                };
                if !self.is_water_site(*cell) {
                    return Err(GameError::IllegalAction);
                }
                let mut allies = self
                    .position
                    .units
                    .iter()
                    .filter(|unit| {
                        unit.controller == seat
                            && unit.region == Region::Surface
                            && Self::unit_occupies_cell(unit, *cell)
                    })
                    .map(|unit| unit.card.instance_id.clone())
                    .collect::<Vec<_>>();
                allies.sort_unstable();
                for instance_id in &allies {
                    self.apply_grant_ward_minion(instance_id, seat, card_instance_id, outcomes)?;
                }
            }
            MagicEffect::PullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell => {
                if let (Some(pulled), Some(location), Some(site_instance_id)) = (
                    target.as_ref(),
                    target_location.as_ref(),
                    target_site_instance_id.as_ref(),
                ) {
                    if !self.unit_may_be_pulled_to_water_site(pulled, *location)? {
                        return Err(GameError::IllegalAction);
                    }
                    self.apply_ally_teleport(
                        pulled,
                        *location,
                        None,
                        Some(site_instance_id),
                        card_instance_id,
                        outcomes,
                    )?;
                } else if target.is_some()
                    || target_location.is_some()
                    || target_site_instance_id.is_some()
                {
                    return Err(GameError::IllegalAction);
                }
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Spellbook, 1, outcomes);
            }
            MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                let absorbed = self.apply_silence_and_tap_minion(
                    instance_id,
                    *target_seat,
                    seat,
                    card_instance_id,
                    outcomes,
                )?;
                if !absorbed && *draw_zone == Some(DeckZone::Spellbook) {
                    self.apply_genesis_draws(
                        seat,
                        card_instance_id,
                        DeckZone::Spellbook,
                        1,
                        outcomes,
                    );
                }
            }
            MagicEffect::TargetPlayerDiscardsCards(count) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                raising =
                    self.begin_discard_cards(target_seat, count, card_id, card_instance_id, owner);
            }
            MagicEffect::TargetPlayerGainsLife(amount) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.heal_avatar(target_seat, u64::from(amount), card_instance_id, outcomes)?;
            }
            MagicEffect::TargetPlayerLosesLife(amount) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.apply_avatar_life_loss(
                    target_seat,
                    u16::from(amount),
                    card_instance_id,
                    outcomes,
                );
            }
            MagicEffect::MillSites(count) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.apply_mill_library(
                    target_seat,
                    DeckZone::Atlas,
                    count,
                    card_instance_id,
                    outcomes,
                );
            }
            MagicEffect::MillSpells(count) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.apply_mill_library(
                    target_seat,
                    DeckZone::Spellbook,
                    count,
                    card_instance_id,
                    outcomes,
                );
            }
            MagicEffect::TargetPlayerDrawsSites(count) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.apply_genesis_draws(
                    target_seat,
                    card_instance_id,
                    DeckZone::Atlas,
                    count,
                    outcomes,
                );
            }
            MagicEffect::TargetPlayerDrawsSpells(count) => {
                let target_seat = self.targeted_avatar_seat(target.as_ref())?;
                self.apply_genesis_draws(
                    target_seat,
                    card_instance_id,
                    DeckZone::Spellbook,
                    count,
                    outcomes,
                );
            }
            MagicEffect::DrawSiteThenMayPlayLandSite => {
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Atlas, 1, outcomes);
                raising = self.begin_filtered_site_play(
                    seat,
                    false,
                    compact_card_id,
                    card_instance_id,
                    owner,
                );
            }
            MagicEffect::DrawSiteThenMayPlayWaterSite => {
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Atlas, 1, outcomes);
                raising = self.begin_filtered_site_play(
                    seat,
                    true,
                    compact_card_id,
                    card_instance_id,
                    owner,
                );
            }
            MagicEffect::SummonRandomMinionFromAnyCemetery => {
                raising = self.begin_cemetery_summon(
                    CemeterySummonRequest {
                        card_instance_id,
                        caster_instance_id,
                        seat,
                        source_magic_card_id: compact_card_id,
                        source_magic_owner: owner,
                    },
                    outcomes,
                    random_draws,
                    forced_random_outcome,
                )?;
            }
            MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell => {
                for selected_id in cemetery_card_instance_ids {
                    self.return_cemetery_card_to_deck_bottom(
                        seat,
                        selected_id,
                        card_instance_id,
                        outcomes,
                    )?;
                }
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Spellbook, 1, outcomes);
            }
            MagicEffect::ReturnMinionFromOwnCemetery => {
                if let Some(selected_id) = cemetery_minion_instance_id {
                    self.return_own_cemetery_card(
                        seat,
                        selected_id,
                        card_instance_id,
                        OwnCemeteryReturn::Minion,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::ReturnTargetArtifactFromOwnCemetery => {
                if let Some(selected_id) = cemetery_minion_instance_id {
                    self.return_own_cemetery_card(
                        seat,
                        selected_id,
                        card_instance_id,
                        OwnCemeteryReturn::Artifact,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::ReturnTargetAuraFromOwnCemetery => {
                if let Some(selected_id) = cemetery_minion_instance_id {
                    self.return_own_cemetery_card(
                        seat,
                        selected_id,
                        card_instance_id,
                        OwnCemeteryReturn::Aura,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::ReturnTargetMagicFromOwnCemetery => {
                if let Some(selected_id) = cemetery_minion_instance_id {
                    self.return_own_cemetery_card(
                        seat,
                        selected_id,
                        card_instance_id,
                        OwnCemeteryReturn::Magic,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::ReturnTargetSiteFromOwnCemetery => {
                if let Some(selected_id) = cemetery_minion_instance_id {
                    self.return_own_cemetery_card(
                        seat,
                        selected_id,
                        card_instance_id,
                        OwnCemeteryReturn::Site,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::GrantAirborneToAllyThisTurn => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                if let UnitTarget::Minion {
                    instance_id,
                    seat: ally_seat,
                } = ally
                {
                    self.position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == *instance_id && unit.controller == *ally_seat
                        })
                        .ok_or(GameError::IllegalAction)?
                        .temporary_modifiers
                        .grant(TemporaryModifierKind::Airborne, 1, card_instance_id.clone());
                }
                outcomes.push("airborne-granted", || {
                    json!({
                        "instanceId": ally.instance_id(),
                        "seat": ally.seat(),
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let UnitTarget::Minion {
                    instance_id,
                    seat: ally_seat,
                } = ally
                else {
                    return Err(GameError::IllegalAction);
                };
                self.position
                    .units
                    .iter_mut()
                    .find(|unit| {
                        unit.card.instance_id == *instance_id && unit.controller == *ally_seat
                    })
                    .ok_or(GameError::IllegalAction)?
                    .temporary_modifiers
                    .grant(TemporaryModifierKind::Airborne, 1, card_instance_id.clone());
                outcomes.push("airborne-granted", || {
                    json!({
                        "instanceId": instance_id,
                        "seat": ally_seat,
                        "sourceInstanceId": card_instance_id,
                    })
                });
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Spellbook, 1, outcomes);
            }
            MagicEffect::GrantLethalToAllyThisTurn => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                if let UnitTarget::Minion {
                    instance_id,
                    seat: ally_seat,
                } = ally
                {
                    self.position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == *instance_id && unit.controller == *ally_seat
                        })
                        .ok_or(GameError::IllegalAction)?
                        .temporary_modifiers
                        .grant(TemporaryModifierKind::Lethal, 1, card_instance_id.clone());
                }
                outcomes.push("lethal-granted", || {
                    json!({
                        "instanceId": ally.instance_id(),
                        "seat": ally.seat(),
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let kind = match ally {
                    UnitTarget::Avatar { .. } => UnitKind::Avatar,
                    UnitTarget::Minion { .. } => UnitKind::Minion,
                };
                self.temporary_modifiers_mut(kind, ally.seat(), ally.instance_id())?
                    .grant(
                        TemporaryModifierKind::NextStrikeDouble,
                        1,
                        card_instance_id.clone(),
                    );
                outcomes.push("next-strike-double-granted", || {
                    json!({
                        "instanceId": ally.instance_id(),
                        "seat": ally.seat(),
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let UnitTarget::Minion {
                    instance_id,
                    seat: ally_seat,
                } = ally
                else {
                    return Err(GameError::IllegalAction);
                };
                self.position
                    .units
                    .iter_mut()
                    .find(|unit| {
                        unit.card.instance_id == *instance_id && unit.controller == *ally_seat
                    })
                    .ok_or(GameError::IllegalAction)?
                    .temporary_modifiers
                    .grant(TemporaryModifierKind::Lethal, 1, card_instance_id.clone());
                outcomes.push("lethal-granted", || {
                    json!({
                        "instanceId": instance_id,
                        "seat": ally_seat,
                        "sourceInstanceId": card_instance_id,
                    })
                });
                self.apply_genesis_draws(seat, card_instance_id, DeckZone::Spellbook, 1, outcomes);
            }
            MagicEffect::GrantRangedToAllyThisTurn => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                if let UnitTarget::Minion {
                    instance_id,
                    seat: ally_seat,
                } = ally
                {
                    self.position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == *instance_id && unit.controller == *ally_seat
                        })
                        .ok_or(GameError::IllegalAction)?
                        .temporary_modifiers
                        .grant(TemporaryModifierKind::Ranged, 1, card_instance_id.clone());
                }
                outcomes.push("ranged-granted", || {
                    json!({
                        "instanceId": ally.instance_id(),
                        "seat": ally.seat(),
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            MagicEffect::LeapAttackAlly => {
                self.apply_leap_attack(
                    LeapAttackRequest {
                        ally: ally.as_ref().ok_or(GameError::IllegalAction)?,
                        card_id,
                        card_instance_id,
                        destination: ally_destination.ok_or(GameError::IllegalAction)?,
                        owner,
                        seat,
                        strike_location: *ally_strike_location,
                    },
                    outcomes,
                )?;
            }
            MagicEffect::AllyStrikesEachEnemyAtItsLocation => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let location = self.unit_target_location(ally)?;
                self.apply_leap_attack(
                    LeapAttackRequest {
                        ally,
                        card_id,
                        card_instance_id,
                        destination: location,
                        owner,
                        seat,
                        strike_location: Some(location),
                    },
                    outcomes,
                )?;
            }
            MagicEffect::AllyTakesUpToTwoSteps => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let destination = ally_destination.ok_or(GameError::IllegalAction)?;
                self.apply_ally_takes_up_to_two_steps(
                    ally,
                    destination,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::TeleportAllyToTargetSite => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                let target_site_instance_id = target_site_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_ally_teleport(
                    ally,
                    target_location,
                    *ally_destination_cells,
                    Some(target_site_instance_id),
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::TeleportNearbyAllyThenDrawCard => {
                let ally = ally.as_ref().ok_or(GameError::IllegalAction)?;
                let destination = target_location.ok_or(GameError::IllegalAction)?;
                let zone = draw_zone.ok_or(GameError::IllegalAction)?;
                self.apply_ally_teleport(
                    ally,
                    destination,
                    *ally_destination_cells,
                    target_site_instance_id.as_ref(),
                    card_instance_id,
                    outcomes,
                )?;
                let continuation = BlinkContinuation {
                    card_id: card_id.clone(),
                    instance_id: card_instance_id.clone(),
                    owner,
                    seat,
                    zone,
                };
                if let Some(pending) = &mut self.position.pending_deathrites {
                    pending.continuation = Some(ResolutionContinuation::Blink(continuation));
                    pending.return_decision_seat = seat;
                    pending.return_phase = Phase::Main;
                } else {
                    self.finish_blink(&continuation, outcomes);
                }
            }
            MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal => {
                let destination = target_location.ok_or(GameError::IllegalAction)?;
                if let Some(target) = target.as_ref() {
                    self.apply_ally_teleport(
                        target,
                        destination,
                        *ally_destination_cells,
                        target_site_instance_id.as_ref(),
                        card_instance_id,
                        outcomes,
                    )?;
                } else if let Some(artifact_id) = target_artifact_instance_id.as_ref() {
                    self.apply_teleport_artifact_one_diagonal(
                        artifact_id,
                        destination,
                        card_instance_id,
                        outcomes,
                    )?;
                } else if let Some(aura_id) = target_aura_instance_id.as_ref() {
                    self.apply_teleport_aura_one_diagonal(
                        aura_id,
                        *ally_destination_cells,
                        card_instance_id,
                        outcomes,
                    )?;
                } else {
                    return Err(GameError::IllegalAction);
                }
            }
            MagicEffect::LureEnemyMinionOneStepCloser => {
                if let (Some(ally), Some(enemy), Some(destination)) =
                    (ally.as_ref(), tempted_enemy.as_ref(), *tempted_destination)
                {
                    let from = self.unit_target_location(enemy)?;
                    let to = self.move_unit_target_to(enemy, destination, outcomes)?;
                    let ally_instance_id = ally.instance_id().clone();
                    let enemy_instance_id = enemy.instance_id().clone();
                    let enemy_seat = enemy.seat();
                    let source_instance_id = card_instance_id.clone();
                    let path = if to == from {
                        vec![from]
                    } else {
                        vec![from, to]
                    };
                    outcomes.push("unit-lured", || {
                        json!({
                            "allyInstanceId": ally_instance_id,
                            "from": from,
                            "path": path,
                            "seat": enemy_seat,
                            "sourceInstanceId": source_instance_id,
                            "steps": path.len() - 1,
                            "targetInstanceId": enemy_instance_id,
                            "to": to,
                        })
                    });
                    self.settle_region_occupancy(outcomes)?;
                    self.settle_nearby_enemy_stealth(outcomes)?;
                    self.settle_static_power_deaths(outcomes)?;
                }
            }
            MagicEffect::FightAllyWithAdjacentEnemy => {
                let Some((pending, warded_target_index)) = duel else {
                    return Err(GameError::IllegalAction);
                };
                if let Some(target_index) = warded_target_index {
                    let target = &mut self.position.units[target_index];
                    target.warded = false;
                    outcomes.push("ward-broken", || {
                        json!({
                            "instanceId": target.card.instance_id,
                            "seat": target.controller,
                        })
                    });
                } else {
                    let combatants = pending.combatants.clone();
                    self.position.pending_combat = Some(pending);
                    self.begin_fight(combatants, outcomes)?;
                }
            }
            MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(_) => {
                let entries = token_units
                    .into_iter()
                    .map(|token| TokenEntryContinuation {
                        seat,
                        token,
                        source_instance_id: card_instance_id.clone(),
                        mana_paid: 0,
                    })
                    .collect();
                let mut steps = vec![ResolutionContinuation::TokenEntries(entries)];
                steps.push(ResolutionContinuation::MagicResolved {
                    resolution: DeferredMagicResolved {
                        card_id: compact_card_id,
                        instance_id: card_instance_id.clone(),
                        owner,
                    },
                    held_card: held_magic.take(),
                });
                self.continue_resolution(ResolutionContinuation::Sequence(steps), outcomes)?;
                self.position.state_version += 1;
                return Ok(());
            }
            MagicEffect::BurrowAllMinionsAndArtifactsAtTargetLandSite => {
                let Some(Location {
                    cell,
                    region: Region::Surface,
                }) = target_location
                else {
                    return Err(GameError::IllegalAction);
                };
                // Every surface occupant of the land cell is burrowed. A 2x2 that also
                // covers Water is still at this site; occupancy then kills the illegal
                // underground footprint instead of leaving the minion unharmed.
                let mut minions = self
                    .position
                    .units
                    .iter()
                    .filter(|unit| {
                        unit.region == Region::Surface && Self::unit_occupies_cell(unit, *cell)
                    })
                    .map(|unit| (unit.card.instance_id.clone(), unit.controller))
                    .collect::<Vec<_>>();
                minions.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let burrowing_minion_ids: std::collections::HashSet<_> = minions
                    .iter()
                    .map(|(instance_id, _)| instance_id.clone())
                    .collect();
                let mut artifacts = self
                    .position
                    .artifacts
                    .iter()
                    .filter_map(|artifact| {
                        let location = self.artifact_location(artifact).ok()?;
                        (location.cell == *cell && location.region == Region::Surface).then_some((
                            artifact.card.instance_id.clone(),
                            artifact.card.owner,
                            artifact.bearer().cloned(),
                        ))
                    })
                    .collect::<Vec<_>>();
                artifacts.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                for (instance_id, _) in &minions {
                    self.position
                        .units
                        .iter_mut()
                        .find(|unit| unit.card.instance_id == *instance_id)
                        .ok_or(GameError::IllegalAction)?
                        .region = Region::Underground;
                }
                for (instance_id, _, bearer) in &artifacts {
                    let stays_carried = bearer.as_ref().is_some_and(|bearer| {
                        matches!(
                            bearer,
                            UnitTarget::Minion { instance_id: bearer_id, .. }
                                if burrowing_minion_ids.contains(bearer_id)
                        )
                    });
                    if stays_carried {
                        continue;
                    }
                    let artifact_index = self
                        .position
                        .artifacts
                        .iter()
                        .position(|artifact| artifact.card.instance_id == *instance_id)
                        .ok_or(GameError::IllegalAction)?;
                    self.position.artifacts[artifact_index].placement = ArtifactPlacement::Loose {
                        location: *cell,
                        region: Region::Underground,
                    };
                }
                let mut burrow_outcomes: Vec<(IdentityHash, BurrowOutcome)> = minions
                    .into_iter()
                    .map(|(instance_id, seat)| {
                        (
                            instance_id.clone(),
                            BurrowOutcome::Minion { instance_id, seat },
                        )
                    })
                    .chain(artifacts.into_iter().map(|(instance_id, owner, _)| {
                        (
                            instance_id.clone(),
                            BurrowOutcome::Artifact { instance_id, owner },
                        )
                    }))
                    .collect();
                burrow_outcomes.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                for (_, outcome) in burrow_outcomes {
                    match outcome {
                        BurrowOutcome::Minion {
                            instance_id,
                            seat: target_seat,
                        } => outcomes.push("minion-burrowed", || {
                            json!({
                                "cell": cell,
                                "instanceId": instance_id,
                                "seat": target_seat,
                                "sourceInstanceId": card_instance_id,
                            })
                        }),
                        BurrowOutcome::Artifact { instance_id, owner } => {
                            outcomes.push("artifact-burrowed", || {
                                json!({
                                    "cell": cell,
                                    "instanceId": instance_id,
                                    "owner": owner,
                                    "sourceInstanceId": card_instance_id,
                                })
                            });
                        }
                    }
                }
            }
            MagicEffect::BurrowTargetMinionOrArtifact => {
                if let Some(artifact_instance_id) = target_artifact_instance_id {
                    let artifact_index = self
                        .position
                        .artifacts
                        .iter()
                        .position(|artifact| artifact.card.instance_id == *artifact_instance_id)
                        .ok_or(GameError::IllegalAction)?;
                    let location =
                        self.artifact_location(&self.position.artifacts[artifact_index])?;
                    let can_move = location.region == Region::Surface
                        && self.surface_location_exists(location.cell)
                        && !self.is_water_site(location.cell);
                    if can_move {
                        let cell = location.cell;
                        let owner = self.position.artifacts[artifact_index].card.owner;
                        self.position.artifacts[artifact_index].placement =
                            ArtifactPlacement::Loose {
                                location: cell,
                                region: Region::Underground,
                            };
                        outcomes.push("artifact-burrowed", || {
                            json!({
                                "cell": cell,
                                "instanceId": artifact_instance_id,
                                "owner": owner,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                    }
                } else {
                    self.apply_burrow_from_magic_target(
                        target.as_ref(),
                        seat,
                        card_instance_id,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::BurrowTargetAdjacentMinion => {
                self.apply_burrow_from_magic_target(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::SubmergeTargetMinion => {
                self.apply_submerge_from_magic_target(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::AllySubmergesTargetNearbyMinion => {
                if ally.is_none() {
                    return Err(GameError::IllegalAction);
                }
                self.apply_submerge_from_magic_target(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::DamageRandomUnitAtLocation(amount) => {
                let location = target_location.ok_or(GameError::IllegalAction)?;
                let candidates = self.units_at_location(location);
                if !candidates.is_empty() {
                    let index = if let Some(forced) = forced_random_outcome {
                        candidates
                            .iter()
                            .position(|(instance_id, ..)| instance_id == forced)
                            .ok_or(GameError::IllegalAction)?
                    } else {
                        draw_index(
                            &mut self.position.prng,
                            candidates.len(),
                            "magic_random_unit_at_location",
                            "unit_index_candidate",
                            random_draws,
                        )?
                    };
                    let (target_instance_id, target_kind, target_seat) = candidates[index].clone();
                    let allocated = u16::from(amount);
                    outcomes.push("magic-damage-allocated", || {
                        json!({
                            "amount": allocated,
                            "sourceInstanceId": card_instance_id,
                            "targetInstanceId": target_instance_id,
                        })
                    });
                    self.damage_unit_and_settle_deaths(
                        &(target_instance_id, target_kind, target_seat),
                        allocated,
                        UnitDamageSource {
                            origin: magic_origin,
                            current_power: 0,
                            lethal: false,
                        },
                        outcomes,
                    )?;
                }
            }
            MagicEffect::GainControlOfTargetNearbyMinion => {
                self.apply_minion_control_change(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    None,
                    true,
                    outcomes,
                )?;
            }
            MagicEffect::GainControlOfTargetEnemyMinionThisTurn => {
                self.apply_minion_control_change(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    Some(TemporaryControlExpiry::EndPhase),
                    true,
                    outcomes,
                )?;
            }
            MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost => {
                let transferred = self.apply_minion_control_change(
                    target.as_ref(),
                    seat,
                    card_instance_id,
                    Some(TemporaryControlExpiry::UntilStealthLost),
                    true,
                    outcomes,
                )?;
                if transferred {
                    let instance_id = target
                        .as_ref()
                        .ok_or(GameError::IllegalAction)?
                        .instance_id()
                        .clone();
                    self.apply_grant_stealth_minion(
                        &instance_id,
                        seat,
                        card_instance_id,
                        outcomes,
                    )?;
                    self.apply_tap_minion(&instance_id, seat, seat, card_instance_id, outcomes)?;
                }
            }
            MagicEffect::ReturnTargetMinionToOwnerHand => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                let index = self
                    .position
                    .units
                    .iter()
                    .position(|unit| {
                        unit.card.instance_id == *instance_id && unit.controller == *target_seat
                    })
                    .ok_or(GameError::IllegalAction)?;
                // A Ward absorbs the bounce outright, even when its own controller casts the Magic.
                if self.position.units[index].warded {
                    self.position.units[index].warded = false;
                    outcomes.push(
                        "ward-broken",
                        || json!({ "instanceId": instance_id, "seat": target_seat }),
                    );
                } else {
                    if self.position.units[index].death_marked {
                        return Err(GameError::UnsupportedMechanic(
                            "return would move a death-marked minion".to_owned(),
                        ));
                    }
                    let unit = self.position.units.remove(index);
                    let card_id = self.rules.cards[usize::from(unit.card.card_id.0)]
                        .id
                        .clone();
                    let owner = unit.card.owner;
                    let token = unit.card.source == CardSource::Token;
                    let fell_at = Location {
                        cell: unit.location,
                        region: unit.region,
                    };
                    let controller = unit.controller;
                    self.release_carried_artifacts(
                        UnitKind::Minion,
                        controller,
                        instance_id,
                        fell_at,
                        outcomes,
                    );
                    if token {
                        outcomes.push("minion-banished", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                            })
                        });
                    } else {
                        self.position.players[seat_index(owner)]
                            .hand_spellbook
                            .push(unit.card);
                        outcomes.push("minion-returned-to-hand", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                                "seat": owner,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                    }
                    self.revert_source_bound_controls(outcomes)?;
                    self.settle_static_power_deaths(outcomes)?;
                }
            }
            MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps => {
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                if !self.is_water_site(target_location.cell) {
                    return Err(GameError::IllegalAction);
                }
                let mut victims = Vec::new();
                for unit in &self.position.units {
                    if !Self::unit_occupies_cell(unit, target_location.cell) {
                        continue;
                    }
                    let CardFacts::Minion(_) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return Err(GameError::IllegalAction);
                    };
                    victims.push((
                        unit.card.instance_id.clone(),
                        unit.controller,
                        unit.card.owner,
                        self.rules.cards[usize::from(unit.card.card_id.0)]
                            .id
                            .clone(),
                    ));
                }
                victims.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let mut dead_minions = Vec::new();
                for (instance_id, target_seat, owner, card_id) in victims {
                    let unit = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == instance_id && unit.controller == target_seat
                        })
                        .ok_or(GameError::IllegalAction)?;
                    if unit.death_marked {
                        continue;
                    }
                    if unit.warded {
                        unit.warded = false;
                        outcomes.push(
                            "ward-broken",
                            || json!({ "instanceId": instance_id, "seat": target_seat }),
                        );
                    } else {
                        outcomes.push("minion-killed", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                                "seat": target_seat,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                        dead_minions.push(instance_id);
                    }
                }
                if !dead_minions.is_empty() {
                    self.begin_minion_deaths(
                        &dead_minions,
                        &[],
                        Phase::Main,
                        self.position.active_seat,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps => {
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                let mut victims = Vec::new();
                for unit in &self.position.units {
                    if unit.region != target_location.region
                        || !Self::unit_occupies_cell(unit, target_location.cell)
                    {
                        continue;
                    }
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        continue;
                    };
                    if facts.demon || facts.undead {
                        victims.push(unit.card.instance_id.clone());
                    }
                }
                victims.sort_unstable();
                if !victims.is_empty() {
                    self.banish_units(&victims, outcomes)?;
                }
            }
            MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps => {
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                let mut victims = Vec::new();
                for unit in &self.position.units {
                    if unit.region != target_location.region
                        || !Self::unit_occupies_cell(unit, target_location.cell)
                    {
                        continue;
                    }
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return Err(GameError::IllegalAction);
                    };
                    if facts.mortal {
                        victims.push((
                            unit.card.instance_id.clone(),
                            unit.controller,
                            unit.card.owner,
                            self.rules.cards[usize::from(unit.card.card_id.0)]
                                .id
                                .clone(),
                        ));
                    }
                }
                victims.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let mut dead_minions = Vec::new();
                for (instance_id, target_seat, owner, card_id) in victims {
                    let unit = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == instance_id && unit.controller == target_seat
                        })
                        .ok_or(GameError::IllegalAction)?;
                    if unit.warded {
                        unit.warded = false;
                        outcomes.push(
                            "ward-broken",
                            || json!({ "instanceId": instance_id, "seat": target_seat }),
                        );
                    } else {
                        outcomes.push("minion-killed", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                                "seat": target_seat,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                        dead_minions.push(instance_id);
                    }
                }
                if !dead_minions.is_empty() {
                    self.begin_minion_deaths(
                        &dead_minions,
                        &[],
                        Phase::Main,
                        self.position.active_seat,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps => {
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                let mut victims = Vec::new();
                for unit in &self.position.units {
                    if unit.region != target_location.region
                        || !Self::unit_occupies_cell(unit, target_location.cell)
                    {
                        continue;
                    }
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return Err(GameError::IllegalAction);
                    };
                    if facts.undead {
                        victims.push((
                            unit.card.instance_id.clone(),
                            unit.controller,
                            unit.card.owner,
                            self.rules.cards[usize::from(unit.card.card_id.0)]
                                .id
                                .clone(),
                        ));
                    }
                }
                victims.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                let mut artifact_ids: Vec<IdentityHash> = self
                    .position
                    .artifacts
                    .iter()
                    .filter_map(|artifact| {
                        let location = self.artifact_location(artifact).ok()?;
                        (location == target_location).then(|| artifact.card.instance_id.clone())
                    })
                    .collect();
                artifact_ids.sort_unstable();
                let mut dead_minions = Vec::new();
                for (instance_id, target_seat, owner, card_id) in victims {
                    let unit = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| {
                            unit.card.instance_id == instance_id && unit.controller == target_seat
                        })
                        .ok_or(GameError::IllegalAction)?;
                    if unit.death_marked {
                        continue;
                    }
                    if unit.warded {
                        unit.warded = false;
                        outcomes.push(
                            "ward-broken",
                            || json!({ "instanceId": instance_id, "seat": target_seat }),
                        );
                    } else {
                        outcomes.push("minion-killed", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                                "seat": target_seat,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                        dead_minions.push(instance_id);
                    }
                }
                for instance_id in &artifact_ids {
                    self.destroy_artifact_without_settlement(
                        instance_id,
                        card_instance_id,
                        outcomes,
                    )?;
                }
                dead_minions.extend(self.static_power_death_ids()?);
                dead_minions.sort_unstable();
                dead_minions.dedup();
                if !dead_minions.is_empty() {
                    self.begin_minion_deaths(
                        &dead_minions,
                        &[],
                        Phase::Main,
                        self.position.active_seat,
                        outcomes,
                    )?;
                }
            }
            MagicEffect::KillTargetMinion | MagicEffect::KillTargetWoundedMinion => {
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
                    .find(|unit| {
                        unit.card.instance_id == *instance_id && unit.controller == *target_seat
                    })
                    .ok_or(GameError::IllegalAction)?;
                // Marked occurrences already have their single destruction wave.
                if !unit.death_marked {
                    if unit.warded {
                        // Ward replaces the kill even when its own controller casts the Magic.
                        unit.warded = false;
                        outcomes.push(
                            "ward-broken",
                            || json!({ "instanceId": instance_id, "seat": target_seat }),
                        );
                    } else {
                        let card_id = self.rules.cards[usize::from(unit.card.card_id.0)]
                            .id
                            .clone();
                        let owner = unit.card.owner;
                        outcomes.push("minion-killed", || {
                            json!({
                                "cardId": card_id,
                                "instanceId": instance_id,
                                "owner": owner,
                                "seat": target_seat,
                                "sourceInstanceId": card_instance_id,
                            })
                        });
                        self.begin_minion_deaths(
                            std::slice::from_ref(instance_id),
                            &[],
                            Phase::Main,
                            self.position.active_seat,
                            outcomes,
                        )?;
                    }
                }
            }
            MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged => {
                let Some(UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }) = target
                else {
                    return Err(GameError::IllegalAction);
                };
                self.apply_disable_minion_until_damaged(
                    instance_id,
                    *target_seat,
                    seat,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(amount) => {
                let target_artifact_instance_id = target_artifact_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_destroy_own_artifact_at_location_for_area_damage(
                    seat,
                    target_artifact_instance_id,
                    *target_location,
                    amount,
                    (card_instance_id, magic_origin),
                    outcomes,
                )?;
            }
            MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps => {
                let target_location = target_location.ok_or(GameError::IllegalAction)?;
                let mut artifact_ids: Vec<IdentityHash> = self
                    .position
                    .artifacts
                    .iter()
                    .filter_map(|artifact| {
                        let location = self.artifact_location(artifact).ok()?;
                        (location == target_location).then(|| artifact.card.instance_id.clone())
                    })
                    .collect();
                artifact_ids.sort_unstable();
                let mut aura_ids: Vec<IdentityHash> = self
                    .position
                    .auras
                    .iter()
                    .filter(|aura| aura.cells.contains(&target_location.cell))
                    .map(|aura| aura.card.instance_id.clone())
                    .collect();
                aura_ids.sort_unstable();
                for instance_id in &artifact_ids {
                    self.apply_destroy_target_artifact(instance_id, card_instance_id, outcomes)?;
                }
                for instance_id in &aura_ids {
                    self.apply_destroy_target_aura(instance_id, card_instance_id, outcomes)?;
                }
            }
            MagicEffect::DestroyTargetSite => {
                let cell = target_location.ok_or(GameError::IllegalAction)?.cell;
                let target_site_instance_id = target_site_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_destroy_target_site(
                    cell,
                    target_site_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::ReturnTargetSiteToOwnerHand => {
                let cell = target_location.ok_or(GameError::IllegalAction)?.cell;
                let target_site_instance_id = target_site_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_return_target_site_to_owner_hand(
                    cell,
                    target_site_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::DestroyTargetArtifact => {
                let target_artifact_instance_id = target_artifact_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_destroy_target_artifact(
                    target_artifact_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::ReturnTargetArtifactToOwnerHand => {
                let target_artifact_instance_id = target_artifact_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_return_target_artifact_to_owner_hand(
                    target_artifact_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::DestroyTargetAura => {
                let target_aura_instance_id = target_aura_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_destroy_target_aura(
                    target_aura_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::ReturnTargetAuraToOwnerHand => {
                let target_aura_instance_id = target_aura_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                self.apply_return_target_aura_to_owner_hand(
                    target_aura_instance_id,
                    card_instance_id,
                    outcomes,
                )?;
            }
            MagicEffect::DestroyTargetSiteWithDamageGrid(grid) => {
                let cell = target_location.ok_or(GameError::IllegalAction)?.cell;
                let target_site_instance_id = target_site_instance_id
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                let target_site = self.position.sites[cell.index()]
                    .as_ref()
                    .filter(|site| site.card.instance_id == *target_site_instance_id)
                    .cloned();
                if target_site.is_none()
                    && self.position.rubble[cell.index()].as_ref() != Some(target_site_instance_id)
                {
                    return Err(GameError::IllegalAction);
                }
                let site_warded = if target_site.is_some() {
                    self.consume_site_ward(cell, target_site_instance_id, outcomes)?
                } else {
                    false
                };
                if site_warded {
                    outcomes.push("site-destruction-prevented", || {
                        let mut payload = json!({
                            "cell": cell,
                            "instanceId": target_site_instance_id,
                            "sourceInstanceId": card_instance_id,
                        });
                        if let Some(site) = &target_site {
                            payload["owner"] = json!(site.card.owner);
                        }
                        payload
                    });
                } else {
                    // Rubble is already destroyed, and a protected site survives its own crater.
                    let target_protected = target_site.as_ref().is_some_and(|site| {
                        matches!(
                            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                            CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
                        ) && !self.site_abilities_lost(cell)
                    });
                    let targets = self.site_grid_damage_targets(cell, grid);
                    let statuses = targets
                        .iter()
                        .map(|(instance_id, kind, seat, _)| {
                            self.unit_damage_status(*kind, *seat, instance_id)
                        })
                        .collect::<Result<Vec<_>, GameError>>()?;
                    outcomes.push(
                        if target_protected {
                            "site-destruction-prevented"
                        } else {
                            "site-destroyed"
                        },
                        || {
                            let mut payload = json!({
                                "cell": cell,
                                "instanceId": target_site_instance_id,
                                "sourceInstanceId": card_instance_id,
                            });
                            if let Some(site) = &target_site {
                                payload["owner"] = json!(site.card.owner);
                            }
                            payload
                        },
                    );
                    for (instance_id, _, _, amount) in &targets {
                        outcomes.push("magic-damage-allocated", || {
                            json!({
                                "amount": amount,
                                "sourceInstanceId": card_instance_id,
                                "targetInstanceId": instance_id,
                            })
                        });
                    }
                    let mut dead_minions = Vec::new();
                    let mut defeated_avatars = Vec::new();
                    for ((instance_id, kind, target_seat, amount), status) in
                        targets.into_iter().zip(statuses)
                    {
                        let damage = self.apply_simple_damage_with_status(
                            kind,
                            target_seat,
                            &instance_id,
                            amount,
                            UnitDamageSource {
                                origin: magic_origin,
                                current_power: 0,
                                lethal: false,
                            },
                            status,
                            outcomes,
                        )?;
                        if damage.lethal_damage_dealt {
                            dead_minions.push(instance_id);
                        }
                        if damage.avatar_defeated && !defeated_avatars.contains(&target_seat) {
                            defeated_avatars.push(target_seat);
                        }
                    }
                    if let Some(site) = target_site.filter(|_| !target_protected) {
                        let (cards, rubble) =
                            self.destroy_sites_into_rubble(vec![(cell, site)], card_instance_id)?;
                        for card in cards {
                            self.position.players[seat_index(card.owner)]
                                .cemetery
                                .push(card);
                        }
                        for (rubble_cell, instance_id) in rubble {
                            outcomes.push("rubble-created", || {
                                json!({
                                    "cell": rubble_cell,
                                    "instanceId": instance_id,
                                    "sourceInstanceId": card_instance_id,
                                })
                            });
                        }
                    }
                    self.settle_lost_ability_marks_without_settlement(outcomes)?;
                    self.settle_nearby_enemy_stealth_without_settlement(outcomes)?;
                    let DamageCasualties {
                        minions: dead_minions,
                        avatars: defeated_avatars,
                    } = self.finish_damage_group(dead_minions, defeated_avatars)?;
                    let raw = self.region_settlement_removals();
                    let (raw_deaths, raw_banishments) = &raw;
                    if !raw_deaths.is_empty()
                        && (!raw_banishments.is_empty()
                            || self.position.units.iter().any(|unit| unit.death_marked))
                    {
                        return Err(GameError::UnsupportedMechanic(
                            "mixed regional settlement during marked minion work".to_owned(),
                        ));
                    }
                    if (!dead_minions.is_empty() || !raw_deaths.is_empty())
                        && !raw_banishments.is_empty()
                    {
                        return Err(GameError::UnsupportedMechanic(
                            "site crater overlaps minion death or marked exit".to_owned(),
                        ));
                    }
                    let (mut region_deaths, banishments) =
                        self.collect_region_settlement_removals(outcomes, raw);
                    for instance_id in dead_minions {
                        if !region_deaths.contains(&instance_id) {
                            region_deaths.push(instance_id);
                        }
                    }
                    if !region_deaths.is_empty()
                        && (!banishments.is_empty()
                            || self.position.units.iter().any(|unit| unit.death_marked))
                    {
                        return Err(GameError::UnsupportedMechanic(
                            "site crater overlaps minion death or marked exit".to_owned(),
                        ));
                    }
                    let mut banished = Vec::new();
                    self.banish_units(&banishments, &mut OutcomeLog::Record(&mut banished))?;
                    let deaths_start = outcomes.len();
                    if !region_deaths.is_empty() || !defeated_avatars.is_empty() {
                        self.begin_minion_deaths(
                            &region_deaths,
                            &defeated_avatars,
                            Phase::Main,
                            self.position.active_seat,
                            outcomes,
                        )?;
                    }
                    outcomes.splice_before_game_end(deaths_start, banished);
                }
            }
            // Compiled entries have already transferred ownership to the common runner.
            MagicEffect::Program(_)
            | MagicEffect::SummonTokenToAlliedMinionThenDrawSpell(_)
            | MagicEffect::GrantStealthToTargetMinion
            | MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell
            | MagicEffect::GrantChargeToAllyThisTurn
            | MagicEffect::GrantFirstStrikeToAllyThisTurn
            | MagicEffect::GrantMovementOneToAllyThisTurnThenDrawSpell
            | MagicEffect::GrantPowerTwoToAllyThisTurn
            | MagicEffect::GrantPowerTwoToAllyThisTurnThenDrawSpell
            | MagicEffect::DisableTargetNearbyMinionUntilNextTurn
            | MagicEffect::DamageTargetUnit { .. }
            | MagicEffect::TapTargetMinion
            | MagicEffect::UntapTargetMinion
            | MagicEffect::DrawSites(_)
            | MagicEffect::DrawSpells(_)
            | MagicEffect::DamageEachAbovegroundMinionOne
            | MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(_) => {
                return Err(GameError::IllegalAction);
            }
            // Chained Magic resolves through its own pending decision instead.
            MagicEffect::DamageChainNearbyUnits => return Err(GameError::IllegalAction),
        }
        if holds_magic_for_destroy_cohort {
            self.continue_resolution(
                ResolutionContinuation::MagicResolved {
                    resolution: DeferredMagicResolved {
                        card_id: compact_card_id,
                        instance_id: card_instance_id.clone(),
                        owner,
                    },
                    held_card: held_magic.take(),
                },
                outcomes,
            )?;
            self.position.state_version += 1;
            return Ok(());
        }
        if !leap_attack && !blink && !raising {
            if let Some(pending) = &mut self.position.pending_deathrites {
                pending.deferred_magic_resolved = Some(DeferredMagicResolved {
                    card_id: compact_card_id,
                    instance_id: card_instance_id.clone(),
                    owner,
                });
            } else {
                let resolved_start = outcomes.len();
                outcomes.push("magic-resolved", || {
                    json!({
                        "cardId": card_id,
                        "instanceId": card_instance_id,
                        "owner": owner,
                    })
                });
                outcomes.move_tail_before_completion(resolved_start);
            }
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_ally_takes_up_to_two_steps(
        &mut self,
        ally: &UnitTarget,
        destination: Location,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let from = self.unit_target_location(ally)?;
        let stepped_to = self.move_unit_target_to(ally, destination, outcomes)?;
        if stepped_to != from {
            let instance_id = ally.instance_id().clone();
            let ally_seat = ally.seat();
            let source_instance_id = source_instance_id.clone();
            let steps = minimum_cardinal_distance(&[from.cell], &[stepped_to.cell]);
            outcomes.push("unit-stepped", || {
                json!({
                    "from": from,
                    "instanceId": instance_id,
                    "seat": ally_seat,
                    "sourceInstanceId": source_instance_id,
                    "steps": steps,
                    "to": stepped_to,
                })
            });
        }
        self.settle_region_occupancy(outcomes)?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        self.settle_static_power_deaths(outcomes)?;
        Ok(())
    }

    pub(super) fn apply_leap_attack(
        &mut self,
        leap: LeapAttackRequest<'_>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let LeapAttackRequest {
            ally,
            card_id,
            card_instance_id,
            destination,
            owner,
            seat,
            strike_location,
        } = leap;
        let from = self.unit_target_location(ally)?;
        let stepped_to = self.move_unit_target_to(ally, destination, outcomes)?;
        if stepped_to != from {
            let instance_id = ally.instance_id().clone();
            let ally_seat = ally.seat();
            let source_instance_id = card_instance_id.clone();
            outcomes.push("unit-stepped", || {
                json!({
                    "from": from,
                    "instanceId": instance_id,
                    "seat": ally_seat,
                    "sourceInstanceId": source_instance_id,
                    "steps": 1,
                    "to": stepped_to,
                })
            });
        }
        self.settle_region_occupancy(outcomes)?;
        self.settle_nearby_enemy_stealth(outcomes)?;
        self.settle_static_power_deaths(outcomes)?;
        let continuation = LeapAttackContinuation {
            ally: ally.clone(),
            card_id: card_id.to_owned(),
            instance_id: card_instance_id.clone(),
            owner,
            strike_location: strike_location.unwrap_or(stepped_to),
        };
        if let Some(pending) = &mut self.position.pending_deathrites {
            pending.continuation = Some(ResolutionContinuation::LeapAttack(continuation));
            pending.return_decision_seat = seat;
            pending.return_phase = Phase::Main;
            return Ok(());
        }
        self.finish_leap_attack(&continuation, outcomes)
    }

    pub(super) fn apply_teleport_artifact_one_diagonal(
        &mut self,
        artifact_instance_id: &IdentityHash,
        destination: Location,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let artifact = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let from = self.artifact_location(artifact)?;
        if from == destination {
            return Ok(());
        }
        let artifact = self
            .position
            .artifacts
            .iter_mut()
            .find(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        artifact.placement = ArtifactPlacement::Loose {
            location: destination.cell,
            region: destination.region,
        };
        let instance_id = artifact_instance_id.clone();
        let source_instance_id = source_instance_id.clone();
        outcomes.push("artifact-teleported", || {
            json!({
                "from": from,
                "instanceId": instance_id,
                "sourceInstanceId": source_instance_id,
                "to": destination,
            })
        });
        self.settle_static_power_deaths(outcomes)?;
        Ok(())
    }

    pub(super) fn apply_teleport_aura_one_diagonal(
        &mut self,
        aura_instance_id: &IdentityHash,
        destination_cells: Option<SquareArea>,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let destination = destination_cells.ok_or(GameError::IllegalAction)?;
        let aura = self
            .position
            .auras
            .iter_mut()
            .find(|aura| aura.card.instance_id == *aura_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let from = aura.cells.clone();
        if from.as_slice() == destination.as_slice() {
            return Ok(());
        }
        aura.cells = destination.to_vec();
        if let Some(area) = self
            .position
            .immobile_areas
            .iter_mut()
            .find(|area| area.source_instance_id == *aura_instance_id)
        {
            area.cells = destination.iter().copied().collect();
        }
        let instance_id = aura_instance_id.clone();
        let source_instance_id = source_instance_id.clone();
        outcomes.push("aura-moved", || {
            json!({
                "cells": destination,
                "from": from,
                "instanceId": instance_id,
                "sourceInstanceId": source_instance_id,
            })
        });
        Ok(())
    }

    pub(super) fn apply_ally_teleport(
        &mut self,
        ally: &UnitTarget,
        target_location: Location,
        destination_cells: Option<SquareArea>,
        target_site_instance_id: Option<&IdentityHash>,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let from = self.unit_target_location(ally)?;
        let occupied = self.unit_target_occupied_cells(ally)?.to_vec();
        let destination = destination_cells.map_or(target_location, |cells| Location {
            cell: cells[0],
            region: target_location.region,
        });
        let arrival =
            destination_cells.map_or_else(|| vec![destination.cell], |cells| cells.to_vec());
        let stays = from.region == destination.region
            && occupied.len() == arrival.len()
            && occupied
                .iter()
                .zip(arrival.iter())
                .all(|(left, right)| left == right);
        if stays {
            return Ok(());
        }
        let to = self.move_unit_target_to(ally, destination, outcomes)?;
        let instance_id = ally.instance_id().clone();
        let ally_seat = ally.seat();
        outcomes.push("unit-teleported", || {
            let mut payload = json!({
                "from": from,
                "seat": ally_seat,
                "sourceInstanceId": source_instance_id,
                "targetInstanceId": instance_id,
                "to": to,
            });
            if let Some(site_instance_id) = &target_site_instance_id {
                payload["targetSiteInstanceId"] = json!(site_instance_id);
            }
            if let Some(cells) = destination_cells {
                payload["cells"] = json!(cells);
            }
            payload
        });
        self.settle_region_occupancy(outcomes)?;
        self.settle_static_power_deaths(outcomes)?;
        Ok(())
    }

    pub(super) fn move_unit_target_to(
        &mut self,
        ally: &UnitTarget,
        destination: Location,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Location, GameError> {
        let from = self.unit_target_location(ally)?;
        if from == destination {
            return Ok(from);
        }
        match ally {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &mut self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                avatar.location = destination.cell;
            }
            UnitTarget::Minion { instance_id, seat } => {
                if !self
                    .position
                    .units
                    .iter()
                    .any(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                {
                    return Err(GameError::IllegalAction);
                }
                self.move_minion_to(instance_id, destination, None, outcomes)?;
            }
        }
        Ok(destination)
    }

    pub(super) fn finish_leap_attack(
        &mut self,
        continuation: &LeapAttackContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some() || !self.ally_remains(&continuation.ally) {
            Self::emit_leap_magic_resolved(continuation, outcomes);
            return Ok(());
        }
        let striker_kind = match continuation.ally {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        let striker_location = self.unit_target_location(&continuation.ally)?;
        let occupied = self.combatant_occupied_cells(
            striker_kind,
            continuation.ally.seat(),
            continuation.ally.instance_id(),
        )?;
        let can_occupy_strike = striker_location.region == continuation.strike_location.region
            && occupied.contains(&continuation.strike_location.cell);
        let disabled = match &continuation.ally {
            UnitTarget::Avatar { .. } => false,
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .is_some_and(|unit| self.minion_is_disabled(unit)),
        };
        let enemies = if can_occupy_strike && !disabled {
            self.enemies_occupying(
                other_seat(continuation.ally.seat()),
                continuation.strike_location,
            )
        } else {
            Vec::new()
        };
        if enemies.is_empty() {
            Self::emit_leap_magic_resolved(continuation, outcomes);
            return Ok(());
        }
        let strike = self.combatant_strike_stats(
            striker_kind,
            continuation.ally.seat(),
            continuation.ally.instance_id(),
        )?;
        self.resolve_effect_strikes(
            &EffectStrikes {
                source: continuation.ally.clone(),
                targets: enemies,
                strike,
                reveal_source: true,
                return_phase: Phase::Main,
                return_seat: self.position.active_seat,
            },
            outcomes,
        )?;
        let card_index = self
            .rules
            .cards
            .iter()
            .position(|definition| definition.id == continuation.card_id)
            .ok_or(GameError::IllegalAction)?;
        self.continue_resolution(
            ResolutionContinuation::MagicResolved {
                resolution: DeferredMagicResolved {
                    card_id: CardId(
                        u16::try_from(card_index).map_err(|_| GameError::IllegalAction)?,
                    ),
                    instance_id: continuation.instance_id.clone(),
                    owner: continuation.owner,
                },
                held_card: None,
            },
            outcomes,
        )?;
        Ok(())
    }

    pub(super) fn ally_remains(&self, ally: &UnitTarget) -> bool {
        match ally {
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
        }
    }

    pub(super) fn enemies_occupying(
        &self,
        enemy_seat: Seat,
        location: Location,
    ) -> Vec<UnitTarget> {
        let player = &self.position.players[seat_index(enemy_seat)];
        let mut enemies = Vec::new();
        if location.region == Region::Surface && player.avatar.location == location.cell {
            enemies.push(UnitTarget::Avatar {
                instance_id: player.avatar.card.instance_id.clone(),
                seat: enemy_seat,
            });
        }
        enemies.extend(
            self.position
                .units
                .iter()
                .filter(|unit| {
                    unit.controller == enemy_seat
                        && unit.region == location.region
                        && Self::unit_occupies_cell(unit, location.cell)
                })
                .map(|unit| UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: enemy_seat,
                }),
        );
        enemies.sort_unstable_by(|left, right| left.instance_id().cmp(right.instance_id()));
        enemies
    }

    /// Pays Blink's private draw once the teleport and any interrupting Deathrites are settled.
    pub(super) fn finish_blink(
        &mut self,
        continuation: &BlinkContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        if self.position.terminal.is_none() {
            self.apply_genesis_draws(
                continuation.seat,
                &continuation.instance_id,
                continuation.zone,
                1,
                outcomes,
            );
        }
        Self::emit_continuation_magic_resolved(
            &continuation.card_id,
            &continuation.instance_id,
            continuation.owner,
            outcomes,
        );
    }

    /// Completes a Magic whose own effect, not the shared cast tail, owns its resolution event.
    pub(super) fn emit_continuation_magic_resolved(
        card_id: &str,
        instance_id: &IdentityHash,
        owner: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let resolved_start = outcomes.len();
        outcomes.push("magic-resolved", || {
            json!({
                "cardId": card_id,
                "instanceId": instance_id,
                "owner": owner,
            })
        });
        outcomes.move_tail_before_completion(resolved_start);
    }

    pub(super) fn emit_leap_magic_resolved(
        continuation: &LeapAttackContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        Self::emit_continuation_magic_resolved(
            &continuation.card_id,
            &continuation.instance_id,
            continuation.owner,
            outcomes,
        );
    }

    /// Resolves an interrupted Magic that the terminal result denied its own continuation.
    pub(super) fn emit_interrupted_magic_resolved(
        &mut self,
        continuation: Option<&ResolutionContinuation>,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let resolution = match continuation {
            Some(ResolutionContinuation::TriggerBatch(pending)) => {
                self.emit_interrupted_magic_resolved(pending.continuation.as_ref(), outcomes);
                return;
            }
            Some(ResolutionContinuation::Sequence(steps)) => {
                for step in steps {
                    self.emit_interrupted_magic_resolved(Some(step), outcomes);
                }
                return;
            }
            Some(ResolutionContinuation::MagicResolved {
                resolution,
                held_card,
            }) => {
                self.finish_magic_resolution(resolution, held_card.clone(), outcomes);
                return;
            }
            Some(ResolutionContinuation::Effect(frame)) => {
                self.finish_effect_frame((**frame).clone(), outcomes);
                return;
            }
            Some(ResolutionContinuation::Blink(blink)) => {
                (&blink.card_id, &blink.instance_id, blink.owner)
            }
            Some(ResolutionContinuation::LeapAttack(leap)) => {
                (&leap.card_id, &leap.instance_id, leap.owner)
            }
            _ => return,
        };
        Self::emit_continuation_magic_resolved(resolution.0, resolution.1, resolution.2, outcomes);
    }
}
