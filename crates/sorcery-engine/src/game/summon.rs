//! Summoning minions, Genesis and the effects applied to minions.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Chooses the Aramos-style random discard, honoring a committed Lucky Charm outcome.
    pub(super) fn choose_alternative_summon_discard(
        player: &PlayerPosition,
        prng: &mut PrngState,
        summon_card_instance_id: &IdentityHash,
        hand_index: usize,
        discard_candidate_count: usize,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(DeckZone, usize), GameError> {
        if let Some(forced) = forced_random_outcome {
            if let Some(index) = player
                .hand_atlas
                .iter()
                .position(|card| card.instance_id == *forced)
            {
                return Ok((DeckZone::Atlas, index));
            }
            if let Some(index) = player.hand_spellbook.iter().position(|card| {
                card.instance_id == *forced && card.instance_id != *summon_card_instance_id
            }) {
                return Ok((DeckZone::Spellbook, index));
            }
            return Err(GameError::IllegalAction);
        }
        let index = draw_index(
            prng,
            discard_candidate_count,
            "summon_random_card_discard_cost",
            "card_index_candidate",
            random_draws,
        )?;
        Ok(if index < player.hand_atlas.len() {
            (DeckZone::Atlas, index)
        } else {
            let spellbook_index = index - player.hand_atlas.len();
            (
                DeckZone::Spellbook,
                if spellbook_index >= hand_index {
                    spellbook_index + 1
                } else {
                    spellbook_index
                },
            )
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the closed summon transaction keeps caster validation, payment, and Genesis atomic"
    )]
    pub(super) fn apply_summon_minion_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
        forced_random_outcome: Option<&IdentityHash>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::SummonMinion {
            card_id,
            card_instance_id,
            caster_instance_id,
            cell,
            cells,
            mana_cost,
            payment_mode,
            region,
            sacrificed_minion_instance_ids,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        if self.position.phase == Phase::CemeterySummon {
            return self.apply_cemetery_summon_action(action, outcomes);
        }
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
        let CardFacts::Minion(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        if !self.spellcaster_can_cast(seat, caster_instance_id, facts.thresholds)
            || self.caster_refuses(caster_instance_id, facts.thresholds, facts.rarity)
        {
            return Err(GameError::IllegalAction);
        }
        let lance_count = facts.lance_count;
        let starts_stealthed = facts.stealth;
        let starts_warded = Self::facts_start_warded(facts);
        let Some(destination) =
            self.summon_destinations(seat, facts)
                .into_iter()
                .find(|destination| {
                    destination.cell == *cell
                        && destination.cells == *cells
                        && destination.region == *region
                })
        else {
            return Err(GameError::IllegalAction);
        };
        let sacrifices = sacrificed_minion_instance_ids
            .as_deref()
            .unwrap_or_default();
        if sacrificed_minion_instance_ids
            .as_ref()
            .is_some_and(Vec::is_empty)
        {
            return Err(GameError::IllegalAction);
        }
        let sacrifice_payment_matches = if sacrifices.is_empty() {
            false
        } else {
            let sacrifice_candidates =
                self.sacrifice_minions_at_summoning_location(seat, *cell, cells.as_ref());
            let useful_sacrifice_count = usize::try_from(destination.mana_cost.div_ceil(2))
                .unwrap_or(usize::MAX)
                .min(sacrifice_candidates.len());
            payment_mode.is_none()
                && facts.alternative_summon_payment
                    == Some(
                        AlternativeSummonPayment::SacrificeMinionAtSummoningLocationForManaDiscountTwo,
                    )
                && sacrifices.len() <= useful_sacrifice_count
                && sacrifices.windows(2).all(|pair| pair[0] < pair[1])
                && sacrifices
                    .iter()
                    .all(|instance_id| sacrifice_candidates.binary_search(instance_id).is_ok())
                && u64::try_from(sacrifices.len()).is_ok_and(|count| {
                    destination
                        .mana_cost
                        .saturating_sub(count.saturating_mul(2))
                        == *mana_cost
                })
                && *mana_cost <= self.spell_funds(seat)
        };
        let payment_matches = if sacrifices.is_empty() {
            match payment_mode {
                None => destination.mana_cost == *mana_cost && *mana_cost <= self.spell_funds(seat),
                Some(SummonPaymentMode::RandomCardDiscard) => {
                    *mana_cost == 0
                        && facts.alternative_summon_payment
                            == Some(AlternativeSummonPayment::DiscardRandomCardInsteadOfMana)
                }
            }
        } else {
            sacrifice_payment_matches
        };
        let discard_candidate_count =
            player.hand_atlas.len() + player.hand_spellbook.len().saturating_sub(1);
        if !payment_matches
            || (*payment_mode == Some(SummonPaymentMode::RandomCardDiscard)
                && discard_candidate_count == 0)
        {
            return Err(GameError::IllegalAction);
        }
        let next_air_thresholds_cast_this_turn = player
            .air_thresholds_cast_this_turn
            .map(|cast_air| {
                let added = u16::try_from(facts.thresholds.get(Element::Air))
                    .map_err(|_| GameError::IllegalAction)?;
                cast_air.checked_add(added).ok_or(GameError::IllegalAction)
            })
            .transpose()?;
        let discarded = if *payment_mode == Some(SummonPaymentMode::RandomCardDiscard) {
            Some(Self::choose_alternative_summon_discard(
                player,
                &mut self.position.prng,
                card_instance_id,
                hand_index,
                discard_candidate_count,
                random_draws,
                forced_random_outcome,
            )?)
        } else {
            None
        };
        let spell = self.position.players[player_index].hand_spellbook[hand_index].card_id;
        let paid_mana = self.pay_for_spell(
            seat,
            *mana_cost,
            (spell, card_instance_id),
            Some(*cell),
            outcomes,
        )?;
        let (card, discarded_card) = {
            let player = &mut self.position.players[player_index];
            let card = player.hand_spellbook.remove(hand_index);
            player.air_thresholds_cast_this_turn = next_air_thresholds_cast_this_turn;
            let discarded_card = discarded.map(|(zone, original_index)| {
                let discarded_card = match zone {
                    DeckZone::Atlas => player.hand_atlas.remove(original_index),
                    DeckZone::Spellbook => {
                        let index = if original_index > hand_index {
                            original_index - 1
                        } else {
                            original_index
                        };
                        player.hand_spellbook.remove(index)
                    }
                };
                (zone, discarded_card)
            });
            (card, discarded_card)
        };
        if let Some((zone, discarded_card)) = discarded_card {
            outcomes.push("card-discarded", || {
                json!({
                    "cardId": self.rules.cards[usize::from(discarded_card.card_id.0)].id,
                    "instanceId": discarded_card.instance_id,
                    "owner": discarded_card.owner,
                    "seat": seat,
                    "sourceInstanceId": card_instance_id,
                    "zone": match zone {
                        DeckZone::Atlas => "atlas",
                        DeckZone::Spellbook => "spellbook",
                    },
                })
            });
            self.position.players[player_index]
                .cemetery
                .push(discarded_card);
        }
        let caster_kind = caster_kind.ok_or(GameError::IllegalAction)?;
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
        let unit = SummonPlacement {
            card,
            controller: seat,
            lance_count: lance_count.unwrap_or(0),
            location: *cell,
            occupied_cells: *cells,
            region: region.map_or(Region::Surface, Region::from),
            stealthed: starts_stealthed,
            warded: starts_warded,
        }
        .into_unit();
        let unit = self.without_silenced_entry_marks(unit);
        let continuation = PaidSummonContinuation {
            caster,
            mana_paid: paid_mana,
            sacrificed_minion_instance_ids: sacrifices.to_vec(),
            unit,
        };
        self.position.state_version += 1;
        if !sacrifices.is_empty() {
            for instance_id in sacrifices {
                let sacrificed_unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                outcomes.push("minion-sacrificed", || {
                    json!({
                        "cardId": self.rules.cards[usize::from(sacrificed_unit.card.card_id.0)].id,
                        "instanceId": sacrificed_unit.card.instance_id,
                        "owner": sacrificed_unit.card.owner,
                        "seat": sacrificed_unit.controller,
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            return self.begin_minion_deaths_with_continuation(
                sacrifices,
                &[],
                Phase::Main,
                seat,
                Some(ResolutionContinuation::PaidSummon(continuation)),
                outcomes,
                None,
            );
        }
        self.finish_paid_summon(continuation, outcomes)
    }

    pub(super) fn finish_paid_summon(
        &mut self,
        continuation: PaidSummonContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.finish_summon(continuation, None, outcomes)
    }

    /// Places one summoned minion and resolves its Genesis.
    ///
    /// A `raised` placement carries the free summon a cemetery Magic still owed, so it skips the
    /// caster interaction a paid summon records and completes that Magic once the minion lands.
    pub(super) fn finish_summon(
        &mut self,
        continuation: PaidSummonContinuation,
        raised: Option<PendingCemeterySummon>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let PaidSummonContinuation {
            caster,
            mana_paid,
            sacrificed_minion_instance_ids: _,
            unit,
        } = continuation;
        let seat = unit.controller;
        let card_id = unit.card.card_id;
        let card_instance_id = unit.card.instance_id.clone();
        let card_owner = unit.card.owner;
        let caster_instance_id = caster.instance_id().clone();
        let caster_kind = match caster {
            UnitTarget::Avatar { .. } => UnitKind::Avatar,
            UnitTarget::Minion { .. } => UnitKind::Minion,
        };
        if raised.is_none()
            && (caster_kind == UnitKind::Avatar
                || self.position.units.iter().any(|candidate| {
                    candidate.controller == seat && candidate.card.instance_id == caster_instance_id
                }))
        {
            self.record_spellcast(caster_kind, seat, &caster_instance_id)?;
        }
        let cell = unit.location;
        let cells = unit.occupied_cells;
        let lance_count = unit.carried_lance_count;
        let CardFacts::Minion(_) = &self.rules.cards[usize::from(card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let mut unit = unit;
        unit.card.enter_realm()?;
        self.position.units.push(unit);
        outcomes.push("minion-summoned", || {
            let mut payload = json!({
                "cardId": self.rules.cards[usize::from(card_id.0)].id,
                "casterInstanceId": caster_instance_id,
                "cell": cell,
                "instanceId": card_instance_id,
                "manaPaid": mana_paid,
                "seat": seat,
            });
            if let Some(cells) = cells {
                payload["cells"] = json!(cells);
            }
            if let Some(raised) = &raised {
                payload["owner"] = json!(card_owner);
                payload["sourceInstanceId"] = json!(raised.source_magic_instance_id);
            }
            payload
        });
        self.disable_marked_arrival(&card_instance_id, outcomes)?;
        self.record_arrival(&card_instance_id)?;
        self.settle_continuous_control(outcomes)?;
        self.record_entry(&card_instance_id, &[])?;
        self.apply_summoned_minion_site_entry_effects(&card_instance_id, outcomes)?;
        let seat = self.settled_controller(seat, &card_instance_id);
        if lance_count > 0 {
            outcomes.push("lance-gained", || {
                json!({
                    "bearerInstanceId": card_instance_id,
                    "count": lance_count,
                    "sourceInstanceId": card_instance_id,
                })
            });
        }
        if self.rules.cards[usize::from(card_id.0)]
            .abilities
            .entry
            .is_some()
        {
            self.begin_entry_equipment(vec![(seat, card_instance_id, card_id)], false, outcomes)?;
        } else {
            self.apply_minion_genesis(seat, &card_instance_id, card_id, outcomes)?;
        }
        if let Some(raised) = raised {
            self.continue_resolution(
                ResolutionContinuation::MagicResolved {
                    resolution: DeferredMagicResolved {
                        card_id: raised.source_magic_card_id,
                        instance_id: raised.source_magic_instance_id,
                        owner: raised.source_magic_owner,
                    },
                    held_card: None,
                },
                outcomes,
            )?;
        }
        Ok(())
    }

    /// Names the caster a summon event credits.
    ///
    /// A raised minion only labels its caster, so the reference survives a spellcaster that left
    /// the realm between the cast and the placement it owed.
    pub(super) fn recorded_caster(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> UnitTarget {
        if self.position.players[seat_index(seat)]
            .avatar
            .card
            .instance_id
            == *caster_instance_id
        {
            UnitTarget::Avatar {
                instance_id: caster_instance_id.clone(),
                seat,
            }
        } else {
            UnitTarget::Minion {
                instance_id: caster_instance_id.clone(),
                seat,
            }
        }
    }

    /// Applies the free placement a cemetery Magic owes after its public random selection.
    pub(super) fn apply_cemetery_summon_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::SummonMinion {
            card_id,
            card_instance_id,
            caster_instance_id,
            cell,
            cells,
            mana_cost,
            payment_mode,
            region,
            sacrificed_minion_instance_ids,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let pending = self
            .position
            .pending_cemetery_summon
            .clone()
            .ok_or(GameError::IllegalAction)?;
        if pending.seat != seat
            || pending.card_instance_id != *card_instance_id
            || pending.caster_instance_id != *caster_instance_id
            || *mana_cost != 0
            || payment_mode.is_some()
            || sacrificed_minion_instance_ids.is_some()
        {
            return Err(GameError::IllegalAction);
        }
        let owner_index = seat_index(pending.card_owner);
        let cemetery_index = self.position.players[owner_index]
            .cemetery
            .iter()
            .position(|card| {
                card.instance_id == *card_instance_id
                    && self.rules.cards[usize::from(card.card_id.0)].id == card_id.as_str()
            })
            .ok_or(GameError::IllegalAction)?;
        let compact_card_id = self.position.players[owner_index].cemetery[cemetery_index].card_id;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(compact_card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let lance_count = facts.lance_count.unwrap_or(0);
        let starts_stealthed = facts.stealth;
        let starts_warded = Self::facts_start_warded(facts);
        let placeable = self
            .free_summon_destinations(seat, facts)
            .into_iter()
            .any(|destination| {
                destination.cell == *cell
                    && destination.cells == *cells
                    && destination.region == *region
            });
        if !placeable {
            return Err(GameError::IllegalAction);
        }
        let card = self.position.players[owner_index]
            .cemetery
            .remove(cemetery_index);
        let unit = SummonPlacement {
            card,
            controller: seat,
            lance_count,
            location: *cell,
            occupied_cells: *cells,
            region: region.map_or(Region::Surface, Region::from),
            stealthed: starts_stealthed,
            warded: starts_warded,
        }
        .into_unit();
        let unit = self.without_silenced_entry_marks(unit);
        let continuation = PaidSummonContinuation {
            caster: self.recorded_caster(seat, caster_instance_id),
            mana_paid: 0,
            sacrificed_minion_instance_ids: Vec::new(),
            unit,
        };
        self.position.pending_cemetery_summon = None;
        self.position.phase = Phase::Main;
        self.position.state_version += 1;
        self.finish_summon(continuation, Some(pending), outcomes)
    }

    pub(super) fn apply_minion_genesis(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        card_id: CardId,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let trigger = self.genesis_trigger(seat, source_instance_id, card_id)?;
        if trigger.is_none() && self.position.waiting_entries.is_empty() {
            return Ok(());
        }
        self.begin_genesis_triggers(trigger.into_iter().collect(), outcomes)
    }

    pub(super) fn apply_legacy_minion_genesis(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        card_id: CardId,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let genesis_disable_self_until_damaged = facts.genesis_disable_self_until_damaged;
        let genesis_draw_site = facts.genesis_draw_site;
        let genesis_draw_spells = facts.genesis_draw_spells;
        let genesis_heal_controller = facts.genesis_heal_controller;
        let genesis_lose_controller_life = facts.genesis_lose_controller_life;
        let genesis_damage_each_other_unit_here = facts.genesis_damage_each_other_unit_here;
        let genesis_strike_each_enemy_here = facts.genesis_strike_each_enemy_here;
        let genesis_each_player_controlled_by_previous_player_next_turn =
            facts.genesis_each_player_controlled_by_previous_player_next_turn;
        let genesis_gain_control_of_tapped_minions_here_until_this_leaves =
            facts.genesis_gain_control_of_tapped_minions_here_until_this_leaves;

        let tail_source = if genesis_gain_control_of_tapped_minions_here_until_this_leaves
            || genesis_each_player_controlled_by_previous_player_next_turn
        {
            Some(self.unit_reference(&UnitTarget::Minion {
                instance_id: source_instance_id.clone(),
                seat,
            })?)
        } else {
            None
        };

        if genesis_disable_self_until_damaged {
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| {
                    unit.card.instance_id == *source_instance_id && unit.controller == seat
                })
                .ok_or(GameError::IllegalAction)?;
            unit.disabled_until_damaged = true;
            outcomes.push("minion-disabled", || {
                json!({
                    "instanceId": source_instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
            self.settle_lost_ability_marks(outcomes)?;
        }
        if genesis_draw_site {
            self.apply_genesis_draws(seat, source_instance_id, DeckZone::Atlas, 1, outcomes);
        }
        if let Some(count) = genesis_draw_spells {
            self.apply_genesis_draws(
                seat,
                source_instance_id,
                DeckZone::Spellbook,
                count,
                outcomes,
            );
        }
        if genesis_lose_controller_life {
            self.apply_avatar_life_loss(seat, 2, source_instance_id, outcomes);
        }
        if genesis_heal_controller {
            self.heal_avatar(seat, 2, source_instance_id, outcomes)?;
        }
        if genesis_damage_each_other_unit_here {
            self.apply_genesis_here_damage(source_instance_id, false, outcomes)?;
        }
        if genesis_strike_each_enemy_here {
            self.apply_genesis_here_damage(source_instance_id, true, outcomes)?;
        }
        if let Some(source) = tail_source {
            self.continue_resolution(
                ResolutionContinuation::LegacyGenesisTail {
                    source,
                    card_id,
                    seat,
                },
                outcomes,
            )?;
        }
        Ok(())
    }

    pub(super) fn finish_legacy_genesis_tail(
        &mut self,
        source: &RealmReference,
        card_id: CardId,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let control = facts.genesis_gain_control_of_tapped_minions_here_until_this_leaves;
        let players = facts.genesis_each_player_controlled_by_previous_player_next_turn;
        if control && self.realm_reference_exists(source) {
            self.apply_genesis_tapped_minion_control(source.instance_id(), seat, outcomes)?;
        }
        if players {
            self.apply_genesis_previous_player_control(source.instance_id());
        }
        Ok(())
    }

    pub(super) fn apply_genesis_previous_player_control(
        &mut self,
        source_instance_id: &IdentityHash,
    ) {
        for seat in [Seat::North, Seat::South] {
            self.position.pending_player_controllers[seat_index(seat)] =
                Some(PendingPlayerControl {
                    controller: other_seat(seat),
                    source_instance_id: source_instance_id.clone(),
                });
        }
    }

    pub(super) fn activate_pending_player_control(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let pending = self.position.pending_player_controllers[seat_index(seat)].take();
        self.position.turn_controller = pending.as_ref().map(|pending| pending.controller);
        if let Some(pending) = pending {
            outcomes.push("player-controlled", || {
                json!({
                    "controller": pending.controller,
                    "seat": seat,
                    "sourceInstanceId": pending.source_instance_id,
                })
            });
        }
    }

    pub(super) fn apply_genesis_tapped_minion_control(
        &mut self,
        source_instance_id: &IdentityHash,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id && unit.controller == seat)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let targets: Vec<_> = self
            .units_sharing_footprint(&source, false)
            .into_iter()
            .filter(|(instance_id, kind, target_seat)| {
                *kind == UnitKind::Minion
                    && self.position.units.iter().any(|unit| {
                        unit.card.instance_id == *instance_id
                            && unit.controller == *target_seat
                            && unit.tapped
                    })
            })
            .collect();
        for (instance_id, _, target_seat) in targets {
            self.apply_minion_control_change(
                Some(&UnitTarget::Minion {
                    instance_id,
                    seat: target_seat,
                }),
                seat,
                source_instance_id,
                Some(TemporaryControlExpiry::UntilSourceLeaves),
                false,
                outcomes,
            )?;
        }
        Ok(())
    }

    /// Other units standing anywhere under `source`, in canonical identity order.
    pub(super) fn units_sharing_footprint(
        &self,
        source: &UnitPosition,
        enemies_only: bool,
    ) -> Vec<(IdentityHash, UnitKind, Seat)> {
        self.query_units(UnitQuery {
            region: Some(source.region),
            cells: Some(Self::unit_occupied_cells(source)),
            kind: None,
            controller: enemies_only.then(|| other_seat(source.controller)),
            exclude: Some(&source.card.instance_id),
        })
    }

    /// Genesis damage that hits everything sharing the newcomer's own location.
    ///
    /// A strike Genesis only reaches enemies and uses the newcomer's current power, while plain
    /// area damage reaches both seats for a flat point.
    pub(super) fn apply_genesis_here_damage(
        &mut self,
        source_instance_id: &IdentityHash,
        strike: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !strike {
            self.apply_here_area_damage(
                source_instance_id,
                1,
                "genesis-damage-allocated",
                None,
                outcomes,
                true,
                None,
            )?;
            return Ok(());
        }
        let source = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let target_units = self.units_sharing_footprint(&source, true);
        if target_units.is_empty() {
            return Ok(());
        }
        let strike =
            self.combatant_strike_stats(UnitKind::Minion, source.controller, source_instance_id)?;
        let targets = target_units
            .into_iter()
            .map(|(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            })
            .collect();
        self.resolve_effect_strikes(
            &EffectStrikes {
                source: UnitTarget::Minion {
                    instance_id: source_instance_id.clone(),
                    seat: source.controller,
                },
                targets,
                strike,
                reveal_source: true,
                return_phase: self.position.phase,
                return_seat: self.position.active_seat,
            },
            outcomes,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one death wave carries its return point, later work and both receipts"
    )]
    pub(super) fn apply_here_area_damage(
        &mut self,
        source_instance_id: &IdentityHash,
        amount: u16,
        allocation_event: &'static str,
        continuation: Option<ResolutionContinuation>,
        outcomes: &mut OutcomeLog<'_>,
        ignore_source_disabled: bool,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<bool, GameError> {
        let source = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        if !ignore_source_disabled && self.minion_is_disabled(&source) {
            return Ok(false);
        }
        let (_, damage_source) =
            self.combatant_damage_stats(UnitKind::Minion, source.controller, source_instance_id)?;
        let targets = self.units_sharing_footprint(&source, false);
        let any_target = !targets.is_empty();
        let casualties = self.apply_area_damage(
            targets,
            amount,
            damage_source,
            (allocation_event, source_instance_id),
            outcomes,
        )?;
        // Its damage ends the source's Stealth before any Deathrite, even when all is prevented.
        if any_target {
            self.end_source_stealth(&RealmReference::from_card(&source.card), outcomes)?;
        }
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths_with_continuation(
                &casualties.minions,
                &casualties.avatars,
                self.position.phase,
                self.position.active_seat,
                continuation,
                outcomes,
                random_draws,
            )?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn apply_grant_stealth_minion(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *instance_id && self.minion_is_unchangeable(unit))
        {
            return Ok(());
        }
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
            .ok_or(GameError::IllegalAction)?;
        if !unit.stealthed {
            unit.stealthed = true;
            outcomes.push("minion-stealthed", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_disable_minion_until_damaged(
        &mut self,
        instance_id: &IdentityHash,
        target_seat: Seat,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let cannot = self.minion_cannot_be_disabled(instance_id);
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == target_seat)
            .ok_or(GameError::IllegalAction)?;
        if unit.warded && target_seat != caster_seat {
            unit.warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": target_seat }),
            );
            return Ok(());
        }
        if unit.disabled_until_damaged || cannot {
            return Ok(());
        }
        unit.disabled_until_damaged = true;
        outcomes.push("minion-disabled", || {
            json!({
                "instanceId": instance_id,
                "seat": target_seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        self.settle_lost_ability_marks(outcomes)?;
        Ok(())
    }

    pub(super) fn apply_disable_minions_until_next_turn(
        &mut self,
        recipients: &[(IdentityHash, UnitKind, Seat)],
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let mut stealth_removed = false;
        for (instance_id, kind, target_seat) in recipients {
            if *kind != UnitKind::Minion {
                return Err(GameError::IllegalAction);
            }
            if self.minion_cannot_be_disabled(instance_id) {
                continue;
            }
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| {
                    unit.card.instance_id == *instance_id && unit.controller == *target_seat
                })
                .ok_or(GameError::IllegalAction)?;
            let unit_stealth_removed = unit.stealthed;
            let ward_removed = unit.warded;
            unit.disable_effects.push(DisableEffect {
                expires_at_seat: caster_seat,
                overstayed: false,
                source_instance_id: source_instance_id.clone(),
            });
            unit.stealthed = false;
            unit.warded = false;
            outcomes.push("minion-disabled", || {
                json!({
                    "expiresAtSeat": caster_seat,
                    "instanceId": instance_id,
                    "seat": target_seat,
                    "sourceInstanceId": source_instance_id,
                    "stealthRemoved": unit_stealth_removed,
                    "wardRemoved": ward_removed,
                })
            });
            stealth_removed |= unit_stealth_removed;
        }
        if stealth_removed {
            self.revert_stealth_bound_controls(outcomes)?;
        }
        Ok(())
    }

    pub(super) fn apply_grant_ward_minion(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let index = self
            .position
            .units
            .iter()
            .position(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
            .ok_or(GameError::IllegalAction)?;
        if self.minion_is_evil(&self.position.units[index]) {
            return Ok(());
        }
        let unit = &mut self.position.units[index];
        if !unit.warded {
            unit.warded = true;
            outcomes.push("minion-warded", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_silence_and_tap_minion(
        &mut self,
        instance_id: &IdentityHash,
        target_seat: Seat,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == target_seat)
            .ok_or(GameError::IllegalAction)?;
        if unit.warded && target_seat != caster_seat {
            unit.warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": target_seat }),
            );
            return Ok(());
        }
        if !unit
            .temporary_modifiers
            .sources(TemporaryModifierKind::Silence)
            .any(|source| source == source_instance_id)
        {
            unit.temporary_modifiers.grant(
                TemporaryModifierKind::Silence,
                1,
                source_instance_id.clone(),
            );
            outcomes.push("minion-silenced", || {
                json!({
                    "instanceId": instance_id,
                    "seat": target_seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        if !unit.tapped {
            unit.tapped = true;
            outcomes.push("minion-tapped", || {
                json!({
                    "instanceId": instance_id,
                    "seat": target_seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_burrow_from_magic_target(
        &mut self,
        target: Option<&UnitTarget>,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(UnitTarget::Minion {
            instance_id,
            seat: target_seat,
        }) = target
        else {
            return Err(GameError::IllegalAction);
        };
        self.apply_burrow_target_minion(
            instance_id,
            *target_seat,
            caster_seat,
            source_instance_id,
            outcomes,
        )
    }

    pub(super) fn apply_burrow_target_minion(
        &mut self,
        instance_id: &IdentityHash,
        target_seat: Seat,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target_index = self
            .position
            .units
            .iter()
            .position(|unit| {
                unit.card.instance_id == *instance_id && unit.controller == target_seat
            })
            .ok_or(GameError::IllegalAction)?;
        if self.position.units[target_index].warded && target_seat != caster_seat {
            self.position.units[target_index].warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": target_seat }),
            );
            return Ok(());
        }
        let can_move = self.position.units[target_index].region == Region::Surface
            && !self.minion_holds_fast(instance_id)
            && !self.minion_level_steadied(&self.position.units[target_index], source_instance_id)
            && Self::unit_occupied_cells(&self.position.units[target_index])
                .iter()
                .all(|cell| self.underground_location_exists(*cell));
        if can_move {
            self.sink_minion(target_index, Region::Underground);
            let cell = self.position.units[target_index].location;
            outcomes.push("minion-burrowed", || {
                json!({
                    "cell": cell,
                    "instanceId": instance_id,
                    "seat": target_seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    /// Sinks one targeted artifact on the surface below its site. A carried artifact goes alone
    /// and its bearer drops it. Nothing happens where the site has no such region.
    pub(super) fn apply_sink_target_artifact(
        &mut self,
        artifact_instance_id: &IdentityHash,
        region: Region,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let artifact_index = self
            .position
            .artifacts
            .iter()
            .position(|artifact| artifact.card.instance_id == *artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let Location {
            cell,
            region: current,
        } = self.artifact_location(&self.position.artifacts[artifact_index])?;
        if current != Region::Surface || !self.location_exists_in_region(cell, region) {
            return Ok(());
        }
        let artifact = &mut self.position.artifacts[artifact_index];
        artifact.placement = ArtifactPlacement::Loose {
            location: cell,
            region,
        };
        let owner = artifact.card.owner;
        outcomes.push(
            if region == Region::Underwater {
                "artifact-submerged"
            } else {
                "artifact-burrowed"
            },
            || {
                json!({
                    "cell": cell,
                    "instanceId": artifact_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            },
        );
        Ok(())
    }

    pub(super) fn apply_submerge_from_magic_target(
        &mut self,
        target: Option<&UnitTarget>,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(UnitTarget::Minion {
            instance_id,
            seat: target_seat,
        }) = target
        else {
            return Err(GameError::IllegalAction);
        };
        self.apply_submerge_target_minion(
            instance_id,
            *target_seat,
            caster_seat,
            source_instance_id,
            outcomes,
        )
    }

    pub(super) fn apply_submerge_target_minion(
        &mut self,
        instance_id: &IdentityHash,
        target_seat: Seat,
        caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target_index = self
            .position
            .units
            .iter()
            .position(|unit| {
                unit.card.instance_id == *instance_id && unit.controller == target_seat
            })
            .ok_or(GameError::IllegalAction)?;
        if self.position.units[target_index].warded && target_seat != caster_seat {
            self.position.units[target_index].warded = false;
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": instance_id, "seat": target_seat }),
            );
            return Ok(());
        }
        let can_move = self.position.units[target_index].region == Region::Surface
            && !self.minion_holds_fast(instance_id)
            && !self.minion_level_steadied(&self.position.units[target_index], source_instance_id)
            && !self.minion_stays_dry(&self.position.units[target_index])
            && Self::unit_occupied_cells(&self.position.units[target_index])
                .iter()
                .all(|cell| self.location_exists_in_region(*cell, Region::Underwater));
        if can_move {
            self.sink_minion(target_index, Region::Underwater);
            let cell = self.position.units[target_index].location;
            outcomes.push("minion-submerged", || {
                json!({
                    "cell": cell,
                    "instanceId": instance_id,
                    "seat": target_seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    /// Taps one minion. Ward does not matter here: an opponent's targeting already met it when the
    /// effect started, and an untargeted tap does not break it.
    pub(super) fn apply_tap_minion(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        _caster_seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
            .ok_or(GameError::IllegalAction)?;
        if !unit.tapped {
            unit.tapped = true;
            outcomes.push("minion-tapped", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_heal_target_minion(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        attempted: u16,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
            .ok_or(GameError::IllegalAction)?;
        let amount = unit.damage.min(attempted);
        if amount > 0 {
            unit.damage -= amount;
            let damage = unit.damage;
            outcomes.push("minion-healed", || {
                json!({
                    "amount": amount,
                    "attemptedAmount": attempted,
                    "damage": damage,
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_untap_minion(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.untap_forbidden(instance_id) {
            return Ok(());
        }
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id && unit.controller == seat)
            .ok_or(GameError::IllegalAction)?;
        if unit.untap() {
            outcomes.push("minion-untapped", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_untap_avatar(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let avatar = &mut self.position.players[seat_index(seat)].avatar;
        if !avatar.tapped {
            return;
        }
        avatar.tapped = false;
        let instance_id = avatar.card.instance_id.clone();
        outcomes.push("avatar-untapped", || {
            json!({
                "instanceId": instance_id,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
    }

    /// Official Monument text: at the end of your turn, untap all nearby allies.
    ///
    /// Nearby is the Artifact's square plus the eight surrounding squares in the same region.
    /// Allies are units the Monument's conjurer controls, including that player's Avatar.
    pub(super) fn resolve_end_of_controller_turn_untap_nearby_allies(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let mut sources = Vec::new();
        for artifact in &self.position.artifacts {
            if artifact.card.owner != seat {
                continue;
            }
            if self.artifact_facts(artifact)?.effect
                == ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
            {
                sources.push(artifact.card.instance_id.clone());
            }
        }
        sources.sort_unstable();
        for source_id in sources {
            let Some(artifact) = self
                .position
                .artifacts
                .iter()
                .find(|artifact| artifact.card.instance_id == source_id)
            else {
                continue;
            };
            let location = self.artifact_location(artifact)?;
            let source_cells = [location.cell];
            let region = location.region;
            let mut allies = Vec::new();
            let avatar = &self.position.players[seat_index(seat)].avatar;
            if avatar.tapped
                && region == Region::Surface
                && Self::footprints_nearby(&source_cells, std::slice::from_ref(&avatar.location))
            {
                allies.push((true, avatar.card.instance_id.clone()));
            }
            for unit in &self.position.units {
                if unit.controller != seat || !unit.tapped || unit.region != region {
                    continue;
                }
                if Self::footprints_nearby(&source_cells, Self::unit_occupied_cells(unit)) {
                    allies.push((false, unit.card.instance_id.clone()));
                }
            }
            allies.sort_unstable_by(|left, right| left.1.cmp(&right.1));
            for (is_avatar, instance_id) in allies {
                if is_avatar {
                    self.apply_untap_avatar(seat, &source_id, outcomes);
                } else {
                    self.apply_untap_minion(&instance_id, seat, &source_id, outcomes)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn pay_avatar_life(
        &mut self,
        seat: Seat,
        amount: u8,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if amount > 0 {
            self.note_life_lost(seat);
        }
        let player = &mut self.position.players[seat_index(seat)];
        let paid = u16::from(amount);
        if player.avatar.life < paid {
            return Err(GameError::IllegalAction);
        }
        player.avatar.life -= paid;
        let life = player.avatar.life;
        outcomes.push("life-paid", || {
            json!({
                "amount": paid,
                "life": life,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        if life == 0 {
            player.avatar.death_door_turn = Some(self.position.turn_number);
            let turn_number = self.position.turn_number;
            outcomes.push("avatar-reached-deaths-door", || {
                json!({
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                    "turnNumber": turn_number,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_avatar_life_loss(
        &mut self,
        seat: Seat,
        attempted: u16,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        if attempted > 0 && self.position.players[seat_index(seat)].avatar.life > 0 {
            self.note_life_lost(seat);
        }
        let player = &mut self.position.players[seat_index(seat)];
        let old_life = player.avatar.life;
        player.avatar.life = old_life.saturating_sub(attempted);
        let amount = old_life - player.avatar.life;
        if amount == 0 {
            return;
        }
        let life = player.avatar.life;
        outcomes.push("avatar-life-lost", || {
            json!({
                "amount": amount,
                "life": life,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        if life == 0 {
            player.avatar.death_door_turn = Some(self.position.turn_number);
            let turn_number = self.position.turn_number;
            outcomes.push("avatar-reached-deaths-door", || {
                json!({
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                    "turnNumber": turn_number,
                })
            });
        }
    }

    pub(super) fn heal_avatar(
        &mut self,
        seat: Seat,
        attempted_amount: u64,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.avatar_is_trapped(seat) {
            return Ok(());
        }
        let player = &mut self.position.players[seat_index(seat)];
        let CardFacts::Avatar(ref avatar_facts) =
            self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let old_life = player.avatar.life;
        if old_life > 0 {
            let healed_life = u64::from(old_life)
                .saturating_add(attempted_amount)
                .min(u64::from(
                    player
                        .avatar
                        .life_limit
                        .unwrap_or(u16::from(avatar_facts.life)),
                ));
            player.avatar.life =
                u16::try_from(healed_life).map_err(|_| GameError::IllegalAction)?;
        }
        let amount = player.avatar.life - old_life;
        if amount > 0 {
            let life = player.avatar.life;
            outcomes.push("avatar-healed", || {
                json!({
                    "amount": amount,
                    "attemptedAmount": attempted_amount,
                    "life": life,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_mill_library(
        &mut self,
        seat: Seat,
        zone: DeckZone,
        count: u8,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let player_index = seat_index(seat);
        for _ in 0..count {
            let Some(card) = ({
                let library = match zone {
                    DeckZone::Atlas => &mut self.position.players[player_index].atlas,
                    DeckZone::Spellbook => &mut self.position.players[player_index].spellbook,
                };
                (!library.is_empty()).then(|| library.remove(0))
            }) else {
                break;
            };
            let discarded_card_id = self.rules.cards[usize::from(card.card_id.0)].id.clone();
            let instance_id = card.instance_id.clone();
            let owner = card.owner;
            self.position.players[player_index].cemetery.push(card);
            outcomes.push(
                if zone == DeckZone::Atlas {
                    "site-discarded"
                } else {
                    "spell-discarded"
                },
                || {
                    json!({
                        "cardId": discarded_card_id,
                        "instanceId": instance_id,
                        "owner": owner,
                        "seat": seat,
                        "sourceInstanceId": source_instance_id,
                    })
                },
            );
        }
    }

    pub(super) fn apply_genesis_draws(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        zone: DeckZone,
        count: u8,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        self.apply_draws_from(
            seat,
            source_instance_id,
            (zone, crate::ability::DeckEnd::Top),
            count,
            outcomes,
        );
    }

    /// Draws from either end of a deck. An empty deck loses the game from both.
    pub(super) fn apply_draws_from(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        (zone, end): (DeckZone, crate::ability::DeckEnd),
        count: u8,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        for _ in 0..count {
            if !self.draw_private_card(seat, zone, end) {
                self.finish_deck_empty(seat, outcomes);
                break;
            }
            outcomes.push(
                if zone == DeckZone::Atlas {
                    "site-drawn"
                } else {
                    "spell-drawn"
                },
                || json!({ "seat": seat, "sourceInstanceId": source_instance_id }),
            );
        }
    }
}
