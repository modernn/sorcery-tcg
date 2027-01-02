//! Serialises authoritative state for hashing and checkpoints.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Materializes the authoritative JSON state used for receipts and replay.
    #[must_use]
    pub fn authoritative_state(&self) -> Value {
        self.authoritative_state_with_cards(true)
    }

    pub(super) fn authoritative_state_without_cards(&self) -> Value {
        self.authoritative_state_with_cards(false)
    }

    #[must_use]
    #[expect(clippy::too_many_lines)]
    pub(super) fn authoritative_state_with_cards(&self, include_cards: bool) -> Value {
        let sites: Map<_, _> = Cell::ALL
            .into_iter()
            .filter_map(|cell| {
                self.position.sites[cell.index()].as_ref().map_or_else(
                    || {
                        self.position.rubble[cell.index()]
                            .as_ref()
                            .map(|instance_id| {
                                (
                                    cell.to_string(),
                                    json!({
                                        "controller": Value::Null,
                                        "instanceId": instance_id,
                                        "rubble": true,
                                    }),
                                )
                            })
                    },
                    |site| Some((cell.to_string(), self.site_value(site))),
                )
            })
            .collect();
        let units: Vec<_> = self
            .position
            .units
            .iter()
            .map(|unit| self.unit_value(unit))
            .collect();
        let pending_combat = self
            .position
            .pending_combat
            .as_ref()
            .map_or(Value::Null, Self::pending_combat_value);
        let mut value = json!({
            "activeSeat": self.position.active_seat,
            "decisionSeat": self.position.decision_seat,
            "engine": {
                "prng": self.position.prng,
                "schemaVersion": 1,
                "stateVersion": self.position.state_version,
            },
            "pendingCombat": pending_combat,
            "phase": self.position.phase.as_str(),
            "players": {
                "north": self.player_value(&self.position.players[0]),
                "south": self.player_value(&self.position.players[1]),
            },
            "realm": { "sites": sites, "units": units },
            "schemaVersion": 1,
            "stateVersion": self.position.state_version,
            "terminal": self.terminal_value(),
            "turnNumber": self.position.turn_number,
        });
        if let Value::Object(object) = &mut value {
            if !self.position.sprung_traps.is_empty() {
                let sprung = self.position.sprung_traps.iter();
                object.insert(
                    "sprungTraps".to_owned(),
                    sprung.map(RealmReference::value).collect(),
                );
            }
            if !self.position.site_activations.is_empty() {
                object.insert(
                    "siteActivations".to_owned(),
                    json!(
                        self.position
                            .site_activations
                            .iter()
                            .map(RealmReference::value)
                            .collect::<Vec<_>>()
                    ),
                );
            }
            if !self.position.new_form_sites.is_empty() {
                let sites = self.position.new_form_sites.iter();
                object.insert(
                    "newFormSites".to_owned(),
                    sites.map(RealmReference::value).collect(),
                );
            }
            if !self.position.site_entry_uses.is_empty() {
                object.insert(
                    "siteEntryUses".to_owned(),
                    json!(
                        self.position
                            .site_entry_uses
                            .iter()
                            .map(RealmReference::value)
                            .collect::<Vec<_>>()
                    ),
                );
            }
            if !self.position.place_entries.is_empty() {
                let entries = self.position.place_entries.iter();
                object.insert(
                    "placeEntries".to_owned(),
                    entries.map(entering::PlaceEntry::value).collect(),
                );
            }
            if !self.position.fire_trails.is_empty() {
                let trails = self.position.fire_trails.iter();
                object.insert(
                    "fireTrails".to_owned(),
                    trails.map(fire_trails::FireTrail::value).collect(),
                );
            }
            if !self.position.waiting_entries.is_empty() {
                let waiting = self.position.waiting_entries.iter();
                object.insert(
                    "waitingEntries".to_owned(),
                    waiting
                        .map(|trigger| self.genesis_trigger_value(trigger))
                        .collect(),
                );
            }
            if !self.position.flood_sources.is_empty() {
                let sources = self.position.flood_sources.iter();
                object.insert(
                    "floodSources".to_owned(),
                    sources.map(floods::FloodSource::value).collect(),
                );
            }
            if !self.position.damage_raises.is_empty() {
                let raises = self.position.damage_raises.iter();
                object.insert(
                    "damageRaises".to_owned(),
                    raises
                        .map(|raise| {
                            json!({
                                "amount": raise.amount,
                                "cell": raise.cell,
                                "sourceInstanceId": raise.source_instance_id,
                            })
                        })
                        .collect(),
                );
            }
            if !self.position.dearer_turns.is_empty() {
                let turns = self.position.dearer_turns.iter();
                object.insert(
                    "dearerTurns".to_owned(),
                    turns
                        .map(|dearer| {
                            json!({
                                "amount": dearer.amount,
                                "seat": dearer.seat,
                                "turnNumber": dearer.turn,
                            })
                        })
                        .collect(),
                );
            }
            if !self.position.affinity_grants.is_empty() {
                let grants = self.position.affinity_grants.iter();
                object.insert(
                    "affinityGrants".to_owned(),
                    grants
                        .map(|grant| {
                            json!({
                                "elements": grant.elements,
                                "siteInstanceId": grant.site_instance_id,
                            })
                        })
                        .collect(),
                );
            }
            if !self.position.site_links.is_empty() {
                let links = self.position.site_links.iter();
                object.insert(
                    "siteLinks".to_owned(),
                    links
                        .map(|link| {
                            json!({
                                "cells": link.cells,
                                "seat": link.seat,
                                "sourceInstanceId": link.source_instance_id,
                            })
                        })
                        .collect(),
                );
            }
            if let Some(gazes) = &self.position.gazes {
                object.insert("gazes".to_owned(), gazes.value());
            }
            if !self.position.unit_shields.is_empty() {
                let shields = self.position.unit_shields.iter();
                object.insert(
                    "unitShields".to_owned(),
                    shields.map(shield::UnitShield::value).collect(),
                );
            }
            if !self.position.site_marks.is_empty() {
                let marks = self.position.site_marks.iter();
                object.insert(
                    "siteMarks".to_owned(),
                    marks.map(suppression::SiteMark::value).collect(),
                );
            }
            if let Some(next) = &self.position.after_genesis_answer {
                object.insert(
                    "afterGenesisAnswer".to_owned(),
                    self.resolution_continuation_value(next),
                );
            }
            if !self.position.held_spells.is_empty() {
                let held = self.position.held_spells.iter().map(|held| {
                    let card = self.cards_value(std::slice::from_ref(&held.card));
                    let mut value = json!({"card": card[0], "holder": held.holder.value()});
                    if held.stolen {
                        value["stolen"] = json!(true);
                    }
                    value
                });
                object.insert("heldSpells".to_owned(), held.collect());
            }
            if let Some(cast) = &self.position.collection_cast {
                object.insert(
                    "collectionCast".to_owned(),
                    self.collection_cast_value(cast),
                );
            }
            if !self.position.waiting_moments.is_empty() {
                let waiting = self.position.waiting_moments.iter();
                object.insert(
                    "waitingMoments".to_owned(),
                    waiting
                        .map(|frame| self.effect_frame_value(frame))
                        .collect(),
                );
            }
            if let Some(moments) = self.position.moments.value() {
                object.insert("moments".to_owned(), moments);
            }
            if !self.position.banished_when_spent.is_empty() {
                object.insert(
                    "banishedWhenSpent".to_owned(),
                    json!(self.position.banished_when_spent),
                );
            }
            if let Some(offer) = &self.position.trap_reuse {
                object.insert("trapReuse".to_owned(), offer.value());
            }
            if !self.position.held_minions.is_empty() {
                let held = self.position.held_minions.iter();
                object.insert(
                    "heldMinions".to_owned(),
                    held.map(suppression::HeldMinion::value).collect(),
                );
            }
            if !self.position.riders.is_empty() {
                let riders = self.position.riders.iter();
                object.insert(
                    "carriedUnits".to_owned(),
                    riders.map(riders::Rider::value).collect(),
                );
            }
            if !self.position.site_floods.is_empty() {
                object.insert(
                    "siteFloods".to_owned(),
                    json!(
                        self.position
                            .site_floods
                            .iter()
                            .map(floods::SiteFlood::value)
                            .collect::<Vec<_>>()
                    ),
                );
            }
            self.insert_pending_genesis_state(object);
            if let Some(pending) = &self.position.pending_damage_order {
                object.insert("pendingDamageOrder".to_owned(), pending.value(self));
            }
            if let Some(pending) = &self.position.pending_deathrites {
                object.insert(
                    "pendingDeathrites".to_owned(),
                    self.pending_deathrites_value(pending),
                );
            }
            if self.rules.has_continuous_control {
                let arrivals = self.position.arrivals.iter();
                object.insert(
                    "arrivals".to_owned(),
                    arrivals.map(super::control::Arrival::value).collect(),
                );
            }
            if let Some(programs) = &self.position.turn_programs {
                // Checkpoints hash this view, so each boundary keeps a key of its own.
                let key = match programs.boundary {
                    TurnBoundary::Start => "startTurnPrograms",
                    TurnBoundary::End => "endTurnPrograms",
                };
                let mut value = json!({
                    "batched": programs.batched,
                    "sources": programs.sources.iter().map(RealmReference::value).collect::<Vec<_>>(),
                });
                if programs.fixed_slots {
                    value["fixedSlots"] = json!(true);
                }
                object.insert(key.to_owned(), value);
            }
            if let Some(pending) = &self.position.pending_trigger_order {
                object.insert(
                    "pendingTriggerOrder".to_owned(),
                    self.trigger_order_value(pending),
                );
            }
            if let Some(pending) = &self.position.pending_end_turn_aura
                && pending.batched
            {
                object.insert(
                    "pendingEndTurnAura".to_owned(),
                    json!({
                        "after": pending.after.as_ref().map(|after| self.resolution_continuation_value(after)),
                        "auraInstanceId": pending.aura_instance_id,
                        "seat": pending.seat,
                        "stage": "move",
                    }),
                );
            }
            if let Some(pending) = &self.position.pending_ability_choice {
                object.insert(
                    "pendingAbilityChoice".to_owned(),
                    self.ability_choice_value(pending),
                );
            }
            self.insert_pending_movement_state(object);
            self.insert_pending_chain_magic_state(object);
            if let Some(pending) = &self.position.pending_cemetery_summon {
                object.insert(
                    "pendingCemeterySummon".to_owned(),
                    json!({
                        "cardInstanceId": pending.card_instance_id,
                        "cardOwner": pending.card_owner,
                        "casterInstanceId": pending.caster_instance_id,
                        "seat": pending.seat,
                        "sourceMagicInstanceId": pending.source_magic_instance_id,
                    }),
                );
            }
            if let Some(pending) = &self.position.pending_discard_cards {
                object.insert(
                    "pendingDiscardCards".to_owned(),
                    json!({
                        "remaining": pending.remaining,
                        "seat": pending.seat,
                        "sourceCardId": pending.source_card_id,
                        "sourceInstanceId": pending.source_instance_id,
                        "sourceOwner": pending.source_owner,
                    }),
                );
            }
            if !self.position.unresolved_casters.is_empty() {
                let casters = self.position.unresolved_casters.iter();
                object.insert(
                    "unresolvedCasters".to_owned(),
                    casters.map(effect::RealmReference::value).collect(),
                );
            }
            if let Some(pending) = &self.position.pending_artifact_entry {
                object.insert(
                    "pendingArtifactEntry".to_owned(),
                    json!({"cast": pending.cast, "seat": pending.seat}),
                );
            }
            if let Some(pending) = &self.position.pending_filtered_site_play {
                object.insert(
                    "pendingFilteredSitePlay".to_owned(),
                    json!({
                        "seat": pending.seat,
                        "sourceCardId": self.rules.cards[usize::from(pending.source_card_id.0)].id,
                        "sourceInstanceId": pending.source_instance_id,
                        "sourceOwner": pending.source_owner,
                        "water": pending.water,
                    }),
                );
            }
            if self.position.turn_controller.is_some()
                || self
                    .position
                    .pending_player_controllers
                    .iter()
                    .any(Option::is_some)
            {
                object.insert(
                    "turnController".to_owned(),
                    json!(self.position.turn_controller),
                );
                object.insert(
                    "pendingPlayerControllers".to_owned(),
                    json!({
                        "north": pending_player_control_value(
                            self.position.pending_player_controllers[0].as_ref(),
                        ),
                        "south": pending_player_control_value(
                            self.position.pending_player_controllers[1].as_ref(),
                        ),
                    }),
                );
            }
        }
        if include_cards {
            let cards: Map<_, _> = self
                .rules
                .cards
                .iter()
                .map(|card| (card.id.clone(), card.value.clone()))
                .collect();
            if let Value::Object(object) = &mut value {
                object.insert("cards".to_owned(), Value::Object(cards));
            }
        }
        self.insert_realm_artifacts(&mut value);
        if !self.position.auras.is_empty() {
            value["realm"]["auras"] = self
                .position
                .auras
                .iter()
                .map(|aura| self.aura_public_value(aura))
                .collect();
        }
        if !self.position.immobile_areas.is_empty() {
            value["realm"]["immobileAreas"] = self
                .position
                .immobile_areas
                .iter()
                .map(|area| {
                    let mut entry = json!({
                        "cells": area.cells,
                        "sourceInstanceId": area.source_instance_id,
                    });
                    if let Some(expires_at_seat) = area.expires_at_seat {
                        entry["expiresAtSeat"] = json!(expires_at_seat);
                    }
                    if area.minions_at_sites_only {
                        entry["minionsAtSitesOnly"] = json!(true);
                    }
                    if area.suppresses_airborne {
                        entry["suppressesAirborne"] = json!(true);
                    }
                    entry
                })
                .collect();
        }
        value
    }

    pub(super) fn insert_pending_chain_magic_state(&self, object: &mut Map<String, Value>) {
        match &self.position.pending_chain_magic {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                let card_id = &self.rules.cards[usize::from(pending.card_id.0)].id;
                object.insert(
                    "pendingChainMagic".to_owned(),
                    json!({
                        "cardId": card_id,
                        "cardInstanceId": pending.card_instance_id,
                        "casterInstanceId": pending.caster_instance_id,
                        "discardCardInstanceId": pending.discard_card_instance_id,
                        "seat": pending.seat,
                        "targets": pending.targets,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingChainMagic".to_owned(), Value::Null);
            }
        }
    }

    pub(super) fn insert_pending_movement_state(&self, object: &mut Map<String, Value>) {
        if let Some(route) = &self.position.pending_route {
            object.insert("pendingRoute".to_owned(), route.value());
        }
        match &self.position.pending_basic_movement {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                object.insert(
                    "pendingBasicMovement".to_owned(),
                    json!({
                        "path": pending.path,
                        "pathIndex": pending.path_index,
                        "purpose": pending.purpose.as_str(),
                        "rangedStrikeUsed": pending.ranged_strike_used,
                        "seat": pending.seat,
                        "sourceInstanceId": pending.source_instance_id,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingBasicMovement".to_owned(), Value::Null);
            }
        }
        match &self.position.pending_ranged_step {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                object.insert(
                    "pendingRangedStep".to_owned(),
                    json!({
                        "seat": pending.seat,
                        "sourceInstanceId": pending.source_instance_id,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingRangedStep".to_owned(), Value::Null);
            }
        }
    }

    pub(super) fn pending_deathrites_value(&self, pending: &PendingDeathrites) -> Value {
        let source_value = |source: &PendingDeathriteSource| {
            json!({
                "controller": source.controller,
                "currentPower": source.current_power,
                "instanceId": source.instance_id,
                "lethal": source.lethal,
                "unit": self.unit_value(&source.unit),
            })
        };
        let batches = pending
            .batches
            .iter()
            .map(|batch| Self::trigger_batch_value(batch, source_value))
            .collect::<Vec<_>>();
        let mut value = json!({
            "batches": batches,
            "marked": pending.marked.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "deckLosers": pending.deck_losers,
            "defeatedAvatars": pending.defeated_avatars,
            "returnDecisionSeat": pending.return_decision_seat,
            "returnPhase": pending.return_phase.as_str(),
        });
        if let Some(source) = &pending.resolving {
            value["resolving"] = source.value();
        }
        if let (Value::Object(object), Some(deferred)) =
            (&mut value, &pending.deferred_magic_resolved)
        {
            let card_id = &self.rules.cards[usize::from(deferred.card_id.0)].id;
            object.insert(
                "deferredOutcomes".to_owned(),
                json!([{
                    "payload": {
                        "cardId": card_id,
                        "instanceId": deferred.instance_id,
                        "owner": deferred.owner,
                    },
                    "type": "magic-resolved",
                }]),
            );
        }
        if let (Value::Object(object), Some(continuation)) = (&mut value, &pending.continuation) {
            object.insert(
                "continuation".to_owned(),
                self.resolution_continuation_value(continuation),
            );
        }
        value
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one exhaustive continuation serialization dispatch"
    )]
    pub(super) fn resolution_continuation_value(
        &self,
        continuation: &ResolutionContinuation,
    ) -> Value {
        match continuation {
            ResolutionContinuation::TriggerBatch(pending) => self.trigger_order_value(pending),
            ResolutionContinuation::Genesis(trigger) => self.genesis_trigger_value(trigger),
            ResolutionContinuation::Sequence(steps) => json!({
                "kind": "sequence",
                "steps": steps.iter().map(|step| self.resolution_continuation_value(step)).collect::<Vec<_>>(),
            }),
            ResolutionContinuation::TokenEntries(entries) => json!({
                "kind": "token-entries",
                "entries": entries.iter().map(|entry| json!({
                    "seat": entry.seat,
                    "unit": self.unit_value(&entry.token),
                    "sourceInstanceId": entry.source_instance_id,
                    "manaPaid": entry.mana_paid,
                })).collect::<Vec<_>>(),
            }),
            ResolutionContinuation::EntryGenesis {
                sources,
                settle_regions,
            } => json!({
                "kind": "entry-genesis",
                "sources": sources.iter().map(|(seat, reference, card_id)| json!({
                    "seat": seat, "source": reference.value(),
                    "cardId": self.rules.cards[usize::from(card_id.0)].id,
                })).collect::<Vec<_>>(),
                "settleRegions": settle_regions,
            }),
            ResolutionContinuation::SiteGenesisTail(continuation) => json!({
                "kind": "site-genesis-tail",
                "cardId": self.rules.cards[usize::from(continuation.card_id.0)].id,
                "cardInstanceId": continuation.card_instance_id,
                "cell": continuation.cell,
                "createRubbleAt": continuation.create_rubble_at,
                "deferToken": continuation.defer_token,
                "spellDrawCount": continuation.genesis_spell_draw_count,
                "originStateVersion": continuation.origin_state_version,
                "seat": continuation.seat,
                "abilitiesLost": continuation.abilities_lost,
            }),
            ResolutionContinuation::StartTurnTriggerComplete { source_instance_id } => json!({
                "kind": "start-turn-trigger-complete",
                "sourceInstanceId": source_instance_id,
            }),
            ResolutionContinuation::LegacyGenesisTail {
                source,
                card_id,
                seat,
            } => json!({
                "kind": "legacy-genesis-tail", "source": source.value(), "cardId": self.rules.cards[usize::from(card_id.0)].id, "seat": seat,
            }),
            ResolutionContinuation::MagicResolved {
                resolution,
                held_card,
            } => json!({
                "kind": "magic-resolved",
                "cardId": self.rules.cards[usize::from(resolution.card_id.0)].id,
                "instanceId": resolution.instance_id,
                "owner": resolution.owner,
                "heldCard": held_card.as_ref().map(|card| self.card_value(card)),
            }),
            ResolutionContinuation::Effect(frame) => self.effect_frame_value(frame),
            ResolutionContinuation::EndTurnAuraDispel(continuation) => json!({
                "kind": "end-turn-aura-dispel",
                "auraInstanceId": continuation.aura_instance_id,
                "endingSeat": continuation.ending_seat,
                "remainingAuraInstanceIds": continuation.remaining_aura_instance_ids,
            }),
            ResolutionContinuation::Blink(continuation) => json!({
                "cardId": continuation.card_id,
                "instanceId": continuation.instance_id,
                "kind": "blink",
                "owner": continuation.owner,
                "seat": continuation.seat,
                "zone": continuation.zone.as_str(),
            }),
            ResolutionContinuation::DragProjectile(continuation) => json!({
                "fightOnArrival": continuation.fight_on_arrival,
                "kind": "drag-projectile",
                "path": continuation.path,
                "pathIndex": continuation.path_index,
                "shooter": continuation.shooter,
                "target": continuation.target,
            }),
            ResolutionContinuation::EndTurn(continuation) => json!({
                "kind": "end-turn",
                "remainingInstanceIds": continuation.remaining_instance_ids,
                "seat": continuation.seat,
            }),
            ResolutionContinuation::EndTurnProgramsComplete { seat } => json!({
                "kind": "end-turn-programs-complete",
                "seat": seat,
            }),
            ResolutionContinuation::StartTurnProgramsComplete => json!({
                "kind": "start-turn-programs-complete",
            }),
            ResolutionContinuation::EndTurnStart(continuation) => json!({
                "kind": "end-turn-start",
                "seat": continuation.seat,
                "expiredDisableEffects": continuation.expired_disable_effects.iter().map(|(instance_id, seat, source_instance_id)| json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })).collect::<Vec<_>>(),
            }),
            ResolutionContinuation::FirstStrike(continuation) => json!({
                "attackerStrikesFirst": continuation.attacker_struck,
                "firstCombatantInstanceIds": continuation.first_combatant_instance_ids,
                "kind": "first-strike",
                "pending": Self::pending_combat_value(&continuation.pending),
            }),
            ResolutionContinuation::LeapAttack(continuation) => json!({
                "ally": continuation.ally,
                "cardId": continuation.card_id,
                "instanceId": continuation.instance_id,
                "kind": "leap-attack",
                "owner": continuation.owner,
                "strikeLocation": continuation.strike_location,
            }),
            ResolutionContinuation::PaidSummon(continuation) => {
                self.paid_summon_continuation_value(continuation)
            }
            ResolutionContinuation::SiteGenesis(continuation) => {
                self.site_genesis_continuation_value(continuation)
            }
        }
    }

    pub(super) fn paid_summon_continuation_value(
        &self,
        continuation: &PaidSummonContinuation,
    ) -> Value {
        let card_id = &self.rules.cards[usize::from(continuation.unit.card.card_id.0)].id;
        let mut descriptor = json!({
            "cardId": card_id,
            "cardInstanceId": continuation.unit.card.instance_id,
            "casterInstanceId": continuation.caster.instance_id(),
            "cell": continuation.unit.location,
            "kind": "summon-minion",
            "manaCost": continuation.mana_paid,
            "sacrificedMinionInstanceIds": continuation.sacrificed_minion_instance_ids,
        });
        let Value::Object(descriptor) = &mut descriptor else {
            unreachable!("summon descriptor is an object");
        };
        if let Some(cells) = continuation.unit.occupied_cells {
            descriptor.insert("cells".to_owned(), json!(cells));
        }
        json!({
            "caster": continuation.caster,
            "descriptor": descriptor,
            "kind": "paid-summon",
            "unit": self.unit_value(&continuation.unit),
        })
    }

    pub(super) fn site_genesis_continuation_value(
        &self,
        continuation: &SiteGenesisContinuation,
    ) -> Value {
        let card_id = &self.rules.cards[usize::from(continuation.card_id.0)].id;
        let mut descriptor = json!({
            "cardId": card_id,
            "cardInstanceId": continuation.card_instance_id,
            "cell": continuation.cell,
            "kind": "play-site",
        });
        let Value::Object(descriptor) = &mut descriptor else {
            unreachable!("site descriptor is an object");
        };
        if let Some(cell) = continuation.create_rubble_at {
            descriptor.insert("createRubbleAt".to_owned(), json!(cell));
        }
        if continuation.from_top_atlas {
            descriptor.insert("fromTopAtlas".to_owned(), json!(true));
        }
        if continuation.defer_token {
            descriptor.insert("genesisTokenChoice".to_owned(), json!("defer"));
        } else if let Some(choice) = continuation.genesis_token_choice {
            descriptor.insert("genesisTokenChoice".to_owned(), json!(choice));
        }
        json!({
            "descriptor": descriptor,
            "genesisGainMana": continuation.genesis_gain_mana.unwrap_or(0),
            "genesisSpellDrawCount": continuation.genesis_spell_draw_count,
            "kind": "site-genesis",
            "originStateVersion": continuation.origin_state_version,
            "seat": continuation.seat,
        })
    }

    pub(super) fn insert_pending_genesis_state(&self, object: &mut Map<String, Value>) {
        match &self.position.pending_genesis_spell {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                object.insert(
                    "pendingGenesisSpell".to_owned(),
                    json!({
                        "seat": pending.seat,
                        "sourceInstanceId": pending.source_instance_id,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingGenesisSpell".to_owned(), Value::Null);
            }
        }
        match &self.position.pending_genesis_spell_order {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                object.insert(
                    "pendingGenesisSpellOrder".to_owned(),
                    json!({
                        "count": pending.count,
                        "seat": pending.seat,
                        "sourceInstanceId": pending.source_instance_id,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingGenesisSpellOrder".to_owned(), Value::Null);
            }
        }
        match &self.position.pending_genesis_token {
            PendingField::Absent => {}
            PendingField::Pending(pending) => {
                object.insert(
                    "pendingGenesisToken".to_owned(),
                    json!({
                        "cell": pending.cell,
                        "seat": pending.seat,
                        "sourceInstanceId": pending.source_instance_id,
                    }),
                );
            }
            PendingField::Resolved => {
                object.insert("pendingGenesisToken".to_owned(), Value::Null);
            }
        }
    }

    /// Hashes the materialized authoritative state.
    ///
    /// # Errors
    ///
    /// Returns [`CanonicalError`] if the boundary state cannot be canonicalized.
    pub fn state_hash(&self) -> Result<IdentityHash, CanonicalError> {
        identity_hash_with_object_field(
            &self.authoritative_state_without_cards(),
            "cards",
            &self.rules.canonical_cards_json,
        )
    }

    pub(super) fn player_value(&self, player: &PlayerPosition) -> Value {
        let mut value = json!({
            "atlas": self.cards_value(&player.atlas),
            "avatar": {
                "card": self.card_value(&player.avatar.card),
                "deathDoorTurn": player.avatar.death_door_turn,
                "life": player.avatar.life,
                "location": player.avatar.location,
                "region": "surface",
                "tapped": player.avatar.tapped,
            },
            "cemetery": self.cards_value(&player.cemetery),
            "domainEstablished": player.domain_established,
            "hand": {
                "atlas": self.cards_value(&player.hand_atlas),
                "spellbook": self.cards_value(&player.hand_spellbook),
            },
            "mana": player.mana,
            "mulliganComplete": player.mulligan_complete,
            "spellbook": self.cards_value(&player.spellbook),
        });
        if let (false, Value::Object(object)) = (player.collection.is_empty(), &mut value) {
            object.insert(
                "collection".to_owned(),
                json!(self.cards_value(&player.collection)),
            );
        }
        if let Some(most) = player.avatar.life_limit {
            value["avatar"]["mostLife"] = json!(most);
        }
        if player.avatar.lasting_power > 0 {
            value["avatar"]["lastingPower"] = json!(player.avatar.lasting_power);
        }
        if let (true, Value::Object(object)) = (player.mana_deficit > 0, &mut value) {
            object.insert("manaDeficit".to_owned(), json!(player.mana_deficit));
        }
        if let (true, Value::Object(object)) = (player.provided_mana > 0, &mut value) {
            object.insert("providedMana".to_owned(), json!(player.provided_mana));
        }
        if let (Some(count), Value::Object(object)) =
            (player.air_thresholds_cast_this_turn, &mut value)
        {
            object.insert("airThresholdsCastThisTurn".to_owned(), json!(count));
        }
        if let (Some(turn), Value::Object(object)) = (
            player.cast_minions_up_to_power_two_to_any_site_turn,
            &mut value,
        ) {
            object.insert(
                "castMinionsUpToPowerTwoToAnySiteTurn".to_owned(),
                json!(turn),
            );
        }
        if let Some(avatar) = value.get_mut("avatar").and_then(Value::as_object_mut) {
            for (key, turn) in [
                ("lastActivatedTurn", player.avatar.last_activated_turn),
                (
                    "lastDroppedArtifactsTurn",
                    player.avatar.last_dropped_artifacts_turn,
                ),
                ("lastInteractedTurn", player.avatar.last_interacted_turn),
                (
                    "lastPickedUpArtifactsTurn",
                    player.avatar.last_picked_up_artifacts_turn,
                ),
            ] {
                if let Some(turn) = turn {
                    avatar.insert(key.to_owned(), json!(turn));
                }
            }
        }
        if !player.avatar.temporary_modifiers.is_empty() {
            value["avatar"]["temporaryModifiers"] = json!(player.avatar.temporary_modifiers);
        }
        value
    }

    pub(super) fn cards_value(&self, cards: &[CardInstance]) -> Vec<Value> {
        cards.iter().map(|card| self.card_value(card)).collect()
    }

    pub(super) fn card_value(&self, card: &CardInstance) -> Value {
        let mut value = json!({
            "cardId": self.rules.cards[usize::from(card.card_id.0)].id,
            "instanceId": card.instance_id,
            "owner": card.owner,
            "source": card.source.as_str(),
        });
        if card.realm_entry > 0 {
            value["realmEntry"] = json!(card.realm_entry);
        }
        value
    }

    pub(super) fn insert_realm_artifacts(&self, value: &mut Value) {
        if self.position.artifacts.is_empty() {
            return;
        }
        value["realm"]["artifacts"] = self
            .position
            .artifacts
            .iter()
            .map(|artifact| self.artifact_value(artifact))
            .collect();
    }

    pub(super) fn artifact_value(&self, artifact: &ArtifactPosition) -> Value {
        let mut value = self.card_value(&artifact.card);
        if let Value::Object(object) = &mut value {
            match &artifact.placement {
                ArtifactPlacement::Carried { bearer, cell } => {
                    object.insert("bearer".to_owned(), json!(bearer));
                    if let Some(cell) = cell {
                        object.insert("bearerCell".to_owned(), json!(cell));
                    }
                }
                ArtifactPlacement::Loose { location, region } => {
                    object.insert("location".to_owned(), json!(location));
                    object.insert("region".to_owned(), json!(region));
                }
            }
        }
        value
    }

    pub(super) fn site_value(&self, site: &SitePosition) -> Value {
        let mut value = self.card_value(&site.card);
        value["controller"] = json!(site.controller);
        if let Some(turn) = site.last_flight_turn {
            value["lastFlightTurn"] = json!(turn);
        }
        if site.warded {
            value["warded"] = json!(true);
        }
        value
    }

    pub(super) fn unit_value(&self, unit: &UnitPosition) -> Value {
        let mut value = self.card_value(&unit.card);
        let Value::Object(object) = &mut value else {
            return value;
        };
        if unit.death_marked {
            object.insert("deathMarked".to_owned(), json!(true));
        }
        object.extend([
            ("controller".to_owned(), json!(unit.controller)),
            ("damage".to_owned(), json!(unit.damage)),
            ("location".to_owned(), json!(unit.location)),
            ("region".to_owned(), json!(unit.region)),
            ("stealthed".to_owned(), json!(unit.stealthed)),
            (
                "summoningSickness".to_owned(),
                json!(unit.summoning_sickness),
            ),
            ("tapped".to_owned(), json!(unit.tapped)),
            ("warded".to_owned(), json!(unit.warded)),
        ]);
        if unit.temporary_modifiers.has(TemporaryModifierKind::Silence) {
            object.insert("silenced".to_owned(), json!(true));
        }
        if let Some(turn) = unit.last_damaged_turn {
            object.insert("lastDamagedTurn".to_owned(), json!(turn));
        }
        if unit.skips_next_untap {
            object.insert("skipsNextUntap".to_owned(), json!(true));
        }
        if let Some(turn) = unit.last_activated_turn {
            object.insert("lastActivatedTurn".to_owned(), json!(turn));
        }
        if let Some(turn) = unit.last_dropped_artifacts_turn {
            object.insert("lastDroppedArtifactsTurn".to_owned(), json!(turn));
        }
        if let Some(turn) = unit.last_interacted_turn {
            object.insert("lastInteractedTurn".to_owned(), json!(turn));
        }
        if let Some(turn) = unit.last_picked_up_artifacts_turn {
            object.insert("lastPickedUpArtifactsTurn".to_owned(), json!(turn));
        }
        if unit.is_large() {
            let cells = Self::unit_occupied_cells(unit);
            object.insert("occupiedCells".to_owned(), json!(cells));
        }
        if unit.planar_gate_voidwalk {
            object.insert("planarGateVoidwalk".to_owned(), json!(true));
        }
        if !unit.disable_effects.is_empty() {
            object.insert(
                "disableEffects".to_owned(),
                json!(
                    unit.disable_effects
                        .iter()
                        .map(|effect| {
                            let mut value = json!({
                                "expiresAtSeat": effect.expires_at_seat,
                                "sourceInstanceId": effect.source_instance_id,
                            });
                            if effect.overstayed {
                                value["overstayed"] = json!(true);
                            }
                            value
                        })
                        .collect::<Vec<_>>()
                ),
            );
        }
        if unit.disabled_until_damaged {
            object.insert("disabledUntilDamaged".to_owned(), json!(true));
        }
        if unit.carried_lance_count > 0 {
            object.insert(
                "carriedLanceCount".to_owned(),
                json!(unit.carried_lance_count),
            );
        }
        if !unit.temporary_modifiers.is_empty() {
            object.insert(
                "temporaryModifiers".to_owned(),
                json!(unit.temporary_modifiers),
            );
        }
        value
    }

    pub(super) fn pending_combat_value(pending: &PendingCombat) -> Value {
        let mut value = json!({
            "allocations": pending.allocations.iter().map(|allocation| json!({
                "amount": allocation.amount,
                "targetInstanceId": allocation.target_instance_id,
            })).collect::<Vec<_>>(),
            "attacker": {
                "instanceId": pending.attacker_instance_id,
                "kind": pending.attacker_kind.as_str(),
                "seat": pending.attacking_seat,
            },
            "attackingSeat": pending.attacking_seat,
            "cell": pending.cell,
            "combatants": pending.combatants,
            "defenders": pending.defenders,
            "originalTarget": pending.original_target,
            "targetRemoved": pending.target_removed,
        });
        if pending.region != Region::Surface {
            value["region"] = json!(pending.region);
        }
        // Written only where they say something new, so older states keep their hashes.
        if pending.origin == FightOrigin::Effect {
            value["origin"] = json!("effect");
        }
        if !pending.struck_first.is_empty() {
            value["struckFirst"] = json!(pending.struck_first);
        }
        value
    }

    pub(super) fn terminal_value(&self) -> Value {
        self.position.terminal.map_or_else(
            || json!({ "status": "active" }),
            |terminal| match terminal {
                TerminalResult::Draw { reason } => json!({
                    "reason": match reason {
                        DrawReason::SimultaneousAvatarDefeat => "simultaneous_avatar_defeat",
                        DrawReason::SimultaneousDefeat => "simultaneous_defeat",
                    },
                    "result": "draw",
                    "status": "finished",
                }),
                TerminalResult::Win {
                    loser,
                    reason,
                    winner,
                } => json!({
                    "loser": loser,
                    "reason": match reason {
                        WinReason::AvatarDefeated => "avatar_defeated",
                        WinReason::DeckEmpty => "deck_empty",
                    },
                    "status": "finished",
                    "winner": winner,
                }),
            },
        )
    }
}
