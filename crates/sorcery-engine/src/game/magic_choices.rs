//! Enumerates the choices a magic effect offers.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn targeted_magic_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
        target_nearby: bool,
        minion_only: bool,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let (origin, cells) = self.spellcaster_occupied_cells(seat, caster_instance_id)?;
        Ok(self.selection_choices(
            seat,
            None,
            (origin.region, cells),
            Some(SelectionSpec::Unit {
                kind: minion_only.then_some(UnitKind::Minion),
                relation: if target_nearby {
                    SpatialRelation::Nearby
                } else {
                    SpatialRelation::Anywhere
                },
                power: None,
                exclude_source: false,
                disabled: false,
            }),
        ))
    }

    pub(super) fn destroy_target_site_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let caster_location = self.spellcaster_location(seat, caster_instance_id)?;
        if caster_location.region == Region::Void {
            return Ok(Vec::new());
        }
        Ok(Cell::ALL
            .into_iter()
            .filter_map(|cell| {
                let site = self.position.sites[cell.index()].as_ref()?;
                let water = self.location_exists_in_region(cell, Region::Underwater);
                if caster_location.region == Region::Underwater && !water
                    || caster_location.region == Region::Underground && water
                {
                    return None;
                }
                Some(MagicChoice {
                    target_location: Some(Location {
                        cell,
                        region: caster_location.region,
                    }),
                    target_site_instance_id: Some(site.card.instance_id.clone()),
                    ..MagicChoice::default()
                })
            })
            .collect())
    }

    pub(super) fn ward_nearby_minion_or_site_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let (origin, caster_cells) = self.spellcaster_occupied_cells(seat, caster_instance_id)?;
        // The minion or site is chosen, not targeted: Stealth does not hide the minion, and the
        // site may be in another region than the caster. An Evil minion cannot be warded.
        let mut choices: Vec<_> = self
            .selected_units(
                UnitQuery {
                    region: Some(origin.region),
                    cells: Some(caster_cells),
                    kind: Some(UnitKind::Minion),
                    controller: None,
                    exclude: None,
                },
                SpatialRelation::Nearby,
                None,
            )
            .into_iter()
            .filter(|target| {
                !self.position.units.iter().any(|unit| {
                    unit.card.instance_id == *target.instance_id() && self.minion_is_evil(unit)
                })
            })
            .map(|target| MagicChoice {
                target: Some(target),
                ..MagicChoice::default()
            })
            .collect();
        choices.extend(Cell::ALL.into_iter().filter_map(|cell| {
            let site = self.position.sites[cell.index()].as_ref()?;
            Self::footprints_nearby(caster_cells, std::slice::from_ref(&cell)).then(|| {
                MagicChoice {
                    target_location: Some(Location {
                        cell,
                        region: Region::Surface,
                    }),
                    target_site_instance_id: Some(site.card.instance_id.clone()),
                    ..MagicChoice::default()
                }
            })
        }));
        Ok(choices)
    }

    pub(super) fn silence_and_tap_nearby_then_may_draw_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let targets = self.targeted_magic_choices(seat, caster_instance_id, true, true)?;
        Ok(targets
            .into_iter()
            .flat_map(|choice| {
                [
                    MagicChoice {
                        target: choice.target.clone(),
                        ..MagicChoice::default()
                    },
                    MagicChoice {
                        target: choice.target,
                        draw_zone: Some(DeckZone::Spellbook),
                        ..MagicChoice::default()
                    },
                ]
            })
            .collect())
    }

    pub(super) fn avatar_player_choices(&self) -> Vec<MagicChoice> {
        [Seat::North, Seat::South]
            .into_iter()
            .map(|target_seat| MagicChoice {
                target: Some(UnitTarget::Avatar {
                    instance_id: self.position.players[seat_index(target_seat)]
                        .avatar
                        .card
                        .instance_id
                        .clone(),
                    seat: target_seat,
                }),
                ..MagicChoice::default()
            })
            .collect()
    }

    pub(super) fn targeted_avatar_seat(
        &self,
        target: Option<&UnitTarget>,
    ) -> Result<Seat, GameError> {
        let Some(UnitTarget::Avatar {
            seat: target_seat,
            instance_id,
        }) = target
        else {
            return Err(GameError::IllegalAction);
        };
        if self.position.players[seat_index(*target_seat)]
            .avatar
            .card
            .instance_id
            != *instance_id
        {
            return Err(GameError::IllegalAction);
        }
        Ok(*target_seat)
    }

    pub(super) fn artifact_controlled_by(artifact: &ArtifactPosition, seat: Seat) -> bool {
        artifact
            .bearer()
            .map_or(artifact.card.owner == seat, |bearer| bearer.seat() == seat)
    }

    pub(super) fn own_artifact_at_location_choices(
        &self,
        seat: Seat,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = self
            .position
            .artifacts
            .iter()
            .filter(|artifact| {
                artifact.card.owner == seat || Self::artifact_controlled_by(artifact, seat)
            })
            .map(|artifact| {
                Ok(MagicChoice {
                    target_artifact_instance_id: Some(artifact.card.instance_id.clone()),
                    target_location: Some(self.artifact_location(artifact)?),
                    ..MagicChoice::default()
                })
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        choices.sort_unstable_by(|left, right| {
            left.target_artifact_instance_id
                .cmp(&right.target_artifact_instance_id)
        });
        Ok(choices)
    }

    /// Stealth also hides what its minion carries from the opponent's targeting.
    pub(super) fn artifact_hidden_from(&self, seat: Seat, artifact_id: &IdentityHash) -> bool {
        self.position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *artifact_id)
            .and_then(|artifact| artifact.bearer())
            .is_some_and(|bearer| {
                bearer.seat() != seat
                    && self.position.units.iter().any(|unit| {
                        unit.card.instance_id == *bearer.instance_id()
                            && self.minion_has_active_stealth(unit)
                    })
            })
    }

    pub(super) fn artifact_target_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let caster_location = self.spellcaster_location(seat, caster_instance_id)?;
        Ok(self
            .position
            .artifacts
            .iter()
            .filter(|artifact| !self.artifact_hidden_from(seat, &artifact.card.instance_id))
            .filter_map(|artifact| {
                let location = self.artifact_location(artifact).ok()?;
                (location.region == caster_location.region).then_some(MagicChoice {
                    target_artifact_instance_id: Some(artifact.card.instance_id.clone()),
                    ..MagicChoice::default()
                })
            })
            .collect())
    }

    pub(super) fn aura_target_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let caster_location = self.spellcaster_location(seat, caster_instance_id)?;
        if caster_location.region != Region::Surface {
            return Ok(Vec::new());
        }
        Ok(self
            .position
            .auras
            .iter()
            .map(|aura| MagicChoice {
                target_aura_instance_id: Some(aura.card.instance_id.clone()),
                ..MagicChoice::default()
            })
            .collect())
    }

    pub(super) fn chain_magic_discard_options(
        &self,
        seat: Seat,
        spell_instance_id: &IdentityHash,
    ) -> Vec<IdentityHash> {
        let player = &self.position.players[seat_index(seat)];
        let mut discard_ids: Vec<_> = player
            .hand_atlas
            .iter()
            .chain(&player.hand_spellbook)
            .filter(|card| card.instance_id != *spell_instance_id)
            .map(|card| card.instance_id.clone())
            .collect();
        discard_ids.sort_unstable();
        discard_ids
    }

    pub(super) fn chain_magic_discard_still_legal(
        &self,
        seat: Seat,
        spell_instance_id: &IdentityHash,
        discard_id: &IdentityHash,
    ) -> bool {
        self.chain_magic_discard_options(seat, spell_instance_id)
            .iter()
            .any(|candidate| candidate == discard_id)
    }

    pub(super) fn with_chosen_hand_discard(
        &self,
        seat: Seat,
        spell_instance_id: &IdentityHash,
        choices: Vec<MagicChoice>,
    ) -> Vec<MagicChoice> {
        if choices.is_empty() {
            return Vec::new();
        }
        let player = &self.position.players[seat_index(seat)];
        let mut discard_ids: Vec<_> = player
            .hand_atlas
            .iter()
            .chain(&player.hand_spellbook)
            .filter(|card| card.instance_id != *spell_instance_id)
            .map(|card| card.instance_id.clone())
            .collect();
        discard_ids.sort_unstable();
        if discard_ids.is_empty() {
            return Vec::new();
        }
        let mut paid = Vec::with_capacity(choices.len() * discard_ids.len());
        for choice in choices {
            for discard_id in &discard_ids {
                paid.push(MagicChoice {
                    discard_card_instance_id: Some(discard_id.clone()),
                    ..choice.clone()
                });
            }
        }
        paid
    }

    pub(super) fn pay_chosen_hand_discard(
        &mut self,
        seat: Seat,
        selected_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let player = &mut self.position.players[seat_index(seat)];
        let (zone, index) = if let Some(index) = player
            .hand_atlas
            .iter()
            .position(|card| card.instance_id == *selected_id)
        {
            (DeckZone::Atlas, index)
        } else if let Some(index) = player
            .hand_spellbook
            .iter()
            .position(|card| card.instance_id == *selected_id)
        {
            (DeckZone::Spellbook, index)
        } else {
            return Err(GameError::IllegalAction);
        };
        let discarded = match zone {
            DeckZone::Atlas => player.hand_atlas.remove(index),
            DeckZone::Spellbook => player.hand_spellbook.remove(index),
        };
        outcomes.push("card-discarded", || {
            json!({
                "cardId": self.rules.cards[usize::from(discarded.card_id.0)].id,
                "instanceId": discarded.instance_id,
                "owner": discarded.owner,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "zone": zone.as_str(),
            })
        });
        self.position.players[seat_index(seat)]
            .cemetery
            .push(discarded);
        Ok(())
    }

    pub(super) fn hand_card_count(&self, seat: Seat) -> usize {
        let player = &self.position.players[seat_index(seat)];
        player.hand_atlas.len() + player.hand_spellbook.len()
    }

    pub(super) fn begin_discard_cards(
        &mut self,
        seat: Seat,
        count: u8,
        source_card_id: &str,
        source_instance_id: &IdentityHash,
        source_owner: Seat,
    ) -> bool {
        let remaining = self.hand_card_count(seat).min(usize::from(count));
        let remaining = u8::try_from(remaining).unwrap_or(count);
        if remaining == 0 {
            return false;
        }
        self.position.pending_discard_cards = Some(PendingDiscardCards {
            remaining,
            seat,
            source_card_id: source_card_id.to_owned(),
            source_instance_id: source_instance_id.clone(),
            source_owner,
        });
        self.position.phase = Phase::DiscardCard;
        self.position.decision_seat = seat;
        true
    }

    pub(super) fn apply_discard_card_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::DiscardCard {
            card_instance_id,
            zone,
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let pending = self
            .position
            .pending_discard_cards
            .clone()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::DiscardCard
            || pending.seat != action.seat
            || pending.remaining == 0
        {
            return Err(GameError::IllegalAction);
        }
        let player = &self.position.players[seat_index(pending.seat)];
        let actual_zone = if player
            .hand_atlas
            .iter()
            .any(|card| card.instance_id == *card_instance_id)
        {
            DeckZone::Atlas
        } else if player
            .hand_spellbook
            .iter()
            .any(|card| card.instance_id == *card_instance_id)
        {
            DeckZone::Spellbook
        } else {
            return Err(GameError::IllegalAction);
        };
        if *zone != actual_zone {
            return Err(GameError::IllegalAction);
        }
        self.pay_chosen_hand_discard(
            pending.seat,
            card_instance_id,
            &pending.source_instance_id,
            outcomes,
        )?;
        let remaining = pending.remaining.saturating_sub(1);
        if remaining == 0 || self.hand_card_count(pending.seat) == 0 {
            self.position.pending_discard_cards = None;
            self.position.decision_seat = self.position.active_seat;
            self.position.phase = if self.position.terminal.is_some() {
                Phase::Terminal
            } else {
                Phase::Main
            };
            Self::emit_continuation_magic_resolved(
                &pending.source_card_id,
                &pending.source_instance_id,
                pending.source_owner,
                outcomes,
            );
        } else {
            self.position.pending_discard_cards = Some(PendingDiscardCards {
                remaining,
                ..pending
            });
        }
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn begin_filtered_site_play(
        &mut self,
        seat: Seat,
        water: bool,
        source_card_id: CardId,
        source_instance_id: &IdentityHash,
        source_owner: Seat,
    ) -> bool {
        if self.position.terminal.is_some() {
            return false;
        }
        self.position.pending_filtered_site_play = Some(PendingFilteredSitePlay {
            seat,
            source_card_id,
            source_instance_id: source_instance_id.clone(),
            source_owner,
            water,
        });
        self.position.phase = Phase::FilteredSitePlay;
        self.position.decision_seat = seat;
        true
    }

    pub(super) fn apply_decline_filtered_site_play(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_filtered_site_play
            .take()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::FilteredSitePlay || pending.seat != action.seat {
            self.position.pending_filtered_site_play = Some(pending);
            return Err(GameError::IllegalAction);
        }
        self.position.decision_seat = self.position.active_seat;
        self.position.phase = if self.position.terminal.is_some() {
            Phase::Terminal
        } else {
            Phase::Main
        };
        self.emit_filtered_magic_resolved(&pending, outcomes);
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn emit_filtered_magic_resolved(
        &self,
        pending: &PendingFilteredSitePlay,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let card_id = &self.rules.cards[usize::from(pending.source_card_id.0)].id;
        Self::emit_continuation_magic_resolved(
            card_id,
            &pending.source_instance_id,
            pending.source_owner,
            outcomes,
        );
    }

    pub(super) fn cemetery_bottom_then_draw_choices(&self, seat: Seat) -> Vec<MagicChoice> {
        let mut ids: Vec<IdentityHash> = self.position.players[seat_index(seat)]
            .cemetery
            .iter()
            .map(|card| card.instance_id.clone())
            .collect();
        ids.sort();
        let mut choices = vec![MagicChoice::default()];
        let mut chosen = Vec::new();
        for count in 1..=3.min(ids.len()) {
            Self::push_cemetery_combinations(&ids, 0, count, &mut chosen, &mut choices);
        }
        choices
    }

    pub(super) fn push_cemetery_combinations(
        ids: &[IdentityHash],
        start: usize,
        remaining: usize,
        chosen: &mut Vec<IdentityHash>,
        choices: &mut Vec<MagicChoice>,
    ) {
        if remaining == 0 {
            choices.push(MagicChoice {
                cemetery_card_instance_ids: chosen.clone(),
                ..MagicChoice::default()
            });
            return;
        }
        for index in start..=ids.len() - remaining {
            chosen.push(ids[index].clone());
            Self::push_cemetery_combinations(ids, index + 1, remaining - 1, chosen, choices);
            chosen.pop();
        }
    }

    pub(super) fn return_cemetery_card_to_deck_bottom(
        &mut self,
        seat: Seat,
        selected_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let selected = {
            let cemetery = &mut self.position.players[seat_index(seat)].cemetery;
            let selected_index = cemetery
                .iter()
                .position(|card| card.instance_id == *selected_id)
                .ok_or(GameError::IllegalAction)?;
            cemetery.remove(selected_index)
        };
        let definition = &self.rules.cards[usize::from(selected.card_id.0)];
        let zone = match definition.facts {
            CardFacts::Site(_) => DeckZone::Atlas,
            _ => DeckZone::Spellbook,
        };
        let selected_card_id = definition.id.clone();
        let owner = selected.owner;
        match zone {
            DeckZone::Atlas => self.position.players[seat_index(owner)]
                .atlas
                .push(selected),
            DeckZone::Spellbook => {
                self.position.players[seat_index(owner)]
                    .spellbook
                    .push(selected);
            }
        }
        outcomes.push("card-returned-to-deck-bottom", || {
            json!({
                "cardId": selected_card_id,
                "instanceId": selected_id,
                "owner": owner,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
                "zone": zone,
            })
        });
        Ok(())
    }

    pub(super) fn own_cemetery_type_choices(
        &self,
        seat: Seat,
        kind: OwnCemeteryReturn,
    ) -> Vec<MagicChoice> {
        let choices: Vec<_> = self.position.players[seat_index(seat)]
            .cemetery
            .iter()
            .filter(|card| kind.matches(&self.rules.cards[usize::from(card.card_id.0)].facts))
            .map(|card| MagicChoice {
                cemetery_minion_instance_id: Some(card.instance_id.clone()),
                ..MagicChoice::default()
            })
            .collect();
        if choices.is_empty() {
            vec![MagicChoice::default()]
        } else {
            choices
        }
    }

    pub(super) fn return_own_cemetery_card(
        &mut self,
        seat: Seat,
        selected_id: &IdentityHash,
        source_instance_id: &IdentityHash,
        kind: OwnCemeteryReturn,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let player = &mut self.position.players[seat_index(seat)];
        let selected_index = player
            .cemetery
            .iter()
            .position(|card| card.instance_id == *selected_id)
            .ok_or(GameError::IllegalAction)?;
        let selected = player.cemetery.remove(selected_index);
        let definition = &self.rules.cards[usize::from(selected.card_id.0)];
        if !kind.matches(&definition.facts) {
            return Err(GameError::IllegalAction);
        }
        let selected_card_id = definition.id.clone();
        let selected_owner = selected.owner;
        match kind.zone() {
            DeckZone::Atlas => player.hand_atlas.push(selected),
            DeckZone::Spellbook => player.hand_spellbook.push(selected),
        }
        outcomes.push(kind.event(), || {
            json!({
                "cardId": selected_card_id,
                "instanceId": selected_id,
                "owner": selected_owner,
                "seat": seat,
                "sourceInstanceId": source_instance_id,
            })
        });
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one closed match keeps every supported Magic choice shape explicit"
    )]
    pub(super) fn magic_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
        card_id: CardId,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let definition = &self.rules.cards[usize::from(card_id.0)];
        let CardFacts::Magic(facts) = &definition.facts else {
            return Err(GameError::IllegalAction);
        };
        if let Some(ability) = &definition.abilities.magic {
            let mut choices =
                self.compiled_magic_choices(seat, caster_instance_id, ability.selection)?;
            if ability.destroys_target() {
                // A minion already dying cannot be destroyed again.
                choices.retain(|choice| {
                    choice.target.as_ref().is_none_or(|target| {
                        !self.position.units.iter().any(|unit| {
                            unit.death_marked && unit.card.instance_id == *target.instance_id()
                        })
                    })
                });
            }
            return Ok(choices);
        }
        let effect = &facts.effect;
        Ok(match effect {
            MagicEffect::DrawSiteThenMayPlayLandSite
            | MagicEffect::DrawSiteThenMayPlayWaterSite
            | MagicEffect::SummonRandomMinionFromAnyCemetery
            | MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(_) => {
                vec![MagicChoice::default()]
            }
            MagicEffect::GrantAirborneToAllyThisTurn
            | MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn
            | MagicEffect::GrantLethalToAllyThisTurn
            | MagicEffect::GrantRangedToAllyThisTurn => self
                .controlled_allies(seat)
                .into_iter()
                .map(|ally| MagicChoice {
                    ally: Some(ally),
                    ..MagicChoice::default()
                })
                .collect(),
            MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell
            | MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell => self
                .controlled_allies(seat)
                .into_iter()
                .filter(|ally| matches!(ally, UnitTarget::Minion { .. }))
                .map(|ally| MagicChoice {
                    ally: Some(ally),
                    ..MagicChoice::default()
                })
                .collect(),
            MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell => {
                let choices = self
                    .controlled_allies(seat)
                    .into_iter()
                    .filter(|ally| self.minion_target_occupies_enemy_site(ally))
                    .map(|ally| MagicChoice {
                        ally: Some(ally),
                        ..MagicChoice::default()
                    })
                    .collect::<Vec<_>>();
                if choices.is_empty() {
                    vec![MagicChoice::default()]
                } else {
                    choices
                }
            }
            MagicEffect::LeapAttackAlly => self.leap_attack_choices(seat)?,
            MagicEffect::AllyStrikesEachEnemyAtItsLocation => self
                .controlled_allies(seat)
                .into_iter()
                .map(|ally| MagicChoice {
                    ally: Some(ally),
                    ..MagicChoice::default()
                })
                .collect(),
            MagicEffect::AllyTakesUpToTwoSteps => self.ally_takes_up_to_two_steps_choices(seat)?,
            MagicEffect::TeleportAllyToTargetSite => {
                self.teleport_ally_to_site_choices(seat, caster_instance_id)?
            }
            MagicEffect::TeleportNearbyAllyThenDrawCard => self.blink_ally_choices(seat)?,
            MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal => {
                self.teleport_target_one_diagonal_choices(seat, caster_instance_id)?
            }
            MagicEffect::LureEnemyMinionOneStepCloser => {
                let enemy_seat = other_seat(seat);
                let tempted: Vec<UnitTarget> = self
                    .position
                    .units
                    .iter()
                    .filter(|unit| {
                        unit.controller == enemy_seat
                            && unit.region != Region::Void
                            && !self.minion_is_disabled(unit)
                            && Self::unit_occupied_cells(unit)
                                .iter()
                                .any(|cell| self.surface_location_exists(*cell))
                    })
                    .map(|unit| UnitTarget::Minion {
                        instance_id: unit.card.instance_id.clone(),
                        seat: enemy_seat,
                    })
                    .collect();
                let mut choices = Vec::new();
                for ally in self.controlled_allies(seat) {
                    let ally_cells = self.unit_target_occupied_cells(&ally)?;
                    for enemy in &tempted {
                        let enemy_cells = self.unit_target_occupied_cells(enemy)?;
                        if !Self::footprints_nearby(ally_cells, enemy_cells) {
                            continue;
                        }
                        let from = self.unit_target_location(enemy)?;
                        let starting_distance = minimum_cardinal_distance(enemy_cells, ally_cells);
                        let area = self
                            .position
                            .units
                            .iter()
                            .find(|unit| unit.card.instance_id == *enemy.instance_id())
                            .and_then(|unit| unit.occupied_cells);
                        let connects_top_bottom = self
                            .position
                            .units
                            .iter()
                            .find(|unit| unit.card.instance_id == *enemy.instance_id())
                            .is_some_and(|unit| self.minion_connects_top_bottom(unit));
                        for destination in self.card_effect_step_destinations(enemy, from)? {
                            let destination_cells = match area {
                                Some(area) => Self::translate_footprint(
                                    area,
                                    from.cell,
                                    destination.cell,
                                    connects_top_bottom,
                                )
                                .ok_or(GameError::IllegalAction)?
                                .to_vec(),
                                None => vec![destination.cell],
                            };
                            if minimum_cardinal_distance(&destination_cells, ally_cells)
                                >= starting_distance
                            {
                                continue;
                            }
                            choices.push(MagicChoice {
                                ally: Some(ally.clone()),
                                tempted_destination: Some(destination),
                                tempted_enemy: Some(enemy.clone()),
                                ..MagicChoice::default()
                            });
                        }
                    }
                }
                if choices.is_empty() {
                    vec![MagicChoice::default()]
                } else {
                    choices
                }
            }
            MagicEffect::FightAllyWithAdjacentEnemy => {
                let unit_targets = |target_seat| {
                    let player = &self.position.players[seat_index(target_seat)];
                    std::iter::once(UnitTarget::Avatar {
                        instance_id: player.avatar.card.instance_id.clone(),
                        seat: target_seat,
                    })
                    .chain(
                        self.position
                            .units
                            .iter()
                            .filter(move |unit| unit.controller == target_seat)
                            .map(move |unit| UnitTarget::Minion {
                                instance_id: unit.card.instance_id.clone(),
                                seat: target_seat,
                            }),
                    )
                    .collect::<Vec<_>>()
                };
                let allies = unit_targets(seat);
                let enemies = unit_targets(other_seat(seat));
                let mut choices = Vec::new();
                // ponytail: the realm is bounded; index only if Duel enumeration profiles hot.
                for ally in allies {
                    let ally_kind = match ally {
                        UnitTarget::Avatar { .. } => UnitKind::Avatar,
                        UnitTarget::Minion { .. } => UnitKind::Minion,
                    };
                    let ally_region = self.unit_target_region(&ally)?;
                    let ally_cells =
                        self.combatant_occupied_cells(ally_kind, ally.seat(), ally.instance_id())?;
                    for target in &enemies {
                        let target_kind = match target {
                            UnitTarget::Avatar { .. } => UnitKind::Avatar,
                            UnitTarget::Minion { .. } => UnitKind::Minion,
                        };
                        if self.unit_target_region(target)? != ally_region
                            || !Self::footprints_here_or_bordering(
                                ally_cells,
                                self.combatant_occupied_cells(
                                    target_kind,
                                    target.seat(),
                                    target.instance_id(),
                                )?,
                            )
                        {
                            continue;
                        }
                        if let UnitTarget::Minion { instance_id, .. } = target {
                            let unit = self
                                .position
                                .units
                                .iter()
                                .find(|unit| unit.card.instance_id == *instance_id)
                                .ok_or(GameError::IllegalAction)?;
                            if self.minion_has_active_stealth(unit) {
                                continue;
                            }
                        }
                        choices.push(MagicChoice {
                            ally: Some(ally.clone()),
                            target: Some(target.clone()),
                            ..MagicChoice::default()
                        });
                    }
                }
                choices
            }
            MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(_) => {
                self.own_artifact_at_location_choices(seat)?
            }
            MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
            | MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps => {
                let (origin, cells) = self.spellcaster_occupied_cells(seat, caster_instance_id)?;
                self.locations_within_measured_steps_from_cells(cells, origin.region, 2)
                    .into_iter()
                    .map(|target_location| MagicChoice {
                        target_location: Some(target_location),
                        ..MagicChoice::default()
                    })
                    .collect()
            }
            MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps => {
                let (origin, cells) = self.spellcaster_occupied_cells(seat, caster_instance_id)?;
                self.locations_within_measured_steps_from_cells(cells, origin.region, 2)
                    .into_iter()
                    .filter(|location| self.is_water_site(location.cell))
                    .map(|target_location| MagicChoice {
                        target_location: Some(target_location),
                        ..MagicChoice::default()
                    })
                    .collect()
            }
            MagicEffect::DamageRandomUnitAtLocation(_) => {
                let region = self.spellcaster_location(seat, caster_instance_id)?.region;
                Cell::ALL
                    .into_iter()
                    .filter(|cell| self.location_exists_in_region(*cell, region))
                    .map(|cell| MagicChoice {
                        target_location: Some(Location { cell, region }),
                        ..MagicChoice::default()
                    })
                    .collect()
            }
            MagicEffect::ReturnMinionFromOwnCemetery => {
                self.own_cemetery_type_choices(seat, OwnCemeteryReturn::Minion)
            }
            MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell => {
                self.cemetery_bottom_then_draw_choices(seat)
            }
            MagicEffect::ReturnTargetArtifactFromOwnCemetery => {
                self.own_cemetery_type_choices(seat, OwnCemeteryReturn::Artifact)
            }
            MagicEffect::ReturnTargetAuraFromOwnCemetery => {
                self.own_cemetery_type_choices(seat, OwnCemeteryReturn::Aura)
            }
            MagicEffect::ReturnTargetMagicFromOwnCemetery => {
                self.own_cemetery_type_choices(seat, OwnCemeteryReturn::Magic)
            }
            MagicEffect::ReturnTargetSiteFromOwnCemetery => {
                self.own_cemetery_type_choices(seat, OwnCemeteryReturn::Site)
            }
            MagicEffect::ReturnTargetMinionToOwnerHand
            | MagicEffect::GrantAirborneToTargetMinion
            | MagicEffect::GrantWardToTargetMinion
            | MagicEffect::HealTargetMinion(_) => {
                self.targeted_magic_choices(seat, caster_instance_id, false, true)?
            }
            MagicEffect::BurrowTargetAdjacentMinion => {
                self.burrow_target_adjacent_minion_choices(seat, caster_instance_id)?
            }
            MagicEffect::BurrowTargetMinionOrArtifact => {
                let mut choices =
                    self.targeted_magic_choices(seat, caster_instance_id, false, true)?;
                choices.extend(self.artifact_target_choices(seat, caster_instance_id)?);
                choices
            }
            MagicEffect::GainControlOfTargetNearbyMinion => {
                self.targeted_magic_choices(seat, caster_instance_id, true, true)?
            }
            MagicEffect::GainControlOfTargetEnemyMinionThisTurn
            | MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost => self
                .targeted_magic_choices(seat, caster_instance_id, false, true)?
                .into_iter()
                .filter(|choice| {
                    choice.target.as_ref().is_some_and(|target| match target {
                        UnitTarget::Avatar {
                            seat: target_seat, ..
                        } => *target_seat != seat,
                        UnitTarget::Minion { instance_id, .. } => self
                            .position
                            .units
                            .iter()
                            .find(|unit| unit.card.instance_id == *instance_id)
                            .is_some_and(|unit| unit.controller != seat),
                    })
                })
                .collect(),
            MagicEffect::KillTargetWoundedMinion => self
                .targeted_magic_choices(seat, caster_instance_id, false, true)?
                .into_iter()
                .filter(|choice| {
                    choice
                        .target
                        .as_ref()
                        .and_then(|target| {
                            self.position
                                .units
                                .iter()
                                .find(|unit| unit.card.instance_id == *target.instance_id())
                        })
                        .is_some_and(|unit| unit.damage > 0 && !unit.death_marked)
                })
                .collect(),
            MagicEffect::BurrowAllMinionsAndArtifactsAtTargetLandSite => {
                if self.spellcaster_location(seat, caster_instance_id)?.region == Region::Surface {
                    Cell::ALL
                        .into_iter()
                        .filter(|cell| self.underground_location_exists(*cell))
                        .filter_map(|cell| {
                            let instance_id = self.position.sites[cell.index()]
                                .as_ref()
                                .map(|site| &site.card.instance_id)
                                .or(self.position.rubble[cell.index()].as_ref())?
                                .clone();
                            Some(MagicChoice {
                                target_location: Some(Location {
                                    cell,
                                    region: Region::Surface,
                                }),
                                target_site_instance_id: Some(instance_id),
                                ..MagicChoice::default()
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
            MagicEffect::WardEachAlliedMinionAtTargetWaterSite => self
                .destroy_target_site_choices(seat, caster_instance_id)?
                .into_iter()
                .filter(|choice| {
                    choice
                        .target_location
                        .is_some_and(|location| self.is_water_site(location.cell))
                })
                .collect(),
            MagicEffect::WardNearbyMinionOrSite => {
                self.ward_nearby_minion_or_site_choices(seat, caster_instance_id)?
            }
            MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell => {
                self.silence_and_tap_nearby_then_may_draw_choices(seat, caster_instance_id)?
            }
            MagicEffect::AllySubmergesTargetNearbyMinion => {
                self.ally_submerges_target_nearby_minion_choices(seat)?
            }
            MagicEffect::PullAdjacentAbovegroundUnitToTargetWaterSiteThenDrawSpell => {
                self.pull_adjacent_aboveground_to_water_site_choices(seat, caster_instance_id)?
            }
            MagicEffect::DestroyTargetSite | MagicEffect::ReturnTargetSiteToOwnerHand => {
                self.destroy_target_site_choices(seat, caster_instance_id)?
            }
            MagicEffect::DestroyTargetArtifact | MagicEffect::ReturnTargetArtifactToOwnerHand => {
                self.artifact_target_choices(seat, caster_instance_id)?
            }
            MagicEffect::DestroyTargetAura | MagicEffect::ReturnTargetAuraToOwnerHand => {
                self.aura_target_choices(seat, caster_instance_id)?
            }
            MagicEffect::TargetPlayerDiscardsCards(_)
            | MagicEffect::TargetPlayerGainsLife(_)
            | MagicEffect::TargetPlayerLosesLife(_)
            | MagicEffect::MillSites(_)
            | MagicEffect::MillSpells(_)
            | MagicEffect::TargetPlayerDrawsSites(_)
            | MagicEffect::TargetPlayerDrawsSpells(_) => self.avatar_player_choices(),
            MagicEffect::DestroyTargetSiteWithDamageGrid(_) => {
                let caster_location = self.spellcaster_location(seat, caster_instance_id)?;
                if caster_location.region == Region::Void {
                    return Ok(Vec::new());
                }
                let mut discard_site_instance_ids: Vec<_> = self.position.players[seat_index(seat)]
                    .hand_atlas
                    .iter()
                    .map(|card| card.instance_id.clone())
                    .collect();
                discard_site_instance_ids.sort_unstable();
                let mut choices = Vec::new();
                for cell in Cell::ALL {
                    let Some(target_site_instance_id) = self.position.sites[cell.index()]
                        .as_ref()
                        .map(|site| &site.card.instance_id)
                        .or(self.position.rubble[cell.index()].as_ref())
                    else {
                        continue;
                    };
                    // A subsurface caster only reaches the layer its own region occupies.
                    let water = self.location_exists_in_region(cell, Region::Underwater);
                    if caster_location.region == Region::Underwater && !water
                        || caster_location.region == Region::Underground && water
                    {
                        continue;
                    }
                    for discard_site_instance_id in &discard_site_instance_ids {
                        choices.push(MagicChoice {
                            discard_site_instance_id: Some(discard_site_instance_id.clone()),
                            target_location: Some(Location {
                                cell,
                                region: caster_location.region,
                            }),
                            target_site_instance_id: Some(target_site_instance_id.clone()),
                            ..MagicChoice::default()
                        });
                    }
                }
                choices
            }
            MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged => {
                self.disable_minion_within_two_steps_choices(seat, caster_instance_id)?
            }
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
            | MagicEffect::SubmergeTargetMinion
            | MagicEffect::HealController(_)
            | MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps
            | MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps
            | MagicEffect::KillTargetMinion
            | MagicEffect::DrawSites(_)
            | MagicEffect::DrawSpells(_)
            | MagicEffect::DamageEachAbovegroundMinionOne
            | MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(_) => {
                return Err(GameError::IllegalAction);
            }
            // Chained Magic enumerates its targets through its own pending decision instead.
            MagicEffect::DamageChainNearbyUnits => {
                return Err(GameError::UnsupportedManifestFact(
                    unsupported_magic_effect(effect)
                        .unwrap_or("Magic effect")
                        .to_owned(),
                ));
            }
        })
    }

    pub(super) fn disable_minion_within_two_steps_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let (origin, cells) = self.spellcaster_occupied_cells(seat, caster_instance_id)?;
        let reach: BTreeSet<_> = self
            .locations_within_measured_steps_from_cells(cells, origin.region, 2)
            .into_iter()
            .map(|location| location.cell)
            .collect();
        let mut targets: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == origin.region
                    && (unit.controller == seat || !self.minion_has_active_stealth(unit))
                    && Self::unit_occupied_cells(unit)
                        .iter()
                        .any(|cell| reach.contains(cell))
            })
            .map(|unit| MagicChoice {
                target: Some(UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: unit.controller,
                }),
                ..MagicChoice::default()
            })
            .collect();
        targets.sort_unstable_by(|left, right| {
            left.target
                .as_ref()
                .expect("measured disable target")
                .instance_id()
                .cmp(
                    right
                        .target
                        .as_ref()
                        .expect("measured disable target")
                        .instance_id(),
                )
        });
        Ok(targets)
    }

    pub(super) fn teleport_ally_to_site_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        if self.spellcaster_location(seat, caster_instance_id)?.region != Region::Surface {
            return Ok(Vec::new());
        }
        // Teleport bypasses the entry gates that only restrict deliberate movement.
        let destinations: Vec<(Location, IdentityHash)> = Cell::ALL
            .into_iter()
            .filter_map(|cell| {
                let instance_id = self.position.sites[cell.index()]
                    .as_ref()
                    .map(|site| &site.card.instance_id)
                    .or(self.position.rubble[cell.index()].as_ref())?
                    .clone();
                Some((
                    Location {
                        cell,
                        region: Region::Surface,
                    },
                    instance_id,
                ))
            })
            .collect();
        let mut choices = Vec::new();
        for ally in self.controlled_allies(seat) {
            let occupied = self.unit_target_occupied_cells(&ally)?.to_vec();
            let power = self.unit_target_entry_power(&ally)?;
            let connects_top_bottom = self.unit_target_connects_top_bottom(&ally);
            for (target_location, target_site_instance_id) in &destinations {
                for area in self.teleport_destination_areas(
                    &occupied,
                    *target_location,
                    connects_top_bottom,
                ) {
                    let cells: &[Cell] = area
                        .as_ref()
                        .map_or(std::slice::from_ref(&target_location.cell), |cells| cells);
                    if !self.teleport_cells_allowed(&occupied, cells, target_location.region, power)
                    {
                        continue;
                    }
                    choices.push(MagicChoice {
                        ally: Some(ally.clone()),
                        ally_destination_cells: area,
                        target_location: Some(*target_location),
                        target_site_instance_id: Some(target_site_instance_id.clone()),
                        ..MagicChoice::default()
                    });
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn teleport_target_one_diagonal_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for minion in self.targeted_magic_choices(seat, caster_instance_id, false, true)? {
            let Some(target) = minion.target.as_ref() else {
                continue;
            };
            let occupied = self.unit_target_occupied_cells(target)?.to_vec();
            let from = self.unit_target_location(target)?;
            let power = self.unit_target_entry_power(target)?;
            let connects_top_bottom = self.unit_target_connects_top_bottom(target);
            for cell in occupied
                .iter()
                .copied()
                .flat_map(|cell| cell.diagonals(false))
                .collect::<BTreeSet<_>>()
            {
                let target_location = Location {
                    cell,
                    region: from.region,
                };
                if !self.location_exists_in_region(cell, from.region) {
                    continue;
                }
                let site_instance_id = self.position.sites[cell.index()]
                    .as_ref()
                    .map(|site| site.card.instance_id.clone())
                    .or_else(|| self.position.rubble[cell.index()].clone());
                for area in
                    self.teleport_destination_areas(&occupied, target_location, connects_top_bottom)
                {
                    let cells: &[Cell] = area
                        .as_ref()
                        .map_or(std::slice::from_ref(&cell), |cells| cells);
                    if !self.teleport_cells_allowed(&occupied, cells, from.region, power) {
                        continue;
                    }
                    choices.push(MagicChoice {
                        ally_destination_cells: area,
                        target: Some(target.clone()),
                        target_location: Some(target_location),
                        target_site_instance_id: site_instance_id.clone(),
                        ..MagicChoice::default()
                    });
                }
            }
        }
        let caster_location = self.spellcaster_location(seat, caster_instance_id)?;
        for artifact in &self.position.artifacts {
            let from = self.artifact_location(artifact)?;
            if from.region != caster_location.region {
                continue;
            }
            for cell in from.cell.diagonals(false) {
                let target_location = Location {
                    cell,
                    region: from.region,
                };
                if !self.location_exists_in_region(cell, from.region) {
                    continue;
                }
                choices.push(MagicChoice {
                    target_artifact_instance_id: Some(artifact.card.instance_id.clone()),
                    target_location: Some(target_location),
                    ..MagicChoice::default()
                });
            }
        }
        if caster_location.region == Region::Surface {
            for aura in &self.position.auras {
                let Some(area) = Self::aura_covered_square(aura) else {
                    continue;
                };
                for destination in Self::aura_one_diagonal_areas(area) {
                    if !destination
                        .iter()
                        .all(|cell| self.location_exists_in_region(*cell, Region::Surface))
                    {
                        continue;
                    }
                    choices.push(MagicChoice {
                        ally_destination_cells: Some(destination),
                        target_aura_instance_id: Some(aura.card.instance_id.clone()),
                        target_location: Some(Location {
                            cell: destination[0],
                            region: Region::Surface,
                        }),
                        ..MagicChoice::default()
                    });
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn aura_one_diagonal_areas(cells: SquareArea) -> Vec<SquareArea> {
        Cell::SQUARE_AREAS
            .into_iter()
            .filter(|candidate| {
                candidate[0] != cells[0]
                    && candidate[0].file_index().abs_diff(cells[0].file_index()) == 1
                    && candidate[0].rank_index().abs_diff(cells[0].rank_index()) == 1
            })
            .collect()
    }

    pub(super) fn blink_ally_choices(&self, seat: Seat) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for ally in self.controlled_allies(seat) {
            let occupied = self.unit_target_occupied_cells(&ally)?.to_vec();
            let from = self.unit_target_location(&ally)?;
            let power = self.unit_target_entry_power(&ally)?;
            let connects_top_bottom = self.unit_target_connects_top_bottom(&ally);
            // Blink relocates without a deliberate step, so only the layer must exist.
            let destinations = occupied
                .iter()
                .copied()
                .flat_map(|cell| {
                    std::iter::once(cell)
                        .chain(cell.bordering(false))
                        .chain(cell.diagonals(false))
                })
                .collect::<BTreeSet<_>>();
            for cell in destinations {
                let target_location = Location {
                    cell,
                    region: from.region,
                };
                if !self.location_exists_in_region(cell, from.region) {
                    continue;
                }
                let site_instance_id = self.position.sites[cell.index()]
                    .as_ref()
                    .map(|site| site.card.instance_id.clone())
                    .or_else(|| self.position.rubble[cell.index()].clone());
                for area in
                    self.teleport_destination_areas(&occupied, target_location, connects_top_bottom)
                {
                    let cells: &[Cell] = area
                        .as_ref()
                        .map_or(std::slice::from_ref(&cell), |cells| cells);
                    if !self.teleport_cells_allowed(&occupied, cells, from.region, power) {
                        continue;
                    }
                    for zone in [DeckZone::Atlas, DeckZone::Spellbook] {
                        choices.push(MagicChoice {
                            ally: Some(ally.clone()),
                            ally_destination_cells: area,
                            draw_zone: Some(zone),
                            target_location: Some(target_location),
                            target_site_instance_id: site_instance_id.clone(),
                            ..MagicChoice::default()
                        });
                    }
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn teleport_destination_areas(
        &self,
        occupied: &[Cell],
        target: Location,
        connects_top_bottom: bool,
    ) -> Vec<Option<SquareArea>> {
        if occupied.len() <= 1 {
            return vec![None];
        }
        Cell::SQUARE_AREAS
            .into_iter()
            .chain(
                connects_top_bottom
                    .then_some(Cell::WRAPPED_SQUARE_AREAS)
                    .into_iter()
                    .flatten(),
            )
            .filter(|area| {
                area.contains(&target.cell) && self.footprint_exists(*area, target.region)
            })
            .map(Some)
            .collect()
    }

    pub(super) fn footprint_exists(&self, cells: SquareArea, region: Region) -> bool {
        cells
            .iter()
            .all(|cell| self.location_exists_in_region(*cell, region))
    }

    pub(super) fn teleport_cells_allowed(
        &self,
        occupied: &[Cell],
        cells: &[Cell],
        region: Region,
        power: u8,
    ) -> bool {
        cells
            .iter()
            .filter(|cell| !occupied.contains(cell))
            .all(|cell| {
                self.teleport_entry_allowed(
                    Location {
                        cell: *cell,
                        region,
                    },
                    power,
                )
            })
    }

    pub(super) fn teleport_entry_allowed(&self, candidate: Location, power: u8) -> bool {
        candidate.region != Region::Surface
            || !self.site_prevents_power_entry(candidate.cell, power)
    }

    pub(super) fn unit_target_entry_power(&self, ally: &UnitTarget) -> Result<u8, GameError> {
        match ally {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(self.avatar_entry_power(*seat))
            }
            UnitTarget::Minion { instance_id, seat } => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                self.minion_entry_power(unit)
            }
        }
    }

    pub(super) fn ally_takes_up_to_two_steps_choices(
        &self,
        seat: Seat,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for ally in self.controlled_allies(seat) {
            let from = self.unit_target_location(&ally)?;
            for destination in self.card_effect_destinations_within(&ally, from, 2)? {
                choices.push(MagicChoice {
                    ally: Some(ally.clone()),
                    ally_destination: Some(destination),
                    ..MagicChoice::default()
                });
            }
        }
        Ok(choices)
    }

    pub(super) fn leap_attack_choices(&self, seat: Seat) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for ally in self.controlled_allies(seat) {
            let from = self.unit_target_location(&ally)?;
            let occupied = self.combatant_occupied_cells(
                match ally {
                    UnitTarget::Avatar { .. } => UnitKind::Avatar,
                    UnitTarget::Minion { .. } => UnitKind::Minion,
                },
                ally.seat(),
                ally.instance_id(),
            )?;
            let destinations = self.card_effect_step_destinations(&ally, from)?;
            for destination in destinations {
                if occupied.len() == 1 {
                    choices.push(MagicChoice {
                        ally: Some(ally.clone()),
                        ally_destination: Some(destination),
                        ..MagicChoice::default()
                    });
                    continue;
                }
                let area = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *ally.instance_id())
                    .and_then(|unit| unit.occupied_cells)
                    .ok_or(GameError::IllegalAction)?;
                let connects_top_bottom = self.minion_connects_top_bottom(
                    self.position
                        .units
                        .iter()
                        .find(|unit| unit.card.instance_id == *ally.instance_id())
                        .ok_or(GameError::IllegalAction)?,
                );
                let destination_cells = Self::translate_footprint(
                    area,
                    from.cell,
                    destination.cell,
                    connects_top_bottom,
                )
                .ok_or(GameError::IllegalAction)?;
                for cell in destination_cells {
                    choices.push(MagicChoice {
                        ally: Some(ally.clone()),
                        ally_destination: Some(destination),
                        ally_strike_location: Some(Location {
                            cell,
                            region: destination.region,
                        }),
                        ..MagicChoice::default()
                    });
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn aboveground_unit_targets(&self) -> Vec<UnitTarget> {
        let mut units = [Seat::North, Seat::South]
            .into_iter()
            .map(|seat| {
                let avatar = &self.position.players[seat_index(seat)].avatar;
                UnitTarget::Avatar {
                    instance_id: avatar.card.instance_id.clone(),
                    seat,
                }
            })
            .collect::<Vec<_>>();
        units.extend(
            self.position
                .units
                .iter()
                .filter(|unit| unit.region == Region::Surface && unit.occupied_cells.is_none())
                .map(|unit| UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: unit.controller,
                }),
        );
        units
    }

    pub(super) fn unit_is_adjacent_to_cell(
        &self,
        unit: &UnitTarget,
        cell: Cell,
    ) -> Result<bool, GameError> {
        Ok(Self::footprints_bordering(
            &[cell],
            self.unit_target_occupied_cells(unit)?,
        ))
    }

    pub(super) fn unit_may_be_pulled_to_water_site(
        &self,
        unit: &UnitTarget,
        location: Location,
    ) -> Result<bool, GameError> {
        if !self.is_water_site(location.cell) {
            return Ok(false);
        }
        if self.unit_target_location(unit)?.region != Region::Surface {
            return Ok(false);
        }
        self.unit_is_adjacent_to_cell(unit, location.cell)
    }

    pub(super) fn burrow_target_adjacent_minion_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let (caster_location, caster_cells) =
            self.spellcaster_occupied_cells(seat, caster_instance_id)?;
        Ok(self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == caster_location.region
                    && (unit.controller == seat || !self.minion_has_active_stealth(unit))
                    && Self::footprints_bordering(caster_cells, Self::unit_occupied_cells(unit))
            })
            .map(|unit| MagicChoice {
                target: Some(UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: unit.controller,
                }),
                ..MagicChoice::default()
            })
            .collect())
    }

    pub(super) fn ally_submerges_target_nearby_minion_choices(
        &self,
        seat: Seat,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for ally in self.controlled_allies(seat) {
            let ally_cells = self.unit_target_occupied_cells(&ally)?;
            let ally_region = self.unit_target_region(&ally)?;
            for unit in &self.position.units {
                if unit.card.instance_id == *ally.instance_id() || unit.region != ally_region {
                    continue;
                }
                if unit.controller != seat && self.minion_has_active_stealth(unit) {
                    continue;
                }
                if !Self::footprints_nearby(ally_cells, Self::unit_occupied_cells(unit)) {
                    continue;
                }
                choices.push(MagicChoice {
                    ally: Some(ally.clone()),
                    target: Some(UnitTarget::Minion {
                        instance_id: unit.card.instance_id.clone(),
                        seat: unit.controller,
                    }),
                    ..MagicChoice::default()
                });
            }
        }
        Ok(choices)
    }

    pub(super) fn pull_adjacent_aboveground_to_water_site_choices(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let mut choices = Vec::new();
        for site_choice in self.destroy_target_site_choices(seat, caster_instance_id)? {
            let Some(location) = site_choice.target_location else {
                continue;
            };
            if !self.is_water_site(location.cell) {
                continue;
            }
            // The site is the target. The unit is only chosen, and there may be none to pull.
            let mut pulled = Vec::new();
            for unit in self.aboveground_unit_targets() {
                if self.unit_is_adjacent_to_cell(&unit, location.cell)? {
                    pulled.push(Some(unit));
                }
            }
            if pulled.is_empty() {
                pulled.push(None);
            }
            for unit in pulled {
                for zone in [DeckZone::Atlas, DeckZone::Spellbook] {
                    choices.push(MagicChoice {
                        draw_zone: Some(zone),
                        target: unit.clone(),
                        ..site_choice.clone()
                    });
                }
            }
        }
        Ok(choices)
    }

    pub(super) fn unit_occupies_enemy_site(&self, unit: &UnitPosition) -> bool {
        let enemy = other_seat(unit.controller);
        Self::unit_occupied_cells(unit).iter().any(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| site.controller == enemy)
        })
    }

    pub(super) fn minion_target_occupies_enemy_site(&self, ally: &UnitTarget) -> bool {
        let UnitTarget::Minion { instance_id, seat } = ally else {
            return false;
        };
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *instance_id
                && unit.controller == *seat
                && self.unit_occupies_enemy_site(unit)
        })
    }

    pub(super) fn controlled_allies(&self, seat: Seat) -> Vec<UnitTarget> {
        let player = &self.position.players[seat_index(seat)];
        std::iter::once(UnitTarget::Avatar {
            instance_id: player.avatar.card.instance_id.clone(),
            seat,
        })
        .chain(
            self.position
                .units
                .iter()
                .filter(move |unit| unit.controller == seat)
                .map(move |unit| UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat,
                }),
        )
        .collect()
    }
}
