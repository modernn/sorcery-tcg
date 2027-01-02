//! Drawing, playing, replacing and destroying sites, and site Genesis.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn apply_draw_action(
        &mut self,
        seat: Seat,
        zone: DeckZone,
        avatar_draw: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let player_index = seat_index(seat);
        let player = &self.position.players[player_index];
        let avatar_can_draw_spell = matches!(
            self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts,
            CardFacts::Avatar(ref facts) if facts.draw_spell
        );
        if seat != self.position.active_seat
            || avatar_draw
                && (self.position.phase != Phase::Main
                    || player.avatar.tapped
                    || !player.domain_established
                    || zone == DeckZone::Spellbook && !avatar_can_draw_spell)
            || !avatar_draw && self.position.phase != Phase::Draw
        {
            return Err(GameError::IllegalAction);
        }
        let player = &mut self.position.players[player_index];
        if avatar_draw {
            player.avatar.tapped = true;
            if zone == DeckZone::Spellbook {
                player.avatar.last_interacted_turn = Some(self.position.turn_number);
            }
        }
        if !self.draw_private_card(seat, zone, crate::ability::DeckEnd::Top) {
            self.finish_deck_empty(seat, outcomes);
            self.position.state_version += 1;
            return Ok(());
        }
        self.position.phase = Phase::Main;
        self.position.state_version += 1;
        if avatar_draw && zone == DeckZone::Atlas {
            outcomes.push("site-drawn", || json!({ "seat": seat }));
        } else if avatar_draw {
            outcomes.push("spell-drawn", || json!({ "seat": seat }));
        } else {
            outcomes.push("card-drawn", || json!({ "seat": seat, "zone": zone }));
        }
        Ok(())
    }

    pub(super) fn draw_private_card(
        &mut self,
        seat: Seat,
        zone: DeckZone,
        end: crate::ability::DeckEnd,
    ) -> bool {
        let player = &mut self.position.players[seat_index(seat)];
        let deck = match zone {
            DeckZone::Atlas => &mut player.atlas,
            DeckZone::Spellbook => &mut player.spellbook,
        };
        let card = match end {
            crate::ability::DeckEnd::Top => (!deck.is_empty()).then(|| deck.remove(0)),
            crate::ability::DeckEnd::Bottom => deck.pop(),
        };
        let Some(card) = card else {
            return false;
        };
        match zone {
            DeckZone::Atlas => player.hand_atlas.push(card),
            DeckZone::Spellbook => player.hand_spellbook.push(card),
        }
        self.note_draw(seat);
        true
    }

    pub(super) fn finish_deck_empty(&mut self, loser: Seat, outcomes: &mut OutcomeLog<'_>) {
        let winner = other_seat(loser);
        self.position.phase = Phase::Terminal;
        self.position.terminal = Some(TerminalResult::Win {
            loser,
            reason: WinReason::DeckEmpty,
            winner,
        });
        outcomes.push(
            "game-ended",
            || json!({ "loser": loser, "reason": "deck_empty", "winner": winner }),
        );
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one closed movement transaction revalidates the complete issued path"
    )]
    pub(super) fn apply_move_and_attack_action(
        &mut self,
        seat: Seat,
        from: Location,
        path: &[Location],
        to: Location,
        unit_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Main
            || seat != self.position.active_seat
            || path.is_empty()
            || path.first() != Some(&from)
            || path.last() != Some(&to)
        {
            return Err(GameError::IllegalAction);
        }
        let (attacker_kind, current_location, ready, profile, incremental) = {
            let player = &self.position.players[seat_index(seat)];
            if player.avatar.card.instance_id == *unit_instance_id {
                (
                    UnitKind::Avatar,
                    Location {
                        cell: player.avatar.location,
                        region: Region::Surface,
                    },
                    !player.avatar.tapped,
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
                    false,
                )
            } else {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *unit_instance_id)
                    .ok_or(GameError::IllegalAction)?;
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                (
                    UnitKind::Minion,
                    Location {
                        cell: unit.location,
                        region: unit.region,
                    },
                    self.minion_can_move_and_attack(unit, seat),
                    self.minion_movement_profile(
                        unit,
                        facts,
                        MovementCause::BasicMovement,
                        self.minion_basic_movement_steps(unit, facts)?,
                    )?,
                    facts.may_ranged_strike_once_during_basic_movement,
                )
            }
        };
        if !ready
            || current_location != from
            || !self.route_is_allowed(unit_instance_id, current_location, profile, path)
        {
            return Err(GameError::IllegalAction);
        }
        if incremental {
            return self.begin_basic_movement(
                seat,
                path,
                unit_instance_id,
                BasicMovementPurpose::MoveAndAttack,
                outcomes,
            );
        }
        let activation_start = outcomes.len();
        let mut reported_path = path.to_vec();
        match attacker_kind {
            UnitKind::Avatar => {
                let avatar = &mut self.position.players[seat_index(seat)].avatar;
                avatar.location = to.cell;
                avatar.tapped = true;
                self.record_avatar_trail(seat, path);
                self.record_avatar_entry(seat, path)?;
            }
            UnitKind::Minion => {
                let reached =
                    self.walk_declared_defend_path(seat, path, unit_instance_id, outcomes)?;
                reported_path.truncate(reached + 1);
                if self.pause_walk_for_entries(
                    seat,
                    path,
                    reached,
                    unit_instance_id,
                    BasicMovementPurpose::MoveAndAttack,
                    activation_start,
                    outcomes,
                )? {
                    return Ok(());
                }
            }
        }
        let reported_to = *reported_path.last().ok_or(GameError::IllegalAction)?;
        outcomes.insert(activation_start, "move-and-attack-activated", || {
            json!({
                "from": from,
                "path": reported_path,
                "seat": seat,
                "steps": reported_path.len() - 1,
                "to": reported_to,
                "unitInstanceId": unit_instance_id,
            })
        });
        let arrived = match attacker_kind {
            UnitKind::Avatar => self.position.players[seat_index(seat)].avatar.location == to.cell,
            UnitKind::Minion => self.minion_occupies(seat, unit_instance_id, to),
        };
        if !arrived || self.position.terminal.is_some() {
            if self.position.pending_deathrites.is_none() && self.position.terminal.is_none() {
                self.position.phase = Phase::Main;
                self.position.decision_seat = self.position.active_seat;
            }
            self.position.state_version += 1;
            return Ok(());
        }
        self.position.pending_combat = Some(PendingCombat {
            allocations: Vec::new(),
            attacker_instance_id: unit_instance_id.clone(),
            attacker_kind,
            attacking_seat: seat,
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
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_mulligan_action(
        &mut self,
        seat: Seat,
        atlas_order: &[IdentityHash],
        spellbook_order: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Mulligan {
            return Err(GameError::IllegalAction);
        }
        let player = &mut self.position.players[seat_index(seat)];
        resolve_mulligan_zone(&mut player.hand_atlas, &mut player.atlas, atlas_order)?;
        resolve_mulligan_zone(
            &mut player.hand_spellbook,
            &mut player.spellbook,
            spellbook_order,
        )?;
        player.mulligan_complete = true;
        self.position.state_version += 1;
        outcomes.push("mulligan-completed", || {
            json!({
                "atlasCount": atlas_order.len(),
                "seat": seat,
                "spellbookCount": spellbook_order.len(),
            })
        });
        if seat == Seat::North {
            self.position.active_seat = Seat::South;
            self.position.decision_seat = Seat::South;
        } else {
            self.position.active_seat = self.rules.first_seat;
            self.position.decision_seat = self.rules.first_seat;
            self.position.phase = Phase::Main;
            self.position.turn_number = 1;
            outcomes.push("turn-started", || {
                json!({
                    "drawSkipped": true,
                    "seat": self.rules.first_seat,
                    "turnNumber": 1,
                })
            });
        }
        Ok(())
    }

    pub(super) fn site_genesis_gain_and_draws(
        &self,
        seat: Seat,
        cell: Cell,
        card_id: CardId,
        facts: &SiteFacts,
    ) -> (Option<u8>, usize) {
        if self.site_facts_abilities_lost(cell, facts) {
            return (None, 0);
        }
        let only_controlled_copy = facts.genesis_gain_mana_if_only_controlled_copy
            && self.count_sites(
                SiteCountQuery {
                    scope: SiteCountScope::Realm,
                    same_card: true,
                    controller: SiteCountController::Controlled,
                    occupant: SiteCountOccupant::Any,
                },
                seat,
                cell,
                card_id,
            ) == 0;
        let genesis_gain_mana = match (facts.genesis_gain_mana, only_controlled_copy.then_some(1)) {
            (Some(unconditional), Some(conditional)) => {
                Some(unconditional.saturating_add(conditional))
            }
            (Some(unconditional), None) => Some(unconditional),
            (None, Some(conditional)) => Some(conditional),
            (None, None) => None,
        };
        let genesis_spell_draw_count = if facts.genesis_draw_spell_per_adjacent_same_card {
            self.count_sites(
                SiteCountQuery {
                    scope: SiteCountScope::Adjacent,
                    same_card: true,
                    controller: SiteCountController::Any,
                    occupant: SiteCountOccupant::Any,
                },
                seat,
                cell,
                card_id,
            )
        } else {
            0
        };
        (genesis_gain_mana, genesis_spell_draw_count)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "site placement keeps ordered Genesis effects in one authoritative transition"
    )]
    pub(super) fn apply_play_site_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::PlaySite {
            card_id,
            card_instance_id,
            cell,
            create_rubble_at,
            genesis_token_choice,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let cell = *cell;
        let create_rubble_at = *create_rubble_at;
        let genesis_token_choice = *genesis_token_choice;
        let origin_state_version = self.position.state_version;
        let player_index = seat_index(seat);
        let extra_site_play = self
            .position
            .pending_filtered_site_play
            .as_ref()
            .filter(|pending| {
                self.position.phase == Phase::FilteredSitePlay && pending.seat == seat
            })
            .cloned();
        let ability_play = self
            .position
            .pending_ability_choice
            .as_ref()
            .is_some_and(|pending| {
                self.position.phase == Phase::AbilityChoice
                    && pending.spec == choices::AbilityChoiceSpec::DrawOrPlaySite
                    && pending.frame.source.controller == seat
            });
        if extra_site_play.is_none()
            && !ability_play
            && (self.position.phase != Phase::Main
                || self.position.players[player_index].avatar.tapped)
        {
            return Err(GameError::IllegalAction);
        }
        let hand_index = self.position.players[player_index]
            .hand_atlas
            .iter()
            .position(|card| {
                card.instance_id == *card_instance_id
                    && self.rules.cards[usize::from(card.card_id.0)].id == card_id.as_str()
            })
            .ok_or(GameError::IllegalAction)?;
        let played_card_id = self.position.players[player_index].hand_atlas[hand_index].card_id;
        let CardFacts::Site(facts) = self.rules.cards[usize::from(played_card_id.0)]
            .facts
            .clone()
        else {
            return Err(GameError::IllegalAction);
        };
        if !self.legal_site_cells(seat, &facts).contains(&cell) {
            return Err(GameError::IllegalAction);
        }
        if extra_site_play
            .as_ref()
            .is_some_and(|pending| facts.elements.contains(Element::Water) != pending.water)
        {
            return Err(GameError::IllegalAction);
        }
        let avatar_card_id = self.position.players[player_index].avatar.card.card_id;
        let CardFacts::Avatar(avatar_facts) =
            &self.rules.cards[usize::from(avatar_card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let avatar_location = self.position.players[player_index].avatar.location;
        let rubble_candidates: Vec<_> = if avatar_facts.earth_site_play_creates_adjacent_rubble
            && facts.elements.contains(Element::Earth)
        {
            avatar_location
                .bordering(crate::board::JoinedEdges::default())
                .filter(|candidate| {
                    *candidate != cell
                        && self.position.sites[candidate.index()].is_none()
                        && self.position.rubble[candidate.index()].is_none()
                })
                .collect()
        } else {
            Vec::new()
        };
        if if rubble_candidates.is_empty() {
            create_rubble_at.is_some()
        } else {
            !create_rubble_at.is_some_and(|cell| rubble_candidates.contains(&cell))
        } {
            return Err(GameError::IllegalAction);
        }
        let genesis_token_card_id = facts.genesis_pay_one_mana_to_summon_token.clone();
        match (&genesis_token_card_id, genesis_token_choice) {
            (Some(_), Some(GenesisTokenChoice::Decline | GenesisTokenChoice::PayOneMana))
            | (None, None) => {}
            _ => return Err(GameError::IllegalAction),
        }
        if genesis_token_choice == Some(GenesisTokenChoice::PayOneMana) {
            let token_card_id = genesis_token_card_id
                .as_deref()
                .ok_or(GameError::IllegalAction)?;
            if self.site_facts_abilities_lost(cell, &facts)
                || !self.can_pay_played_site_token(seat, cell, played_card_id, &facts)
                || !self.token_may_enter_played_site(seat, token_card_id, cell, &facts)?
            {
                return Err(GameError::IllegalAction);
            }
            self.create_token_card(
                seat,
                token_card_id,
                card_instance_id,
                cell,
                0,
                origin_state_version,
            )?;
        }
        let (genesis_gain_mana, genesis_spell_draw_count) =
            self.site_genesis_gain_and_draws(seat, cell, played_card_id, &facts);
        let replacing_rubble_with_water =
            self.position.rubble[cell.index()].is_some() && facts.elements.contains(Element::Water);
        let player = &mut self.position.players[player_index];
        player.gain_mana(1)?;
        let card = player.hand_atlas.remove(hand_index);
        let replaced_rubble = self.position.rubble[cell.index()].take();
        if extra_site_play.is_none() && !ability_play {
            player.avatar.tapped = true;
        }
        player.domain_established = true;
        let mut card = card;
        card.enter_realm()?;
        let warded = facts.ward && !self.site_facts_abilities_lost(cell, &facts);
        self.position.sites[cell.index()] = Some(SitePosition {
            card,
            controller: seat,
            last_flight_turn: None,
            warded,
        });
        self.record_new_form_site(cell);
        self.drop_departed_site_floods();
        self.settle_covered_layers(cell, replacing_rubble_with_water);
        self.settle_overlay_layers(std::slice::from_ref(&cell));
        self.position.state_version += 1;
        if let Some(rubble_instance_id) = replaced_rubble {
            outcomes.push("rubble-replaced", || {
                json!({
                    "cell": cell,
                    "instanceId": rubble_instance_id,
                    "targetSiteInstanceId": card_instance_id,
                })
            });
        }
        outcomes.push("site-played", || {
            json!({
                "cardId": card_id,
                "cell": cell,
                "instanceId": card_instance_id,
                "seat": seat,
            })
        });
        let continuation = SiteGenesisContinuation {
            card_id: played_card_id,
            card_instance_id: card_instance_id.clone(),
            cell,
            create_rubble_at,
            defer_token: false,
            from_top_atlas: false,
            genesis_gain_mana,
            genesis_spell_draw_count,
            genesis_token_choice,
            origin_state_version,
            seat,
        };
        self.settle_region_occupancy(outcomes)?;
        if ability_play {
            let pending = self
                .position
                .pending_ability_choice
                .take()
                .ok_or(GameError::IllegalAction)?;
            return self.resume_with_played_site(*pending, continuation, outcomes);
        }
        if extra_site_play.is_some() {
            self.position.pending_filtered_site_play = None;
        }
        self.continue_resolution(ResolutionContinuation::SiteGenesis(continuation), outcomes)?;
        if let Some(source) = extra_site_play {
            self.continue_resolution(
                ResolutionContinuation::MagicResolved {
                    resolution: DeferredMagicResolved {
                        card_id: source.source_card_id,
                        instance_id: source.source_instance_id,
                        owner: source.source_owner,
                    },
                    held_card: None,
                },
                outcomes,
            )?;
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one site Genesis continuation preserves settlement, state, and event order"
    )]
    pub(super) fn finish_site_genesis(
        &mut self,
        continuation: SiteGenesisContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let SiteGenesisContinuation {
            card_id,
            card_instance_id,
            cell,
            create_rubble_at,
            defer_token,
            from_top_atlas: _,
            genesis_gain_mana,
            genesis_spell_draw_count,
            genesis_token_choice,
            origin_state_version,
            seat,
        } = continuation;
        let CardFacts::Site(facts) = self.rules.cards[usize::from(card_id.0)].facts.clone() else {
            return Err(GameError::IllegalAction);
        };
        let abilities_lost = self.site_facts_abilities_lost(cell, &facts);
        if !abilities_lost && facts.genesis_cast_minions_up_to_power_two_to_any_site_this_turn {
            let turn_number = self.position.turn_number;
            self.position.players[seat_index(seat)].cast_minions_up_to_power_two_to_any_site_turn =
                Some(turn_number);
            outcomes.push("cast-destination-permission-granted", || {
                json!({
                    "seat": seat,
                    "sourceInstanceId": card_instance_id,
                    "turnNumber": turn_number,
                })
            });
        }
        // Count on resolution, after the incoming site and any entry settlement.
        let genesis_gain_mana =
            if let Some(query) = facts.genesis_gain_mana_per_site.filter(|_| !abilities_lost) {
                let count = u8::try_from(self.count_sites(query, seat, cell, card_id))
                    .expect("realm site count fits in u8");
                Some(genesis_gain_mana.unwrap_or(0).saturating_add(count))
            } else {
                genesis_gain_mana
            };
        self.position.phase = Phase::Main;
        self.position.decision_seat = seat;
        let paid_token =
            !abilities_lost && matches!(genesis_token_choice, Some(GenesisTokenChoice::PayOneMana));
        let token = if paid_token {
            Some(
                self.create_token_unit(
                    seat,
                    facts
                        .genesis_pay_one_mana_to_summon_token
                        .as_deref()
                        .ok_or(GameError::IllegalAction)?,
                    &card_instance_id,
                    Location {
                        cell,
                        region: Region::Surface,
                    },
                    0,
                    origin_state_version,
                )?,
            )
        } else {
            None
        };
        let player_index = seat_index(seat);
        let player = &mut self.position.players[player_index];
        player.gain_mana(u16::from(genesis_gain_mana.unwrap_or(0)))?;
        player.mana = player
            .mana
            .checked_sub(u16::from(paid_token))
            .ok_or(GameError::IllegalAction)?;
        if !abilities_lost && facts.genesis_heal_nearby_avatars {
            for healed_seat in [Seat::North, Seat::South] {
                let avatar_cell = self.position.players[seat_index(healed_seat)]
                    .avatar
                    .location;
                let nearby = avatar_cell == cell
                    || cell
                        .bordering(crate::board::JoinedEdges::default())
                        .chain(cell.diagonals(crate::board::JoinedEdges::default()))
                        .any(|nearby| nearby == avatar_cell);
                // An Avatar in the void is at no site.
                if nearby && self.surface_location_exists(avatar_cell) {
                    self.heal_avatar(healed_seat, 3, &card_instance_id, outcomes)?;
                }
            }
        }
        if !abilities_lost && facts.genesis_immobilize_nearby_until_next_turn {
            let cells: BTreeSet<Cell> = std::iter::once(cell)
                .chain(cell.bordering(crate::board::JoinedEdges::default()))
                .chain(cell.diagonals(crate::board::JoinedEdges::default()))
                .collect();
            self.position.immobile_areas.push(ImmobileArea {
                cells,
                expires_at_seat: Some(seat),
                minions_at_sites_only: false,
                source_instance_id: card_instance_id.clone(),
                suppresses_airborne: false,
            });
        }
        if let Some(amount) = genesis_gain_mana {
            outcomes.push("mana-gained", || {
                json!({
                    "amount": amount,
                    "seat": seat,
                    "sourceInstanceId": card_instance_id,
                })
            });
        }
        if let Some(token) = token {
            self.continue_resolution(
                ResolutionContinuation::TokenEntries(vec![TokenEntryContinuation {
                    seat,
                    token,
                    source_instance_id: card_instance_id.clone(),
                    mana_paid: u64::from(paid_token),
                }]),
                outcomes,
            )?;
        }
        self.continue_resolution(
            ResolutionContinuation::SiteGenesisTail(SiteGenesisTail {
                card_id,
                card_instance_id,
                cell,
                create_rubble_at,
                defer_token,
                genesis_spell_draw_count,
                origin_state_version,
                seat,
                abilities_lost,
            }),
            outcomes,
        )
    }

    pub(super) fn finish_site_genesis_tail(
        &mut self,
        continuation: SiteGenesisTail,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let SiteGenesisTail {
            card_id,
            card_instance_id,
            cell,
            create_rubble_at,
            defer_token,
            genesis_spell_draw_count,
            origin_state_version,
            seat,
            abilities_lost,
        } = continuation.clone();
        let CardFacts::Site(facts) = self.rules.cards[usize::from(card_id.0)].facts.clone() else {
            return Err(GameError::IllegalAction);
        };
        let player_index = seat_index(seat);
        if !abilities_lost && facts.genesis_enemies_lose_stealth {
            let enemy = other_seat(seat);
            for unit in self
                .position
                .units
                .iter_mut()
                .filter(|unit| unit.controller == enemy && unit.stealthed)
            {
                unit.stealthed = false;
                let instance_id = unit.card.instance_id.clone();
                outcomes.push("stealth-lost", || {
                    json!({
                        "instanceId": instance_id,
                        "seat": enemy,
                        "sourceInstanceId": card_instance_id,
                    })
                });
            }
            self.revert_stealth_bound_controls(outcomes)?;
            if self.position.pending_deathrites.is_some() {
                // Resumes from the top: every enemy has already lost Stealth by then.
                return self.continue_resolution(
                    ResolutionContinuation::SiteGenesisTail(continuation),
                    outcomes,
                );
            }
        }
        if genesis_spell_draw_count > 0 {
            let count =
                u8::try_from(genesis_spell_draw_count).map_err(|_| GameError::IllegalAction)?;
            self.apply_genesis_draws(
                seat,
                &card_instance_id,
                DeckZone::Spellbook,
                count,
                outcomes,
            );
        }
        if self.position.terminal.is_some() {
            return Ok(());
        }
        if !abilities_lost && facts.genesis_discard_top_spells {
            self.apply_mill_library(seat, DeckZone::Spellbook, 2, &card_instance_id, outcomes);
        }
        if !abilities_lost && self.position.terminal.is_none() && defer_token {
            self.position.pending_genesis_token = PendingField::Pending(PendingGenesisToken {
                cell,
                seat,
                source_instance_id: card_instance_id.clone(),
            });
            self.position.phase = Phase::Genesis;
        }
        self.begin_hidden_spell_genesis(
            seat,
            &card_instance_id,
            !abilities_lost && facts.genesis_may_bottom_next_spell,
            !abilities_lost && facts.genesis_reorder_next_spells,
        );
        if self.position.terminal.is_none()
            && let Some(rubble_cell) = create_rubble_at
        {
            let avatar_instance_id = self.position.players[player_index]
                .avatar
                .card
                .instance_id
                .clone();
            let rubble_instance_id = identity_hash(&json!({
                "cell": rubble_cell,
                "kind": "rubble",
                "sourceInstanceId": avatar_instance_id,
                "stateVersion": origin_state_version,
            }))?;
            self.position.rubble[rubble_cell.index()] = Some(rubble_instance_id.clone());
            outcomes.push("rubble-created", || {
                json!({
                    "cell": rubble_cell,
                    "instanceId": rubble_instance_id,
                    "sourceInstanceId": avatar_instance_id,
                })
            });
            // Adjacent rubble fills the void the same way a played site does.
            self.settle_covered_layers(rubble_cell, false);
            self.settle_region_occupancy(outcomes)?;
        }
        if self.position.terminal.is_none() && !abilities_lost && facts.genesis_program.is_some() {
            if create_rubble_at.is_some() {
                return Err(GameError::UnsupportedMechanic(
                    "ordering a site Genesis program with the Avatar's Rubble is unresolved"
                        .to_owned(),
                ));
            }
            self.begin_site_genesis_program(seat, cell, &card_instance_id, outcomes)?;
        }
        Ok(())
    }

    /// Gives every generated object the same deterministic identity and token provenance.
    pub(super) fn create_token_card(
        &self,
        owner: Seat,
        token_card_id: &str,
        source_instance_id: &IdentityHash,
        cell: Cell,
        ordinal: usize,
        origin_state_version: u64,
    ) -> Result<CardInstance, GameError> {
        let index = self
            .rules
            .cards
            .binary_search_by(|definition| definition.id.as_str().cmp(token_card_id))
            .map_err(|_| invalid("token effect lacks its referenced definition"))?;
        let token = match &self.rules.cards[index].facts {
            CardFacts::Minion(facts) => facts.token,
            CardFacts::Artifact(facts) => facts.token,
            _ => false,
        };
        if !token {
            return Err(invalid("token effect must reference a token"));
        }
        Ok(CardInstance {
            realm_entry: 0,
            card_id: CardId(
                u16::try_from(index)
                    .map_err(|_| invalid("manifest contains too many card definitions"))?,
            ),
            instance_id: identity_hash(&json!({
                "cardId": token_card_id, "cell": cell, "ordinal": ordinal, "owner": owner,
                "source": "token", "sourceInstanceId": source_instance_id, "stateVersion": origin_state_version,
            }))?,
            owner,
            source: CardSource::Token,
        })
    }

    pub(super) fn create_token_unit(
        &self,
        owner: Seat,
        token_card_id: &str,
        source_instance_id: &IdentityHash,
        location: Location,
        ordinal: usize,
        origin_state_version: u64,
    ) -> Result<UnitPosition, GameError> {
        if !self.token_may_enter_location(owner, token_card_id, location)? {
            return Err(GameError::IllegalAction);
        }
        let cell = location.cell;
        let card = self.create_token_card(
            owner,
            token_card_id,
            source_instance_id,
            cell,
            ordinal,
            origin_state_version,
        )?;
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        let CardFacts::Minion(facts) = &definition.facts else {
            return Err(invalid(
                "token effect lacks its referenced token minion definition",
            ));
        };
        if !facts.token {
            return Err(invalid(
                "token effect lacks its referenced token minion definition",
            ));
        }
        let occupied_cells = Self::token_anchor_footprint(facts, cell);
        if facts.occupies_square_area_two && occupied_cells.is_none() {
            return Err(GameError::IllegalAction);
        }
        Ok(self.without_silenced_entry_marks(UnitPosition {
            card,
            carried_lance_count: facts.lance_count.unwrap_or(0),
            controller: owner,
            damage: 0,
            death_marked: false,
            disable_effects: Vec::new(),
            disabled_until_damaged: false,
            last_activated_turn: None,
            last_damaged_turn: None,
            last_dropped_artifacts_turn: None,
            last_interacted_turn: None,
            last_picked_up_artifacts_turn: None,
            location: cell,
            occupied_cells,
            rings_realm: false,
            planar_gate_voidwalk: false,
            skips_next_untap: false,
            region: location.region,
            stealthed: facts.stealth,
            summoning_sickness: true,
            tapped: false,
            temporary_modifiers: TemporaryModifiers::new(),
            warded: Self::facts_start_warded(facts),
        }))
    }

    /// Places a token minion and resolves its printed Genesis, including optional damage choices.
    pub(super) fn finish_token_entry(
        &mut self,
        seat: Seat,
        token: UnitPosition,
        source_instance_id: &IdentityHash,
        mana_paid: u64,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.finish_token_entries(
            vec![TokenEntryContinuation {
                seat,
                token,
                source_instance_id: source_instance_id.clone(),
                mana_paid,
            }],
            outcomes,
        )
    }

    pub(super) fn enter_token_unit(
        &mut self,
        entry: TokenEntryContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let TokenEntryContinuation {
            seat,
            token,
            source_instance_id,
            mana_paid,
        } = entry;
        let card_id = token.card.card_id;
        let card_instance_id = token.card.instance_id.clone();
        let token_owner = token.card.owner;
        let cell = token.location;
        let region = token.region;
        let occupied_cells = token.occupied_cells;
        let lance_count = token.carried_lance_count;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let is_token = facts.token;
        let token_card_id = self.rules.cards[usize::from(card_id.0)].id.clone();
        let mut token = token;
        token.card.enter_realm()?;
        self.position.units.push(token);
        self.record_arrival(&card_instance_id)?;
        self.record_entry(&card_instance_id, &[])?;
        self.reject_late_turn_triggers()?;
        outcomes.push("minion-summoned", || {
            let mut payload = json!({
                "cardId": token_card_id,
                "cell": cell,
                "instanceId": card_instance_id.clone(),
                "manaPaid": mana_paid,
                "owner": token_owner,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "token": is_token,
            });
            if region != Region::Surface {
                payload["region"] = json!(region);
            }
            if let Some(cells) = occupied_cells {
                payload["occupiedCells"] = json!(cells);
            }
            payload
        });
        if lance_count > 0 {
            let lance_bearer = card_instance_id.clone();
            outcomes.push("lance-gained", || {
                json!({
                    "bearerInstanceId": lance_bearer.clone(),
                    "count": lance_count,
                    "sourceInstanceId": lance_bearer,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_replace_rubble_action(
        &mut self,
        seat: Seat,
        target_cell: Cell,
        target_rubble_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let player_index = seat_index(seat);
        let player = &self.position.players[player_index];
        let CardFacts::Avatar(avatar_facts) =
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::Main
            || !avatar_facts.replace_adjacent_rubble_with_top_atlas_site
            || player.avatar.tapped
            || !player
                .avatar
                .location
                .bordering(crate::board::JoinedEdges::default())
                .any(|cell| cell == target_cell)
            || self.position.rubble[target_cell.index()].as_ref() != Some(target_rubble_instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        self.position.players[player_index].avatar.tapped = true;
        let origin_state_version = self.position.state_version;
        self.position.state_version += 1;
        self.play_top_site_on_rubble(
            seat,
            target_cell,
            target_rubble_instance_id,
            origin_state_version,
            outcomes,
        )
    }

    /// Plays `seat`'s top atlas card onto one Rubble and resolves its Genesis.
    pub(super) fn play_top_site_on_rubble(
        &mut self,
        seat: Seat,
        target_cell: Cell,
        target_rubble_instance_id: &IdentityHash,
        origin_state_version: u64,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.play_top_site(
            seat,
            target_cell,
            target_rubble_instance_id,
            origin_state_version,
            true,
            outcomes,
        )
    }

    /// The same, where the caller may have put the Rubble there only to hold the place.
    pub(super) fn play_top_site(
        &mut self,
        seat: Seat,
        target_cell: Cell,
        target_rubble_instance_id: &IdentityHash,
        origin_state_version: u64,
        rubble_was_there: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let player_index = seat_index(seat);
        let top = self.position.players[player_index]
            .atlas
            .first()
            .ok_or(GameError::IllegalAction)?;
        let definition = &self.rules.cards[usize::from(top.card_id.0)];
        let CardFacts::Site(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        let replacing_with_water = facts.elements.contains(Element::Water);
        let defer_token = facts.genesis_pay_one_mana_to_summon_token.is_some();
        let warded = facts.ward && !self.site_facts_abilities_lost(target_cell, facts);
        let compact_card_id = top.card_id;
        let (genesis_gain_mana, genesis_spell_draw_count) =
            self.site_genesis_gain_and_draws(seat, target_cell, compact_card_id, facts);
        let card = self.position.players[player_index].atlas.remove(0);
        let card_id = self.rules.cards[usize::from(card.card_id.0)].id.clone();
        let card_instance_id = card.instance_id.clone();
        let player = &mut self.position.players[player_index];
        player.domain_established = true;
        player.gain_mana(1)?;
        self.position.rubble[target_cell.index()] = None;
        let mut card = card;
        card.enter_realm()?;
        self.position.sites[target_cell.index()] = Some(SitePosition {
            card,
            controller: seat,
            last_flight_turn: None,
            warded,
        });
        self.record_new_form_site(target_cell);
        self.drop_departed_site_floods();
        self.settle_covered_layers(target_cell, replacing_with_water);
        self.settle_overlay_layers(std::slice::from_ref(&target_cell));
        if rubble_was_there {
            outcomes.push("rubble-replaced", || {
                json!({
                    "cell": target_cell,
                    "instanceId": target_rubble_instance_id,
                    "targetSiteInstanceId": card_instance_id,
                })
            });
        }
        outcomes.push("site-played", || {
            json!({
                "cardId": card_id,
                "cell": target_cell,
                "instanceId": card_instance_id,
                "seat": seat,
            })
        });
        let continuation = SiteGenesisContinuation {
            card_id: compact_card_id,
            card_instance_id,
            cell: target_cell,
            create_rubble_at: None,
            defer_token,
            from_top_atlas: true,
            genesis_gain_mana,
            genesis_spell_draw_count,
            genesis_token_choice: None,
            origin_state_version,
            seat,
        };
        self.settle_region_occupancy(outcomes)?;
        self.continue_resolution(ResolutionContinuation::SiteGenesis(continuation), outcomes)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one site-destruction transaction keeps validation, terrain, cemetery, and event order atomic"
    )]
    pub(super) fn apply_site_destruction_action(
        &mut self,
        seat: Seat,
        source_site_instance_id: &IdentityHash,
        target_cell: Cell,
        target_site_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
        {
            return Err(GameError::IllegalAction);
        }
        let (source_cell, source) = Cell::ALL
            .into_iter()
            .find_map(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .filter(|site| site.card.instance_id == *source_site_instance_id)
                    .cloned()
                    .map(|site| (cell, site))
            })
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Site(source_facts) =
            &self.rules.cards[usize::from(source.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let target_site = self.position.sites[target_cell.index()].clone();
        let target_rubble = self.position.rubble[target_cell.index()].clone();
        let target_matches = target_site
            .as_ref()
            .is_some_and(|site| site.card.instance_id == *target_site_instance_id)
            || target_rubble.as_ref() == Some(target_site_instance_id);
        let nearby = source_cell == target_cell
            || source_cell
                .bordering(crate::board::JoinedEdges::default())
                .chain(source_cell.diagonals(crate::board::JoinedEdges::default()))
                .any(|cell| cell == target_cell);
        if source.controller != seat
            || !source_facts.sacrifice_to_destroy_nearby_site
            || self.site_abilities_lost(source_cell)
            || !target_matches
            || !nearby
        {
            return Err(GameError::IllegalAction);
        }
        let target_protected = if let Some(target) = &target_site {
            let CardFacts::Site(facts) =
                &self.rules.cards[usize::from(target.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            facts.cannot_be_moved_destroyed_or_modified && !self.site_abilities_lost(target_cell)
        } else {
            false
        };
        let source_owner = source.card.owner;
        outcomes.push("site-sacrificed", || {
            json!({
                "cell": source_cell,
                "instanceId": source_site_instance_id,
                "owner": source_owner,
                "sourceInstanceId": source_site_instance_id,
            })
        });
        // The sacrifice is already paid when a Ward stops the destruction. Any Ward does, whoever
        // controls the site, but nothing protects the site being sacrificed.
        let target_warded = !target_protected
            && source_cell != target_cell
            && target_site.is_some()
            && self.consume_site_ward(target_cell, target_site_instance_id, outcomes)?;
        if !target_warded {
            outcomes.push(
                if target_protected {
                    "site-destruction-prevented"
                } else {
                    "site-destroyed"
                },
                || {
                    let mut payload = json!({
                        "cell": target_cell,
                        "instanceId": target_site_instance_id,
                        "sourceInstanceId": source_site_instance_id,
                    });
                    if let Some(target) = &target_site {
                        payload["owner"] = json!(target.card.owner);
                    }
                    payload
                },
            );
        }

        if target_site.is_none() {
            self.end_floods_on_destroyed_rubble(target_cell);
        }
        let mut destroyed = vec![(source_cell, source)];
        if !target_protected
            && !target_warded
            && let Some(target) = target_site
            && !destroyed
                .iter()
                .any(|(_, site)| site.card.instance_id == target.card.instance_id)
        {
            destroyed.push((target_cell, target));
        }
        let (destroyed_cards, rubble) =
            self.destroy_sites_into_rubble(destroyed, source_site_instance_id)?;
        self.settle_region_occupancy(outcomes)?;
        if self.position.terminal.is_some() {
            return Err(GameError::UnsupportedMechanic(
                "terminal site destruction has an unowned local tail".to_owned(),
            ));
        }
        for card in destroyed_cards {
            self.position.players[seat_index(card.owner)]
                .cemetery
                .push(card);
        }
        let rubble_start = outcomes.len();
        for (cell, instance_id) in rubble {
            outcomes.push("rubble-created", || {
                json!({
                    "cell": cell,
                    "instanceId": instance_id,
                    "sourceInstanceId": source_site_instance_id,
                })
            });
        }
        outcomes.move_tail_before_completion(rubble_start);
        self.position.state_version += 1;
        Ok(())
    }

    /// Flies one controlled site to a nearby empty cell, carrying everything standing on it.
    ///
    /// The site keeps its identity and controller, so only its cell changes; oversized units are
    /// left behind because they never stood on the flying site alone. Arrival fills the void the
    /// same way playing a site or creating rubble does, so occupants already there surface.
    /// Whatever the departure or arrival strands is settled afterwards by the ordinary region rules.
    pub(super) fn apply_site_flight_action(
        &mut self,
        seat: Seat,
        source_site_instance_id: &IdentityHash,
        target_cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::Main
            || self.position.active_seat != seat
            || self.position.decision_seat != seat
            || self.elemental_affinities(seat)[3] < SITE_FLIGHT_AIR_THRESHOLD
        {
            return Err(GameError::IllegalAction);
        }
        let (source_cell, source) = Cell::ALL
            .into_iter()
            .find_map(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .filter(|site| site.card.instance_id == *source_site_instance_id)
                    .cloned()
                    .map(|site| (cell, site))
            })
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(source.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let nearby = source_cell
            .bordering(crate::board::JoinedEdges::default())
            .chain(source_cell.diagonals(crate::board::JoinedEdges::default()))
            .any(|cell| cell == target_cell);
        if source.controller != seat
            || !facts.fly_to_nearby_void_once_per_turn_at_air_threshold
            || facts.cannot_be_moved_destroyed_or_modified
            || self.site_abilities_lost(source_cell)
            || source.last_flight_turn == Some(self.position.turn_number)
            || !nearby
            || self.surface_location_exists(target_cell)
        {
            return Err(GameError::IllegalAction);
        }

        let mut carried_avatar_instance_ids = Vec::new();
        for carried_seat in [Seat::North, Seat::South] {
            let avatar = &mut self.position.players[seat_index(carried_seat)].avatar;
            if avatar.location == source_cell {
                avatar.location = target_cell;
                carried_avatar_instance_ids.push(avatar.card.instance_id.clone());
            }
        }
        let mut carried_minion_instance_ids = Vec::new();
        for unit in &mut self.position.units {
            if unit.location == source_cell && !unit.is_large() {
                unit.location = target_cell;
                carried_minion_instance_ids.push(unit.card.instance_id.clone());
            }
        }
        let mut carried_artifact_instance_ids = Vec::new();
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, .. } = &mut artifact.placement
                && *location == source_cell
            {
                *location = target_cell;
                carried_artifact_instance_ids.push(artifact.card.instance_id.clone());
            }
        }
        // An Aura on this square alone goes along; a larger one covers the squares it was cast on.
        let mut carried_aura_instance_ids = Vec::new();
        for aura in &mut self.position.auras {
            if aura.cells.as_slice() != [source_cell] {
                continue;
            }
            aura.cells = vec![target_cell];
            if aura.visited_cells.remove(&source_cell) {
                aura.visited_cells.insert(target_cell);
            }
            let instance_id = &aura.card.instance_id;
            for area in &mut self.position.immobile_areas {
                if area.source_instance_id == *instance_id {
                    area.cells = BTreeSet::from([target_cell]);
                }
            }
            carried_aura_instance_ids.push(instance_id.clone());
        }
        self.position.sites[source_cell.index()] = None;
        self.position.sites[target_cell.index()] = Some(SitePosition {
            last_flight_turn: Some(self.position.turn_number),
            ..source
        });
        self.refuse_carried_entry(&carried_minion_instance_ids, target_cell)?;
        // Arrival fills the void the same way playing a site or creating rubble does.
        self.settle_covered_layers(target_cell, self.is_water_site(target_cell));
        outcomes.push("site-flown", || {
            let mut payload = json!({
                "carriedArtifactInstanceIds": carried_artifact_instance_ids,
                "carriedAvatarInstanceIds": carried_avatar_instance_ids,
                "carriedMinionInstanceIds": carried_minion_instance_ids,
                "from": source_cell,
                "instanceId": source_site_instance_id,
                "seat": seat,
                "to": target_cell,
            });
            if !carried_aura_instance_ids.is_empty() {
                payload["carriedAuraInstanceIds"] = json!(carried_aura_instance_ids);
            }
            payload
        });
        self.settle_overlay_layers(std::slice::from_ref(&target_cell));
        self.settle_region_occupancy(outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// Whether a player who plays a site at `cell` can then pay one mana for its Genesis
    /// token: the site's own mana, and any mana its Genesis gives, first repay a deficit.
    pub(super) fn can_pay_played_site_token(
        &self,
        seat: Seat,
        cell: Cell,
        card_id: CardId,
        facts: &SiteFacts,
    ) -> bool {
        let player = &self.position.players[seat_index(seat)];
        let gained = 1 + u32::from(
            self.site_genesis_gain_and_draws(seat, cell, card_id, facts)
                .0
                .unwrap_or(0),
        );
        u32::from(player.mana) + gained > u32::from(player.mana_deficit)
    }

    /// A site stopped supplying its controller's mana. Only the active player holds mana,
    /// and the next turn counts sites afresh, so nothing changes on the other player's turn.
    pub(super) fn site_left_control(&mut self, controller: Seat) -> Result<(), GameError> {
        if controller != self.position.active_seat {
            return Ok(());
        }
        self.position.players[seat_index(controller)].lose_mana(1)
    }

    /// Replaces every destroyed site with Rubble, drains the Water layer a current Water site
    /// supported into the relative underground layer for loose Artifacts and units, and hands
    /// back the destroyed cards with the Rubble identities they left behind.
    #[expect(
        clippy::type_complexity,
        reason = "the caller settles the destroyed cards and the Rubble receipts on separate schedules"
    )]
    pub(super) fn destroy_sites_into_rubble(
        &mut self,
        mut destroyed: Vec<(Cell, SitePosition)>,
        source_instance_id: &IdentityHash,
    ) -> Result<(Vec<CardInstance>, Vec<(Cell, IdentityHash)>), GameError> {
        destroyed.sort_unstable_by_key(|(cell, _)| *cell);
        let mut flooded = destroyed
            .iter()
            .filter(|(cell, _)| self.is_water_site(*cell))
            .map(|(cell, _)| *cell)
            .collect::<BTreeSet<_>>();
        let mut rubble = Vec::with_capacity(destroyed.len());
        let mut destroyed_cards = Vec::with_capacity(destroyed.len());
        for (cell, site) in destroyed {
            self.forget_site_entry_usage(&site.card);
            self.site_left_control(site.controller)?;
            self.position.sites[cell.index()] = None;
            let rubble_instance_id = identity_hash(&json!({
                "cell": cell,
                "destroyedSiteInstanceId": site.card.instance_id,
                "kind": "rubble",
                "sourceInstanceId": source_instance_id,
            }))?;
            self.position.rubble[cell.index()] = Some(rubble_instance_id.clone());
            destroyed_cards.push(site.card);
            rubble.push((cell, rubble_instance_id));
        }
        self.drop_departed_site_floods();
        flooded.retain(|cell| !self.is_water_site(*cell));
        for unit in &mut self.position.units {
            if unit.region == Region::Underwater
                && Self::unit_occupied_cells(unit)
                    .iter()
                    .any(|cell| flooded.contains(cell))
            {
                unit.region = Region::Underground;
            }
        }
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, region } = &mut artifact.placement
                && flooded.contains(location)
                && *region == Region::Underwater
            {
                *region = Region::Underground;
            }
        }
        Ok((destroyed_cards, rubble))
    }

    pub(super) fn consume_site_ward(
        &mut self,
        cell: Cell,
        target_site_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let site = self.position.sites[cell.index()]
            .as_mut()
            .filter(|site| site.card.instance_id == *target_site_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if !site.warded {
            return Ok(false);
        }
        site.warded = false;
        outcomes.push("ward-broken", || {
            json!({
                "cell": cell,
                "instanceId": target_site_instance_id,
            })
        });
        Ok(true)
    }

    pub(super) fn apply_grant_ward_site(
        &mut self,
        cell: Cell,
        target_site_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let site = self.position.sites[cell.index()]
            .as_mut()
            .filter(|site| site.card.instance_id == *target_site_instance_id)
            .ok_or(GameError::IllegalAction)?;
        // A Ward would modify the site.
        let protected = matches!(
            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
            CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
        );
        if !site.warded && !protected {
            site.warded = true;
            outcomes.push("site-warded", || {
                json!({
                    "cell": cell,
                    "instanceId": target_site_instance_id,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_destroy_target_site(
        &mut self,
        cell: Cell,
        target_site_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.consume_site_ward(cell, target_site_instance_id, outcomes)? {
            return Ok(());
        }
        let target_site = self.position.sites[cell.index()]
            .as_ref()
            .filter(|site| site.card.instance_id == *target_site_instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let target_protected = matches!(
            &self.rules.cards[usize::from(target_site.card.card_id.0)].facts,
            CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
        ) && !self.site_abilities_lost(cell);
        let owner = target_site.card.owner;
        outcomes.push(
            if target_protected {
                "site-destruction-prevented"
            } else {
                "site-destroyed"
            },
            || {
                json!({
                    "cell": cell,
                    "instanceId": target_site_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            },
        );
        if target_protected {
            return Ok(());
        }
        let (destroyed_cards, rubble) =
            self.destroy_sites_into_rubble(vec![(cell, target_site)], source_instance_id)?;
        self.settle_region_occupancy(outcomes)?;
        if self.position.terminal.is_some() {
            return Err(GameError::UnsupportedMechanic(
                "terminal target-site destruction has an unowned local tail".to_owned(),
            ));
        }
        for card in destroyed_cards {
            self.position.players[seat_index(card.owner)]
                .cemetery
                .push(card);
        }
        for (rubble_cell, instance_id) in rubble {
            outcomes.push("rubble-created", || {
                json!({
                    "cell": rubble_cell,
                    "instanceId": instance_id,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    /// Remaps occupants of a returned site into the void so they banish instead of dying as if
    /// stranded on missing terrain. Return-site leaves no rubble, so every region at that cell is
    /// gone. A 2×2 that occupies the cell from a different anchor is still an occupant.
    pub(super) fn remap_returned_site_occupants_to_void(&mut self, cell: Cell) {
        for unit in &mut self.position.units {
            if unit.region != Region::Void && Self::unit_occupies_cell(unit, cell) {
                unit.region = Region::Void;
                unit.planar_gate_voidwalk = false;
            }
        }
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, region } = &mut artifact.placement
                && *location == cell
                && *region != Region::Void
            {
                *region = Region::Void;
            }
        }
    }

    /// Returns a real site to its owner's Atlas hand and remaps occupants into the void so they
    /// banish instead of dying as if stranded on missing terrain.
    pub(super) fn apply_return_target_site_to_owner_hand(
        &mut self,
        cell: Cell,
        target_site_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let target_site = self.position.sites[cell.index()]
            .as_ref()
            .filter(|site| site.card.instance_id == *target_site_instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        let target_protected = matches!(
            &self.rules.cards[usize::from(target_site.card.card_id.0)].facts,
            CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
        ) && !self.site_abilities_lost(cell);
        let owner = target_site.card.owner;
        let card_id = self.rules.cards[usize::from(target_site.card.card_id.0)]
            .id
            .clone();
        if target_protected {
            outcomes.push("site-return-prevented", || {
                json!({
                    "cell": cell,
                    "instanceId": target_site_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
            return Ok(());
        }
        self.remap_returned_site_occupants_to_void(cell);
        let card = target_site.card;
        self.forget_site_entry_usage(&card);
        self.site_left_control(target_site.controller)?;
        self.position.sites[cell.index()] = None;
        self.drop_departed_site_floods();
        self.position.players[seat_index(owner)]
            .hand_atlas
            .push(card);
        outcomes.push("site-returned-to-hand", || {
            json!({
                "cardId": card_id,
                "cell": cell,
                "instanceId": target_site_instance_id,
                "owner": owner,
                "seat": owner,
                "sourceInstanceId": source_instance_id,
            })
        });
        self.settle_region_occupancy(outcomes)?;
        Ok(())
    }

    pub(super) fn take_targeted_artifact(
        &mut self,
        instance_id: &IdentityHash,
    ) -> Result<ArtifactPosition, GameError> {
        let index = self
            .position
            .artifacts
            .iter()
            .position(|artifact| artifact.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        Ok(self.position.artifacts.remove(index))
    }

    pub(super) fn apply_destroy_own_artifact_at_location_for_area_damage(
        &mut self,
        seat: Seat,
        target_artifact_instance_id: &IdentityHash,
        expected_location: Option<Location>,
        amount: u8,
        (source_instance_id, card, origin): (&IdentityHash, CardId, DamageOrigin),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let artifact = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *target_artifact_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if artifact.card.owner != seat && !Self::artifact_controlled_by(artifact, seat) {
            return Err(GameError::IllegalAction);
        }
        let location = self.artifact_location(artifact)?;
        if expected_location.is_some_and(|expected| expected != location) {
            return Err(GameError::IllegalAction);
        }
        // A bearer is at the location too. It takes the damage without what the artifact gave it,
        // and whoever dies from either dies together.
        self.destroy_artifact_without_settlement(
            target_artifact_instance_id,
            source_instance_id,
            outcomes,
        )?;
        let targets = self
            .units_at_location(location)
            .into_iter()
            .map(|(instance_id, kind, target_seat)| {
                let status = self.unit_damage_status(kind, target_seat, &instance_id)?;
                Ok((instance_id, kind, target_seat, status))
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        for (instance_id, _, _, _) in &targets {
            outcomes.push("magic-damage-allocated", || {
                json!({
                    "amount": amount,
                    "sourceInstanceId": source_instance_id,
                    "targetInstanceId": instance_id,
                })
            });
        }
        let mut dead_minions = Vec::new();
        let mut defeated_avatars = Vec::new();
        for (instance_id, kind, target_seat, status) in targets {
            let damage = self.apply_simple_damage_with_status(
                kind,
                target_seat,
                &instance_id,
                u16::from(amount),
                UnitDamageSource {
                    card,
                    origin,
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
        let DamageCasualties {
            minions: dead_minions,
            avatars: defeated_avatars,
        } = self.finish_damage_group(dead_minions, defeated_avatars, outcomes)?;
        if !dead_minions.is_empty() || !defeated_avatars.is_empty() {
            self.begin_minion_deaths(
                &dead_minions,
                &defeated_avatars,
                Phase::Main,
                self.position.active_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    pub(super) fn apply_destroy_target_artifact(
        &mut self,
        target_artifact_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.destroy_artifact_without_settlement(
            target_artifact_instance_id,
            source_instance_id,
            outcomes,
        )?;
        self.settle_static_power_deaths(outcomes)
    }

    pub(super) fn destroy_artifact_without_settlement(
        &mut self,
        target_artifact_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let artifact = self.take_targeted_artifact(target_artifact_instance_id)?;
        let owner = artifact.card.owner;
        let card_id = self.rules.cards[usize::from(artifact.card.card_id.0)]
            .id
            .clone();
        if artifact.card.source == CardSource::Token {
            outcomes.push("artifact-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_artifact_instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .cemetery
                .push(artifact.card);
            outcomes.push("artifact-destroyed", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_artifact_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }

    pub(super) fn apply_return_target_artifact_to_owner_hand(
        &mut self,
        target_artifact_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let artifact = self.take_targeted_artifact(target_artifact_instance_id)?;
        let owner = artifact.card.owner;
        let card_id = self.rules.cards[usize::from(artifact.card.card_id.0)]
            .id
            .clone();
        if artifact.card.source == CardSource::Token {
            outcomes.push("artifact-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_artifact_instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .hand_spellbook
                .push(artifact.card);
            outcomes.push("artifact-returned-to-hand", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_artifact_instance_id,
                    "owner": owner,
                    "seat": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        self.settle_static_power_deaths(outcomes)?;
        Ok(())
    }

    pub(super) fn take_targeted_aura(
        &mut self,
        instance_id: &IdentityHash,
    ) -> Result<AuraPosition, GameError> {
        let index = self
            .position
            .auras
            .iter()
            .position(|aura| aura.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        self.keep_aura_disables(index);
        Ok(self.position.auras.remove(index))
    }

    pub(super) fn apply_destroy_target_aura(
        &mut self,
        target_aura_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let cells = self.destroy_aura_without_settlement(
            target_aura_instance_id,
            source_instance_id,
            outcomes,
        )?;
        if !cells.is_empty() {
            self.settle_after_removed_terrain_aura(&cells, outcomes)?;
        }
        Ok(())
    }

    /// Returns the squares whose terrain the aura had changed, for the caller to settle.
    pub(super) fn destroy_aura_without_settlement(
        &mut self,
        target_aura_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<Cell>, GameError> {
        let aura = self.take_targeted_aura(target_aura_instance_id)?;
        let overlay_cells = self
            .aura_changes_site_water(&aura)
            .then(|| aura.cells.clone())
            .unwrap_or_default();
        let owner = aura.card.owner;
        let card_id = self.rules.cards[usize::from(aura.card.card_id.0)]
            .id
            .clone();
        self.position
            .immobile_areas
            .retain(|area| area.source_instance_id != *target_aura_instance_id);
        if aura.card.source == CardSource::Token {
            outcomes.push("aura-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_aura_instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .cemetery
                .push(aura.card);
            outcomes.push("aura-destroyed", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_aura_instance_id,
                    "owner": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(overlay_cells)
    }

    pub(super) fn apply_return_target_aura_to_owner_hand(
        &mut self,
        target_aura_instance_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let aura = self.take_targeted_aura(target_aura_instance_id)?;
        let overlay_cells = self
            .aura_changes_site_water(&aura)
            .then(|| aura.cells.clone());
        let owner = aura.card.owner;
        let card_id = self.rules.cards[usize::from(aura.card.card_id.0)]
            .id
            .clone();
        self.position
            .immobile_areas
            .retain(|area| area.source_instance_id != *target_aura_instance_id);
        if aura.card.source == CardSource::Token {
            outcomes.push("aura-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_aura_instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .hand_spellbook
                .push(aura.card);
            outcomes.push("aura-returned-to-hand", || {
                json!({
                    "cardId": card_id,
                    "instanceId": target_aura_instance_id,
                    "owner": owner,
                    "seat": owner,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        if let Some(cells) = overlay_cells {
            self.settle_after_removed_terrain_aura(&cells, outcomes)?;
        }
        Ok(())
    }

    pub(super) fn site_genesis_reorder_next_spells(
        &self,
        source_instance_id: &IdentityHash,
    ) -> bool {
        self.position.sites.iter().flatten().any(|site| {
            site.card.instance_id == *source_instance_id
                && matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.genesis_reorder_next_spells
                )
        })
    }

    pub(super) fn begin_hidden_spell_genesis(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        may_bottom_next_spell: bool,
        reorder_next_spells: bool,
    ) {
        if self.position.terminal.is_some() {
            return;
        }
        let spell_count = self.position.players[seat_index(seat)].spellbook.len();
        if may_bottom_next_spell && spell_count > 0 {
            self.position.pending_genesis_spell = PendingField::Pending(PendingGenesisSpell {
                seat,
                source_instance_id: source_instance_id.clone(),
            });
            self.position.phase = Phase::Genesis;
        } else if reorder_next_spells && spell_count > 0 {
            self.position.pending_genesis_spell_order =
                PendingField::Pending(PendingGenesisSpellOrder {
                    count: match spell_count {
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    },
                    seat,
                    source_instance_id: source_instance_id.clone(),
                });
            self.position.phase = Phase::Genesis;
        }
    }

    pub(super) fn apply_resolve_genesis_spell(
        &mut self,
        seat: Seat,
        choice: GenesisSpellChoice,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let PendingField::Pending(pending) = &self.position.pending_genesis_spell else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::Genesis || pending.seat != seat {
            return Err(GameError::IllegalAction);
        }
        let source_instance_id = pending.source_instance_id.clone();
        let player = &mut self.position.players[seat_index(seat)];
        if player.spellbook.is_empty() {
            return Err(GameError::IllegalAction);
        }
        if choice == GenesisSpellChoice::BottomNext {
            let card = player.spellbook.remove(0);
            player.spellbook.push(card);
        }
        self.position.pending_genesis_spell = PendingField::Resolved;
        self.position.state_version += 1;
        outcomes.push(
            if choice == GenesisSpellChoice::BottomNext {
                "spell-bottomed"
            } else {
                "spell-kept"
            },
            || {
                json!({
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            },
        );
        let reorder_next_spells = self.site_genesis_reorder_next_spells(&source_instance_id);
        self.begin_hidden_spell_genesis(seat, &source_instance_id, false, reorder_next_spells);
        if !matches!(
            self.position.pending_genesis_spell_order,
            PendingField::Pending(_)
        ) {
            self.position.phase = Phase::Main;
        }
        Ok(())
    }

    pub(super) fn apply_resolve_genesis_spell_order(
        &mut self,
        seat: Seat,
        order: &[u8],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let PendingField::Pending(pending) = &self.position.pending_genesis_spell_order else {
            return Err(GameError::IllegalAction);
        };
        let count = usize::from(pending.count);
        if self.position.phase != Phase::Genesis
            || pending.seat != seat
            || order.len() != count
            || self.position.players[seat_index(seat)].spellbook.len() < count
        {
            return Err(GameError::IllegalAction);
        }
        let mut seen = [false; 3];
        for index in order.iter().copied().map(usize::from) {
            let Some(was_seen) = seen.get_mut(index) else {
                return Err(GameError::IllegalAction);
            };
            if *was_seen {
                return Err(GameError::IllegalAction);
            }
            *was_seen = true;
        }
        let source_instance_id = pending.source_instance_id.clone();
        let player = &mut self.position.players[seat_index(seat)];
        let top = player.spellbook[..count].to_vec();
        for (target, source) in order.iter().copied().map(usize::from).enumerate() {
            player.spellbook[target] = top[source].clone();
        }
        self.position.pending_genesis_spell_order = PendingField::Resolved;
        self.position.phase = Phase::Main;
        self.position.state_version += 1;
        outcomes.push("spells-reordered", || {
            json!({
                "count": count,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        Ok(())
    }

    pub(super) fn apply_resolve_genesis_token(
        &mut self,
        seat: Seat,
        choice: GenesisTokenChoice,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let PendingField::Pending(pending) = &self.position.pending_genesis_token else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::Genesis || pending.seat != seat {
            return Err(GameError::IllegalAction);
        }
        let site = self.position.sites[pending.cell.index()]
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if site.card.instance_id != pending.source_instance_id {
            return Err(GameError::IllegalAction);
        }
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let token_card_id = facts
            .genesis_pay_one_mana_to_summon_token
            .as_deref()
            .ok_or(GameError::IllegalAction)?;
        let paid = choice == GenesisTokenChoice::PayOneMana;
        if paid
            && (self.position.players[seat_index(seat)].mana == 0
                || self.site_abilities_lost(pending.cell)
                || !self.token_may_enter_cell(seat, token_card_id, pending.cell)?)
        {
            return Err(GameError::IllegalAction);
        }
        let token = paid
            .then(|| {
                self.create_token_unit(
                    seat,
                    token_card_id,
                    &pending.source_instance_id,
                    Location {
                        cell: pending.cell,
                        region: Region::Surface,
                    },
                    0,
                    self.position.state_version,
                )
            })
            .transpose()?;
        let source_instance_id = pending.source_instance_id.clone();
        self.position.pending_genesis_token = PendingField::Resolved;
        self.position.phase = Phase::Main;
        if let Some(token) = token {
            self.position.players[seat_index(seat)].mana -= 1;
            self.finish_token_entry(seat, token, &source_instance_id, 1, outcomes)?;
        }
        self.position.state_version += 1;
        Ok(())
    }
}
