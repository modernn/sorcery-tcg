//! Start-of-turn and end-of-turn triggers.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn append_start_turn_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_start_turn else {
            return Err(GameError::IllegalAction);
        };
        if pending.seat != self.position.decision_seat
            || pending.remaining_trigger_instance_ids.is_empty()
        {
            return Err(GameError::IllegalAction);
        }
        for source_instance_id in &pending.remaining_trigger_instance_ids {
            if self
                .start_turn_site_artifact_life_loss_and_mana(pending.seat, source_instance_id)
                .is_some()
            {
                self.push_simple_start_turn_trigger(
                    actions,
                    source_instance_id,
                    "Resolve start-turn site life loss",
                );
                continue;
            }
            if self
                .start_turn_destroy_aura(pending.seat, source_instance_id)
                .is_some()
            {
                self.push_simple_start_turn_trigger(
                    actions,
                    source_instance_id,
                    "Resolve start-turn site destruction",
                );
                continue;
            }
            let Some(unit) = self.start_turn_trigger_unit(pending.seat, source_instance_id) else {
                continue;
            };
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            if facts.at_start_of_controller_turn_lure_nearby_enemy_minion {
                let choices = self.start_turn_lure_choices(unit)?;
                if choices.is_empty() {
                    self.push_simple_start_turn_trigger(
                        actions,
                        source_instance_id,
                        "Resolve start-turn lure",
                    );
                } else {
                    for (target_instance_id, destination) in choices {
                        self.push_action(
                            actions,
                            ActionDescriptor::ResolveStartTurnTrigger {
                                lure_destination: Some(destination),
                                lure_target_instance_id: Some(target_instance_id.clone()),
                                source_instance_id: source_instance_id.clone(),
                            },
                            format!(
                                "Lure minion {}… one step toward {}…",
                                &target_instance_id.as_str()
                                    [..15.min(target_instance_id.as_str().len())],
                                &source_instance_id.as_str()
                                    [..15.min(source_instance_id.as_str().len())]
                            ),
                        );
                    }
                }
                continue;
            }
            self.push_simple_start_turn_trigger(
                actions,
                source_instance_id,
                "Resolve start-turn trigger",
            );
        }
        Ok(())
    }

    pub(super) fn push_simple_start_turn_trigger(
        &self,
        actions: &mut Vec<IssuedAction>,
        source_instance_id: &IdentityHash,
        label: &str,
    ) {
        self.push_action(
            actions,
            ActionDescriptor::ResolveStartTurnTrigger {
                lure_destination: None,
                lure_target_instance_id: None,
                source_instance_id: source_instance_id.clone(),
            },
            format!(
                "{label} for {}…",
                &source_instance_id.as_str()[..15.min(source_instance_id.as_str().len())]
            ),
        );
    }

    pub(super) fn append_end_turn_aura_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_end_turn_aura else {
            return Err(GameError::IllegalAction);
        };
        if pending.seat != self.position.decision_seat {
            return Err(GameError::IllegalAction);
        }
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == pending.aura_instance_id)
        else {
            return Err(GameError::IllegalAction);
        };
        match pending.stage {
            EndTurnAuraStage::Random => {
                let outcome_instance_ids = pending
                    .outcome_instance_ids
                    .as_ref()
                    .ok_or(GameError::IllegalAction)?;
                for outcome_instance_id in outcome_instance_ids {
                    let descriptor = ActionDescriptor::ResolveEndTurnAuraRandom {
                        aura_instance_id: aura.card.instance_id.clone(),
                        outcome_instance_id: outcome_instance_id.clone(),
                    };
                    self.push_action(
                        actions,
                        descriptor,
                        format!(
                            "Lucky Charm chooses {}…",
                            &outcome_instance_id.as_str()
                                [..15.min(outcome_instance_id.as_str().len())]
                        ),
                    );
                }
            }
            EndTurnAuraStage::Move => {
                let CardFacts::Aura(facts) =
                    &self.rules.cards[usize::from(aura.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                if matches!(
                    facts.effect,
                    AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
                ) {
                    for cell in self.wildfire_unvisited_adjacent(aura) {
                        self.push_action(
                            actions,
                            ActionDescriptor::ResolveEndTurnAuraMove {
                                aura_instance_id: aura.card.instance_id.clone(),
                                cells: Some(vec![cell]),
                            },
                            format!("Move Aura to {cell}"),
                        );
                    }
                } else {
                    self.push_action(
                        actions,
                        ActionDescriptor::ResolveEndTurnAuraMove {
                            aura_instance_id: aura.card.instance_id.clone(),
                            cells: None,
                        },
                        "Decline end-turn Aura move".to_owned(),
                    );
                    for cells in Self::aura_covered_square(aura)
                        .into_iter()
                        .flat_map(Self::aura_one_step_areas)
                    {
                        self.push_action(
                            actions,
                            ActionDescriptor::ResolveEndTurnAuraMove {
                                aura_instance_id: aura.card.instance_id.clone(),
                                cells: Some(cells.to_vec()),
                            },
                            format!(
                                "Move Aura to {}",
                                cells
                                    .iter()
                                    .map(ToString::to_string)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn apply_resolve_random_outcome_action(
        &mut self,
        action: &IssuedAction,
        outcome_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::RandomChoice {
            return Err(GameError::IllegalAction);
        }
        self.settle_static_power_deaths(outcomes)?;
        if self.position.pending_deathrites.is_some() {
            self.position.state_version += 1;
            return Ok(());
        }
        let pending = self
            .position
            .pending_random_outcome
            .take()
            .ok_or(GameError::IllegalAction)?;
        if pending.seat != action.seat
            || !pending.outcome_instance_ids.contains(outcome_instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        self.position.phase = if matches!(
            pending.action,
            ActionDescriptor::ResolveStartTurnTrigger { .. }
        ) {
            Phase::StartTurn
        } else {
            Phase::Main
        };
        let deferred = IssuedAction {
            descriptor: pending.action,
            label: action.label.clone(),
            seat: pending.seat,
            state_version: self.position.state_version,
        };
        self.apply_action_with_log(&deferred, outcomes, random_draws, Some(outcome_instance_id))
    }

    #[expect(clippy::too_many_lines)]
    pub(super) fn apply_resolve_start_turn_trigger_action(
        &mut self,
        action: &IssuedAction,
        forced_random_outcome: Option<&IdentityHash>,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ResolveStartTurnTrigger {
            lure_destination,
            lure_target_instance_id,
            source_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let pending = self
            .position
            .pending_start_turn
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::StartTurn
            || pending.seat != action.seat
            || !pending
                .remaining_trigger_instance_ids
                .contains(source_instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        if self
            .start_turn_destroy_aura(action.seat, source_instance_id)
            .is_some()
        {
            if lure_destination.is_some() || lure_target_instance_id.is_some() {
                return Err(GameError::IllegalAction);
            }
            self.apply_start_turn_destroy_occupied_site(action.seat, source_instance_id, outcomes)?;
            return Ok(());
        }
        if let Some((amount, site_instance_id)) =
            self.start_turn_site_artifact_life_loss_and_mana(action.seat, source_instance_id)
        {
            if lure_destination.is_some() || lure_target_instance_id.is_some() {
                return Err(GameError::IllegalAction);
            }
            self.apply_avatar_life_loss(
                action.seat,
                u16::from(amount),
                source_instance_id,
                outcomes,
            );
            let player = &mut self.position.players[seat_index(action.seat)];
            player.gain_mana(u16::from(amount))?;
            outcomes.push("mana-gained", || {
                json!({
                    "amount": amount,
                    "seat": action.seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
            outcomes.push("start-turn-site-life-loss-triggered", || {
                json!({
                    "amount": amount,
                    "seat": action.seat,
                    "siteInstanceId": site_instance_id,
                    "sourceInstanceId": source_instance_id,
                })
            });
            self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let unit = self
            .start_turn_trigger_unit(action.seat, source_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let start_turn_draw_sites = facts.at_start_of_controller_turn_draw_sites;
        let start_turn_draw_spells = facts.at_start_of_controller_turn_draw_spells;
        let start_turn_mill_sites = facts.at_start_of_controller_turn_mill_sites;
        let start_turn_mill_spells = facts.at_start_of_controller_turn_mill_spells;
        let start_turn_gains_life = facts.at_start_of_controller_turn_controller_gains_life;
        let start_turn_loses_life = facts.at_start_of_controller_turn_controller_loses_life;
        let start_turn_gains_mana = facts.at_start_of_controller_turn_controller_gains_mana;
        let start_turn_here_damage = facts.at_start_of_controller_turn_damage_each_other_unit_here;
        let start_turn_lure = facts.at_start_of_controller_turn_lure_nearby_enemy_minion;
        let start_turn_teleport = facts.at_start_of_controller_turn_teleport_to_random_site_or_void;
        let library_stack = [
            start_turn_draw_sites.map(|count| (DeckZone::Atlas, count)),
            start_turn_draw_spells.map(|count| (DeckZone::Spellbook, count)),
            start_turn_mill_sites.map(|count| (DeckZone::Atlas, count)),
            start_turn_mill_spells.map(|count| (DeckZone::Spellbook, count)),
        ];
        let mut resolved_library_stack = false;
        for (index, effect) in library_stack.into_iter().enumerate() {
            let Some((zone, count)) = effect else {
                continue;
            };
            resolved_library_stack = true;
            if index < 2 {
                self.apply_genesis_draws(action.seat, source_instance_id, zone, count, outcomes);
                if self.position.terminal.is_some() {
                    self.finish_start_turn_trigger(source_instance_id, outcomes)?;
                    self.position.state_version += 1;
                    return Ok(());
                }
            } else {
                self.apply_mill_library(action.seat, zone, count, source_instance_id, outcomes);
            }
        }
        if self.position.terminal.is_some() {
            self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let mut resolved_exclusive = false;
        if let Some(amount) = start_turn_gains_life {
            self.heal_avatar(action.seat, u64::from(amount), source_instance_id, outcomes)?;
            resolved_exclusive = true;
        }
        if let Some(amount) = start_turn_loses_life {
            self.apply_avatar_life_loss(
                action.seat,
                u16::from(amount),
                source_instance_id,
                outcomes,
            );
            resolved_exclusive = true;
        }
        if let Some(amount) = start_turn_gains_mana {
            let player = &mut self.position.players[seat_index(action.seat)];
            player.gain_mana(u16::from(amount))?;
            outcomes.push("mana-gained", || {
                json!({
                    "amount": amount,
                    "seat": action.seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
            resolved_exclusive = true;
        }
        if let Some(amount) = start_turn_here_damage {
            // The last trigger leaves its deaths to return straight to the draw. Otherwise they
            // resolve first, because one of them may be a source that is still waiting.
            let last = self
                .position
                .pending_start_turn
                .as_ref()
                .is_some_and(|pending| {
                    pending.remaining_trigger_instance_ids == [source_instance_id.clone()]
                });
            if last {
                self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            }
            self.apply_here_area_damage(
                source_instance_id,
                u16::from(amount),
                "start-turn-damage-allocated",
                None,
                outcomes,
                false,
                None,
            )?;
            if !last {
                self.complete_start_turn_trigger(source_instance_id, outcomes)?;
            }
            self.position.state_version += 1;
            return Ok(());
        }
        if lure_destination.is_some() || lure_target_instance_id.is_some() {
            self.apply_start_turn_lure(
                action.seat,
                source_instance_id,
                lure_target_instance_id.as_ref(),
                *lure_destination,
                outcomes,
            )?;
            return Ok(());
        }
        if start_turn_lure {
            resolved_exclusive = true;
        }
        if !start_turn_teleport && (resolved_library_stack || resolved_exclusive) {
            self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let unit_snapshot = self
            .position
            .units
            .iter()
            .find(|candidate| candidate.card.instance_id == *source_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let unit_location = unit_snapshot.location;
        let unit_region = unit_snapshot.region;
        let unit_card_id = unit_snapshot.card.card_id;
        let unit_planar_gate_voidwalk = unit_snapshot.planar_gate_voidwalk;
        let unit_occupied_cells = unit_snapshot.occupied_cells;
        let unit_controller = unit_snapshot.controller;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit_card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        if !facts.at_start_of_controller_turn_teleport_to_random_site_or_void {
            return Err(GameError::IllegalAction);
        }
        let candidates = self.random_site_or_void_locations_for_unit(unit_snapshot, facts);
        if candidates.is_empty() {
            self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let candidate_ids: Vec<_> = candidates.iter().map(|(id, _)| id.clone()).collect();
        let index = if let Some(forced) = forced_random_outcome {
            candidate_ids
                .iter()
                .position(|candidate| candidate == forced)
                .ok_or(GameError::IllegalAction)?
        } else {
            draw_index(
                &mut self.position.prng,
                candidate_ids.len(),
                "start_turn_random_teleport",
                "realm_site_or_void_location",
                random_draws,
            )?
        };
        let (selected_outcome_id, selected) = candidates[index].clone();
        let destination_cells = selected.cells;
        let destination = destination_cells.map_or(selected.location, |cells| Location {
            cell: cells[0],
            region: selected.location.region,
        });
        let unit = self
            .position
            .units
            .iter()
            .find(|candidate| candidate.card.instance_id == *source_instance_id)
            .ok_or(GameError::IllegalAction)?;
        let from = Location {
            cell: unit_location,
            region: unit_region,
        };
        let occupied = Self::unit_occupied_cells(unit_snapshot).to_vec();
        let arrival =
            destination_cells.map_or_else(|| vec![destination.cell], |cells| cells.to_vec());
        let stays = unit_region == destination.region
            && occupied.len() == arrival.len()
            && occupied
                .iter()
                .zip(arrival.iter())
                .all(|(left, right)| left == right);
        let profile = MovementProfile {
            airborne: self.minion_has_airborne(unit, facts),
            cause: MovementCause::CardEffect,
            joined_edges: self.edges_joined_by(facts),
            maximum_cost: None,
            moving_minion: true,
            occupied_cells: unit_occupied_cells,
            power: self.minion_entry_power(unit)?,
            regions: {
                let mut regions = RegionAbilities::of_unit(facts, unit_planar_gate_voidwalk);
                regions.voidwalk |= self
                    .static_grants_keyword(unit, crate::ability::StaticKeyword::Voidwalk)
                    .unwrap_or(false);
                regions
            },
            restriction: None,
            seat: unit_controller,
        };
        let destination_cell_slice = destination_cells.as_ref().map_or(
            std::slice::from_ref(&destination.cell),
            SquareArea::as_slice,
        );
        let legal = stays
            || ((destination_cells
                .is_some_and(|cells| self.footprint_exists(cells, destination.region))
                || destination_cells.is_none()
                    && self.location_exists_in_region(destination.cell, destination.region))
                && (destination.region != Region::Void || profile.regions.voidwalk)
                && self.teleport_cells_allowed(
                    &occupied,
                    destination_cell_slice,
                    destination.region,
                    profile.power,
                )
                && destination_cells
                    .is_none_or(|cells| self.square_allows_power_entry(cells, profile.power)));
        if legal && !stays {
            self.move_minion_to(source_instance_id, destination, destination_cells, outcomes)?;
            outcomes.push("unit-teleported", || {
                let mut payload = json!({
                    "from": from,
                    "outcomeInstanceId": selected_outcome_id,
                    "seat": action.seat,
                    "sourceInstanceId": source_instance_id,
                    "targetInstanceId": source_instance_id,
                    "to": destination,
                });
                if let Some(cells) = destination_cells {
                    payload["cells"] = json!(cells);
                }
                payload
            });
        } else {
            outcomes.push(
                if legal {
                    "unit-teleport-resolved"
                } else {
                    "unit-teleport-failed"
                },
                || {
                    let mut payload = json!({
                        "from": from,
                        "outcomeInstanceId": selected_outcome_id,
                        "reason": if legal { "already-there" } else { "illegal-entry" },
                        "seat": action.seat,
                        "sourceInstanceId": source_instance_id,
                        "to": destination,
                    });
                    if let Some(cells) = destination_cells {
                        payload["cells"] = json!(cells);
                    }
                    payload
                },
            );
        }
        self.complete_start_turn_trigger(source_instance_id, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn start_turn_destroy_aura(
        &self,
        seat: Seat,
        source_instance_id: &IdentityHash,
    ) -> Option<&AuraPosition> {
        let aura = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == *source_instance_id)?;
        if aura.controller != seat {
            return None;
        }
        let CardFacts::Aura(facts) = &self.rules.cards[usize::from(aura.card.card_id.0)].facts
        else {
            return None;
        };
        matches!(
            facts.effect,
            AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf
        )
        .then_some(aura)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "keeps the non-suspending Site/Aura custody transaction explicit"
    )]
    pub(super) fn apply_start_turn_destroy_occupied_site(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let aura_index = self
            .position
            .auras
            .iter()
            .position(|aura| {
                aura.card.instance_id == *source_instance_id && aura.controller == seat
            })
            .ok_or(GameError::IllegalAction)?;
        let cell = *self.position.auras[aura_index]
            .cells
            .first()
            .ok_or(GameError::IllegalAction)?;
        let victims = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == Region::Surface
                    && Self::unit_occupied_cells(unit).contains(&cell)
                    && !self.shielded_from_all_but_units(Self::minion_standing(unit))
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect::<Vec<_>>();
        let mut direct_deaths = Vec::new();
        for instance_id in &victims {
            let Some(unit) = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == *instance_id)
            else {
                continue;
            };
            if !unit.death_marked && unit.warded {
                unit.warded = false;
                let controller = unit.controller;
                let instance_id = unit.card.instance_id.clone();
                outcomes.push(
                    "ward-broken",
                    || json!({ "instanceId": instance_id, "seat": controller }),
                );
            } else if !unit.death_marked {
                direct_deaths.push(instance_id.clone());
            }
        }
        self.keep_aura_disables(aura_index);
        let aura = self.position.auras.remove(aura_index);
        let owner = aura.card.owner;
        let controller = aura.controller;
        let instance_id = aura.card.instance_id.clone();
        self.position.players[seat_index(owner)]
            .cemetery
            .push(aura.card);
        outcomes.push("aura-dispelled", || {
            json!({
                "instanceId": instance_id,
                "owner": owner,
                "seat": controller,
                "sourceInstanceId": instance_id,
            })
        });
        if let Some(site) = self.position.sites[cell.index()].clone() {
            let warded = self.consume_site_ward(cell, &site.card.instance_id, outcomes)?;
            if !warded {
                let protected = matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
                ) && !self.site_abilities_lost(cell);
                outcomes.push(
                    if protected {
                        "site-destruction-prevented"
                    } else {
                        "site-destroyed"
                    },
                    || {
                        json!({
                            "cell": cell,
                            "instanceId": site.card.instance_id,
                            "owner": site.card.owner,
                            "sourceInstanceId": source_instance_id,
                        })
                    },
                );
                if !protected {
                    let (cards, rubble) =
                        self.destroy_sites_into_rubble(vec![(cell, site)], source_instance_id)?;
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
                                "sourceInstanceId": source_instance_id,
                            })
                        });
                    }
                }
            }
        } else {
            self.end_floods_on_destroyed_rubble(cell);
        }
        self.settle_lost_ability_marks_without_settlement(outcomes)?;
        self.settle_nearby_enemy_stealth_without_settlement(outcomes)?;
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
        if !direct_deaths.is_empty() && !raw_banishments.is_empty() {
            return Err(GameError::UnsupportedMechanic(
                "start-turn site destruction overlaps minion death and banishment".to_owned(),
            ));
        }
        let (regional_deaths, banishments) = self.collect_region_settlement_removals(outcomes, raw);
        if (!direct_deaths.is_empty() || !regional_deaths.is_empty()) && !banishments.is_empty() {
            return Err(GameError::UnsupportedMechanic(
                "start-turn site destruction overlaps minion death and banishment".to_owned(),
            ));
        }
        let mut deaths = direct_deaths;
        for instance_id in regional_deaths {
            if !deaths.contains(&instance_id) {
                deaths.push(instance_id);
            }
        }
        self.settle_continuous_control(outcomes)?;
        for instance_id in self.static_power_death_ids()? {
            if !deaths.contains(&instance_id) {
                deaths.push(instance_id);
            }
        }
        if !deaths.is_empty() && !banishments.is_empty() {
            return Err(GameError::UnsupportedMechanic(
                "start-turn site destruction overlaps minion death and banishment".to_owned(),
            ));
        }
        self.banish_units(&banishments, outcomes)?;
        if deaths.is_empty() {
            let continuation = ResolutionContinuation::StartTurnTriggerComplete {
                source_instance_id: source_instance_id.clone(),
            };
            if self.position.pending_deathrites.is_some() {
                self.continue_resolution(continuation, outcomes)?;
            } else {
                self.finish_start_turn_trigger(source_instance_id, outcomes)?;
            }
        } else {
            self.begin_minion_deaths_with_continuation(
                &deaths,
                &[],
                Phase::StartTurn,
                seat,
                Some(ResolutionContinuation::StartTurnTriggerComplete {
                    source_instance_id: source_instance_id.clone(),
                }),
                outcomes,
                None,
            )?;
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn start_turn_trigger_unit(
        &self,
        seat: Seat,
        source_instance_id: &IdentityHash,
    ) -> Option<&UnitPosition> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *source_instance_id)?;
        if unit.controller != seat || self.minion_abilities_lost(unit) {
            return None;
        }
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return None;
        };
        (facts
            .at_start_of_controller_turn_controller_gains_life
            .is_some()
            || facts
                .at_start_of_controller_turn_controller_gains_mana
                .is_some()
            || facts
                .at_start_of_controller_turn_controller_loses_life
                .is_some()
            || facts
                .at_start_of_controller_turn_damage_each_other_unit_here
                .is_some()
            || facts.at_start_of_controller_turn_teleport_to_random_site_or_void
            || facts.at_start_of_controller_turn_lure_nearby_enemy_minion
            || facts.at_start_of_controller_turn_draw_sites.is_some()
            || facts.at_start_of_controller_turn_draw_spells.is_some()
            || facts.at_start_of_controller_turn_mill_sites.is_some()
            || facts.at_start_of_controller_turn_mill_spells.is_some())
        .then_some(unit)
    }

    pub(super) fn start_turn_lure_choices(
        &self,
        source: &UnitPosition,
    ) -> Result<Vec<(IdentityHash, Location)>, GameError> {
        let source_cells = Self::unit_occupied_cells(source);
        let enemy_seat = other_seat(source.controller);
        let mut choices = Vec::new();
        for enemy in &self.position.units {
            if enemy.controller != enemy_seat
                || enemy.region != source.region
                || self.minion_has_active_stealth(enemy)
            {
                continue;
            }
            let enemy_cells = Self::unit_occupied_cells(enemy);
            if !Self::footprints_nearby(source_cells, enemy_cells) {
                continue;
            }
            let from = Location {
                cell: enemy.location,
                region: enemy.region,
            };
            let target = UnitTarget::Minion {
                instance_id: enemy.card.instance_id.clone(),
                seat: enemy_seat,
            };
            // The chooser picks one square the minion covers, and the whole minion takes a step
            // that brings that square closer. A square with no such step leaves it in place, as
            // does a minion that can take no step of its own.
            let steps = self.card_effect_step_destinations(&target, from)?;
            let brings_closer = |cell: Cell, destination: &Location| {
                cell.translated(from.cell, destination.cell)
                    .is_some_and(|moved| {
                        minimum_cardinal_distance(&[moved], source_cells)
                            < minimum_cardinal_distance(&[cell], source_cells)
                    })
            };
            choices.extend(
                steps
                    .iter()
                    .filter(|step| enemy_cells.iter().any(|cell| brings_closer(*cell, step)))
                    .map(|step| (enemy.card.instance_id.clone(), *step)),
            );
            if enemy_cells
                .iter()
                .any(|cell| !steps.iter().any(|step| brings_closer(*cell, step)))
            {
                choices.push((enemy.card.instance_id.clone(), from));
            }
        }
        Ok(choices)
    }

    pub(super) fn apply_start_turn_lure(
        &mut self,
        seat: Seat,
        source_instance_id: &IdentityHash,
        target_instance_id: Option<&IdentityHash>,
        destination: Option<Location>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = self
            .start_turn_trigger_unit(seat, source_instance_id)
            .ok_or(GameError::IllegalAction)?
            .clone();
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(source.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        if !facts.at_start_of_controller_turn_lure_nearby_enemy_minion {
            return Err(GameError::IllegalAction);
        }
        let (Some(target_instance_id), Some(destination)) = (target_instance_id, destination)
        else {
            return Err(GameError::IllegalAction);
        };
        if !self
            .start_turn_lure_choices(&source)?
            .iter()
            .any(|(candidate, to)| candidate == target_instance_id && *to == destination)
        {
            return Err(GameError::IllegalAction);
        }
        // The lure targets, so an enemy minion's Ward breaks and that minion stays put.
        let target = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *target_instance_id)
            .ok_or(GameError::IllegalAction)?;
        if std::mem::take(&mut target.warded) {
            outcomes.push(
                "ward-broken",
                || json!({ "instanceId": target_instance_id, "seat": other_seat(seat) }),
            );
            self.complete_start_turn_trigger(source_instance_id, outcomes)?;
            self.position.state_version += 1;
            return Ok(());
        }
        let enemy = UnitTarget::Minion {
            instance_id: target_instance_id.clone(),
            seat: other_seat(seat),
        };
        let from = self.unit_target_location(&enemy)?;
        let to = self.move_unit_target_to(&enemy, destination, outcomes)?;
        let path = if to == from {
            vec![from]
        } else {
            vec![from, to]
        };
        outcomes.push("unit-lured", || {
            json!({
                "allyInstanceId": source_instance_id,
                "from": from,
                "path": path,
                "seat": other_seat(seat),
                "sourceInstanceId": source_instance_id,
                "steps": path.len() - 1,
                "targetInstanceId": target_instance_id,
                "to": to,
            })
        });
        self.complete_start_turn_trigger(source_instance_id, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn start_turn_trigger_instance_ids(&self, seat: Seat) -> Vec<IdentityHash> {
        let mut ids = self
            .position
            .units
            .iter()
            .filter_map(|unit| {
                self.start_turn_trigger_unit(seat, &unit.card.instance_id)
                    .map(|unit| unit.card.instance_id.clone())
            })
            .collect::<Vec<_>>();
        ids.extend(self.position.auras.iter().filter_map(|aura| {
            self.start_turn_destroy_aura(seat, &aura.card.instance_id)
                .map(|aura| aura.card.instance_id.clone())
        }));
        ids.extend(self.position.artifacts.iter().filter_map(|artifact| {
            self.start_turn_site_artifact_life_loss_and_mana(seat, &artifact.card.instance_id)
                .map(|_| artifact.card.instance_id.clone())
        }));
        ids
    }

    /// An Artifact whose current Surface site is controlled by the starting seat grants that site
    /// "at the start of your turn, lose N life and gain (N) this turn."
    pub(super) fn start_turn_site_artifact_life_loss_and_mana(
        &self,
        seat: Seat,
        source_instance_id: &IdentityHash,
    ) -> Option<(u8, IdentityHash)> {
        let artifact = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *source_instance_id)?;
        let ArtifactEffect::AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(amount) =
            self.artifact_facts(artifact).ok()?.effect
        else {
            return None;
        };
        let location = self.artifact_location(artifact).ok()?;
        if location.region != Region::Surface {
            return None;
        }
        let site = self.position.sites[location.cell.index()].as_ref()?;
        (site.controller == seat).then(|| (amount, site.card.instance_id.clone()))
    }

    /// Finishes a trigger once everything it caused has fully resolved, so that the remaining
    /// queue only keeps sources that are still there.
    pub(super) fn complete_start_turn_trigger(
        &mut self,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.settle_consequences(outcomes)?;
        if self.position.pending_deathrites.is_some() {
            return self.continue_resolution(
                ResolutionContinuation::StartTurnTriggerComplete {
                    source_instance_id: source_instance_id.clone(),
                },
                outcomes,
            );
        }
        self.finish_start_turn_trigger(source_instance_id, outcomes)
    }

    pub(super) fn finish_start_turn_trigger(
        &mut self,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(pending) = self.position.pending_start_turn.clone() else {
            return Err(GameError::IllegalAction);
        };
        let remaining_trigger_instance_ids = pending
            .remaining_trigger_instance_ids
            .iter()
            .filter(|instance_id| **instance_id != *source_instance_id)
            .filter(|instance_id| {
                self.start_turn_trigger_unit(pending.seat, instance_id)
                    .is_some()
                    || self
                        .start_turn_destroy_aura(pending.seat, instance_id)
                        .is_some()
                    || self
                        .start_turn_site_artifact_life_loss_and_mana(pending.seat, instance_id)
                        .is_some()
            })
            .cloned()
            .collect::<Vec<_>>();
        if !remaining_trigger_instance_ids.is_empty() && self.position.terminal.is_none() {
            self.position.pending_start_turn = Some(PendingStartTurn {
                remaining_trigger_instance_ids,
                seat: pending.seat,
            });
            self.position.phase = Phase::StartTurn;
        } else {
            self.position.pending_start_turn = None;
            self.position.phase = if self.position.terminal.is_some() {
                Phase::Terminal
            } else {
                Phase::Draw
            };
        }
        let _ = outcomes;
        Ok(())
    }

    pub(super) fn end_turn_aura_triggers(&self, aura: &AuraPosition, ending_seat: Seat) -> bool {
        let CardFacts::Aura(facts) = &self.rules.cards[usize::from(aura.card.card_id.0)].facts
        else {
            return false;
        };
        match facts.effect {
            AuraEffect::AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree => {
                aura.controller == ending_seat
            }
            // The wandering Aura is on the ordered end-of-turn batch instead.
            AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
            | AuraEffect::SilenceMinionsAtAffectedSites
            | AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites
        | AuraEffect::SilenceAffectedSitesAndArtifactsThere
        | AuraEffect::AffectedSitesAreFlooded
        | AuraEffect::Continuous
            | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
            | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
            | AuraEffect::ShelterAffectedSitesUntilControllerTurn
 | AuraEffect::AtStartOfControllerTurnErupt(_)
| AuraEffect::AtEndOfEachTurnScorchThenMoveWest(_)
 | AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf
            | AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf
            | AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns => {
                false
            }
        }
    }

    pub(super) fn end_turn_damage_aura_ids(&self, ending_seat: Seat) -> Vec<IdentityHash> {
        self.position
            .auras
            .iter()
            .filter(|aura| self.end_turn_aura_triggers(aura, ending_seat))
            .map(|aura| aura.card.instance_id.clone())
            .collect()
    }

    pub(super) fn end_turn_aura_candidates(
        &self,
        aura: &AuraPosition,
    ) -> Vec<(IdentityHash, UnitKind, Seat)> {
        let affected_sites: BTreeSet<_> = aura
            .cells
            .iter()
            .copied()
            .filter(|cell| self.surface_location_exists(*cell))
            .collect();
        let mut candidates = Vec::new();
        for target_seat in [Seat::North, Seat::South] {
            let avatar = &self.position.players[seat_index(target_seat)].avatar;
            if affected_sites.contains(&avatar.location) {
                candidates.push((
                    avatar.card.instance_id.clone(),
                    UnitKind::Avatar,
                    target_seat,
                ));
            }
            for unit in &self.position.units {
                if unit.region != Region::Surface {
                    continue;
                }
                if Self::unit_occupied_cells(unit)
                    .iter()
                    .any(|cell| affected_sites.contains(cell))
                {
                    candidates.push((
                        unit.card.instance_id.clone(),
                        UnitKind::Minion,
                        unit.controller,
                    ));
                }
            }
        }
        candidates.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        candidates
    }

    pub(super) fn begin_end_turn_aura_sequence(
        &mut self,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let aura_ids = self.end_turn_damage_aura_ids(seat);
        self.begin_end_turn_aura(seat, &aura_ids, outcomes, random_draws)
    }

    #[expect(clippy::too_many_lines)]
    pub(super) fn begin_end_turn_aura(
        &mut self,
        seat: Seat,
        aura_instance_ids: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let Some(index) = aura_instance_ids.iter().position(|instance_id| {
            self.position.auras.iter().any(|aura| {
                aura.card.instance_id == *instance_id && self.end_turn_aura_triggers(aura, seat)
            })
        }) else {
            return self.finish_end_turn_programs(seat, outcomes);
        };
        let aura_instance_id = aura_instance_ids[index].clone();
        let remaining_aura_instance_ids = aura_instance_ids[index + 1..].to_vec();
        let aura = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == aura_instance_id)
            .ok_or(GameError::IllegalAction)?
            .clone();
        outcomes.push("aura-end-turn-triggered", || {
            json!({
                "cells": aura.cells,
                "instanceId": aura_instance_id,
                "seat": seat,
                "sourceInstanceId": aura_instance_id,
            })
        });
        let candidates = self.end_turn_aura_candidates(&aura);
        if candidates.is_empty() {
            outcomes.push("aura-random-damage-skipped", || {
                json!({
                    "instanceId": aura_instance_id,
                    "seat": seat,
                    "sourceInstanceId": aura_instance_id,
                })
            });
            self.position.pending_end_turn_aura = Some(PendingEndTurnAura {
                aura_instance_id,
                ending_seat: seat,
                outcome_instance_ids: None,
                remaining_aura_instance_ids,
                seat,
                stage: EndTurnAuraStage::Move,
                batched: false,
                after: None,
            });
            self.position.decision_seat = seat;
            self.position.phase = Phase::EndTurnAura;
            self.position.state_version += 1;
            return Ok(());
        }
        if self.lucky_charm_count(seat) > 0 {
            let candidate_ids: Vec<_> = candidates.iter().map(|(id, ..)| id.clone()).collect();
            let Some(random_draws) = random_draws else {
                return Err(GameError::IllegalAction);
            };
            let outcome_instance_ids = self.draw_random_outcomes(
                seat,
                &candidate_ids,
                "aura_end_turn_random_unit_at_affected_sites",
                "unit_index_candidate",
                random_draws,
            )?;
            self.position.pending_end_turn_aura = Some(PendingEndTurnAura {
                aura_instance_id,
                ending_seat: seat,
                outcome_instance_ids: Some(outcome_instance_ids),
                remaining_aura_instance_ids,
                seat,
                stage: EndTurnAuraStage::Random,
                batched: false,
                after: None,
            });
            self.position.decision_seat = seat;
            self.position.phase = Phase::EndTurnAura;
            self.position.state_version += 1;
            return Ok(());
        }
        let candidate_ids: Vec<_> = candidates.iter().map(|(id, ..)| id.clone()).collect();
        let index = draw_index(
            &mut self.position.prng,
            candidate_ids.len(),
            "aura_end_turn_random_unit_at_affected_sites",
            "unit_index_candidate",
            random_draws,
        )?;
        let target = candidates[index].clone();
        self.resolve_end_turn_aura_damage(&aura, target, outcomes)?;
        if self.position.terminal.is_some() {
            self.position.pending_end_turn_aura = None;
            self.position.phase = Phase::Terminal;
            self.position.state_version += 1;
            return Ok(());
        }
        self.position.pending_end_turn_aura = Some(PendingEndTurnAura {
            aura_instance_id,
            ending_seat: seat,
            outcome_instance_ids: None,
            remaining_aura_instance_ids,
            seat,
            stage: EndTurnAuraStage::Move,
            batched: false,
            after: None,
        });
        self.await_end_turn_aura(seat);
        self.position.state_version += 1;
        Ok(())
    }

    /// Opens the Aura's decision now, or once the deaths it caused have finished.
    fn await_end_turn_aura(&mut self, seat: Seat) {
        if let Some(pending) = &mut self.position.pending_deathrites {
            pending.return_phase = Phase::EndTurnAura;
            pending.return_decision_seat = seat;
        } else {
            self.position.phase = Phase::EndTurnAura;
            self.position.decision_seat = seat;
        }
    }

    pub(super) fn resolve_end_turn_aura_damage(
        &mut self,
        aura: &AuraPosition,
        target: (IdentityHash, UnitKind, Seat),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let (target_instance_id, target_kind, target_seat) = target;
        outcomes.push("aura-end-turn-damage-allocated", || {
            json!({
                "amount": 3,
                "sourceInstanceId": aura.card.instance_id,
                "targetInstanceId": target_instance_id,
            })
        });
        self.damage_unit_and_settle_deaths(
            &(target_instance_id, target_kind, target_seat),
            3,
            UnitDamageSource {
                card: aura.card.card_id,
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
            outcomes,
        )
    }

    pub(super) fn apply_resolve_end_turn_aura_random_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        _random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ResolveEndTurnAuraRandom {
            aura_instance_id,
            outcome_instance_id,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let pending = self
            .position
            .pending_end_turn_aura
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::EndTurnAura
            || pending.stage != EndTurnAuraStage::Random
            || pending.seat != action.seat
            || pending.aura_instance_id != *aura_instance_id
            || !pending
                .outcome_instance_ids
                .as_ref()
                .is_some_and(|ids| ids.contains(outcome_instance_id))
        {
            return Err(GameError::IllegalAction);
        }
        let aura = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == *aura_instance_id)
            .ok_or(GameError::IllegalAction)?
            .clone();
        let candidates = self.end_turn_aura_candidates(&aura);
        let Some(target) = candidates
            .into_iter()
            .find(|(instance_id, ..)| instance_id == outcome_instance_id)
        else {
            return Err(GameError::IllegalAction);
        };
        let remaining = pending.remaining_aura_instance_ids.clone();
        let ending_seat = pending.ending_seat;
        self.resolve_end_turn_aura_damage(&aura, target, outcomes)?;
        if self.position.terminal.is_some() {
            self.position.pending_end_turn_aura = None;
            self.position.phase = Phase::Terminal;
            self.position.state_version += 1;
            return Ok(());
        }
        self.position.pending_end_turn_aura = Some(PendingEndTurnAura {
            aura_instance_id: aura_instance_id.clone(),
            ending_seat,
            outcome_instance_ids: None,
            remaining_aura_instance_ids: remaining,
            seat: action.seat,
            stage: EndTurnAuraStage::Move,
            batched: false,
            after: None,
        });
        self.await_end_turn_aura(action.seat);
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn apply_resolve_end_turn_aura_move_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ResolveEndTurnAuraMove {
            aura_instance_id,
            cells,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let pending = self
            .position
            .pending_end_turn_aura
            .take()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::EndTurnAura
            || pending.stage != EndTurnAuraStage::Move
            || pending.seat != action.seat
            || pending.aura_instance_id != *aura_instance_id
        {
            return Err(GameError::IllegalAction);
        }
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == *aura_instance_id)
            .cloned()
        else {
            return Err(GameError::IllegalAction);
        };
        let CardFacts::Aura(facts) = &self.rules.cards[usize::from(aura.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let is_wildfire = matches!(
            facts.effect,
            AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
        );
        let legal_move = if is_wildfire {
            cells.as_ref().is_some_and(|destination| {
                matches!(destination.as_slice(), [cell] if self.wildfire_unvisited_adjacent(&aura)
                    .contains(cell))
            })
        } else {
            cells.is_none()
                || cells.as_ref().is_some_and(|destination| {
                    Self::vec_as_square(destination).is_some_and(|square| {
                        Self::aura_covered_square(&aura)
                            .is_some_and(|area| Self::aura_one_step_areas(area).contains(&square))
                    })
                })
        };
        if !legal_move {
            return Err(GameError::IllegalAction);
        }
        if let Some(destination) = cells {
            if let Some(aura) = self
                .position
                .auras
                .iter_mut()
                .find(|aura| aura.card.instance_id == *aura_instance_id)
            {
                if is_wildfire && let Some(cell) = destination.first() {
                    aura.visited_cells.insert(*cell);
                }
                aura.cells.clone_from(destination);
            }
            if let Some(area) = self
                .position
                .immobile_areas
                .iter_mut()
                .find(|area| area.source_instance_id == *aura_instance_id)
            {
                area.cells = destination.iter().copied().collect();
            }
            outcomes.push("aura-moved", || {
                json!({
                    "cells": destination,
                    "instanceId": aura_instance_id,
                    "seat": action.seat,
                    "sourceInstanceId": aura_instance_id,
                })
            });
        } else {
            outcomes.push("aura-move-declined", || {
                json!({
                    "instanceId": aura_instance_id,
                    "seat": action.seat,
                    "sourceInstanceId": aura_instance_id,
                })
            });
        }
        self.position.state_version += 1;
        if pending.batched {
            self.position.phase = Phase::Main;
            self.position.decision_seat = pending.ending_seat;
            let after = pending.after.ok_or(GameError::IllegalAction)?;
            return self.continue_resolution_with_draws(after, outcomes, random_draws);
        }
        self.begin_end_turn_aura(
            pending.ending_seat,
            &pending.remaining_aura_instance_ids,
            outcomes,
            random_draws,
        )
    }

    pub(super) fn aura_covered_square(aura: &AuraPosition) -> Option<SquareArea> {
        Self::vec_as_square(&aura.cells)
    }

    pub(super) fn vec_as_square(cells: &[Cell]) -> Option<SquareArea> {
        match cells {
            [a, b, c, d] => Some([*a, *b, *c, *d]),
            _ => None,
        }
    }

    pub(super) fn aura_one_step_areas(cells: SquareArea) -> Vec<SquareArea> {
        Cell::SQUARE_AREAS
            .into_iter()
            .filter(|candidate| {
                candidate[0] != cells[0] && candidate[0].manhattan_distance(cells[0]) == 1
            })
            .collect()
    }

    /// Where a wandering Aura at `cell` is: the surface of a site or Rubble, or the void once
    /// that has left.
    pub(super) fn wandering_region(&self, cell: Cell) -> Region {
        if self.surface_location_exists(cell) {
            Region::Surface
        } else {
            Region::Void
        }
    }

    /// Squares of the Aura's own region beside it that it has not been to. On the surface it
    /// never enters the void, and from the void it never enters a site.
    pub(super) fn wildfire_unvisited_adjacent(&self, aura: &AuraPosition) -> Vec<Cell> {
        let Some(current) = aura.cells.first().copied() else {
            return Vec::new();
        };
        current
            .bordering(crate::board::JoinedEdges::default())
            .filter(|cell| {
                !aura.visited_cells.contains(cell)
                    && self.wandering_region(*cell) == self.wandering_region(current)
            })
            .collect()
    }

    /// Burns the Aura's square, then moves it on, as one trigger of the ordered batch.
    pub(super) fn resolve_wandering_aura(
        &mut self,
        source: &effect::EffectSource,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let reference = source.realm.as_ref().ok_or(GameError::IllegalAction)?;
        // An Aura that left before its trigger resolves is ignored.
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| reference.matches(&aura.card))
        else {
            return Ok(());
        };
        if aura.controller != source.controller {
            return Err(GameError::UnsupportedMechanic(
                "end-of-turn Aura that changed controller while waiting is unresolved".to_owned(),
            ));
        }
        let aura_instance_id = aura.card.instance_id.clone();
        let cell = *aura.cells.first().ok_or(GameError::IllegalAction)?;
        outcomes.push("aura-end-turn-triggered", || {
            json!({
                "cells": [cell],
                "instanceId": aura_instance_id,
                "seat": source.controller,
                "sourceInstanceId": aura_instance_id,
            })
        });
        self.damage_each_unit_here_for_wildfire(
            (&aura_instance_id, aura.card.card_id),
            cell,
            outcomes,
        )?;
        if self.position.terminal.is_some() {
            self.position.phase = Phase::Terminal;
            return Ok(());
        }
        self.continue_resolution(
            ResolutionContinuation::EndTurnAuraDispel(EndTurnAuraDispel {
                aura_instance_id,
                ending_seat: self.position.active_seat,
                remaining_aura_instance_ids: Vec::new(),
            }),
            outcomes,
        )
    }

    /// Asks for the move once the deaths have settled, because they can make or unmake sites.
    /// With nowhere to go the Aura leaves play.
    pub(super) fn finish_wildfire_damage(
        &mut self,
        continuation: EndTurnAuraDispel,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.settle_within_turn_programs(outcomes)? {
            return self.continue_resolution(
                ResolutionContinuation::EndTurnAuraDispel(continuation),
                outcomes,
            );
        }
        let Some(aura) = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == continuation.aura_instance_id)
        else {
            return Ok(());
        };
        let controller = aura.controller;
        if self.wildfire_unvisited_adjacent(aura).is_empty() {
            return self.dispel_aura(&continuation.aura_instance_id, outcomes);
        }
        self.position.pending_end_turn_aura = Some(PendingEndTurnAura {
            aura_instance_id: continuation.aura_instance_id,
            ending_seat: continuation.ending_seat,
            outcome_instance_ids: None,
            remaining_aura_instance_ids: continuation.remaining_aura_instance_ids,
            seat: controller,
            stage: EndTurnAuraStage::Move,
            batched: true,
            after: None,
        });
        self.position.phase = Phase::EndTurnAura;
        self.position.decision_seat = controller;
        Ok(())
    }

    pub(super) fn damage_each_unit_here_for_wildfire(
        &mut self,
        (source_instance_id, card): (&IdentityHash, CardId),
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let targets = self.units_at_location(Location {
            cell,
            region: self.wandering_region(cell),
        });
        let casualties = self.apply_area_damage(
            targets,
            3,
            UnitDamageSource {
                card,
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
            ("aura-end-turn-damage-allocated", source_instance_id),
            outcomes,
        )?;
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                self.position.phase,
                self.position.decision_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    pub(super) fn dispel_aura(
        &mut self,
        aura_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let index = self
            .position
            .auras
            .iter()
            .position(|aura| aura.card.instance_id == *aura_instance_id)
            .ok_or(GameError::IllegalAction)?;
        self.keep_aura_disables(index);
        let aura = self.position.auras.remove(index);
        let overlay_cells = self
            .aura_changes_site_water(&aura)
            .then(|| aura.cells.clone());
        let owner = aura.card.owner;
        let controller = aura.controller;
        let instance_id = aura.card.instance_id.clone();
        self.position.players[seat_index(owner)]
            .cemetery
            .push(aura.card);
        self.position
            .immobile_areas
            .retain(|area| area.source_instance_id != instance_id);
        outcomes.push("aura-dispelled", || {
            json!({
                "instanceId": instance_id,
                "owner": owner,
                "seat": controller,
                "sourceInstanceId": instance_id,
            })
        });
        if let Some(cells) = overlay_cells {
            self.settle_after_removed_terrain_aura(&cells, outcomes)?;
        }
        Ok(())
    }
}
