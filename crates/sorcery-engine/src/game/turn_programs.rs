//! Authored programs that trigger as their controller's turn starts or ends.
//!
//! Both boundaries share one window: sources are recorded once, their programs go on a batch
//! the controller orders, and a trigger gained before the window closes is refused.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use effect::EffectSource;

impl Game {
    /// Opens the window for `seat`'s turn boundary; true when an authored batch now owns it.
    pub(super) fn open_turn_programs(
        &mut self,
        boundary: TurnBoundary,
        seat: Seat,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<bool, GameError> {
        if !self.rules.cards.iter().any(|card| {
            card.abilities.turn_program(boundary).is_some()
                || (boundary == TurnBoundary::End && Self::wanders(&card.facts))
        }) {
            return Ok(false);
        }
        let sources = self.turn_program_sources(boundary, seat);
        let triggers = self.turn_program_triggers(boundary, seat, &sources)?;
        let fixed_slots = boundary == TurnBoundary::End
            && !triggers.is_empty()
            && triggers
                .iter()
                .all(|trigger| self.is_older_end_turn_trigger(trigger.card_id()));
        // Without an authored program in the game, a turn no older trigger is due in opens nothing.
        if triggers.is_empty() && !self.has_authored_turn_program(boundary) {
            return Ok(false);
        }
        let batch = TriggerBatch::new(triggers, seat);
        self.position.turn_programs = Some(TurnPrograms {
            boundary,
            sources: sources
                .into_iter()
                .map(|(_, reference)| reference)
                .collect(),
            batched: batch.is_some(),
            fixed_slots,
        });
        let Some(batch) = batch else {
            return Ok(false);
        };
        if fixed_slots {
            self.resolve_end_of_each_turn_site_controller_life_loss(seat, outcomes)?;
        } else if self.has_uncompiled_turn_trigger(boundary, seat)? {
            let boundary = boundary.as_str();
            return Err(GameError::UnsupportedMechanic(format!(
                "ordering an authored {boundary}-of-turn program with an uncompiled \
                 {boundary}-of-turn trigger"
            )));
        }
        self.continue_resolution_with_draws(
            ResolutionContinuation::TriggerBatch(Box::new(PendingTriggerOrder {
                batch,
                continuation: Some(match boundary {
                    TurnBoundary::End if fixed_slots => {
                        ResolutionContinuation::EndTurn(EndTurnContinuation {
                            remaining_instance_ids: self.end_turn_death_ids(seat),
                            seat,
                        })
                    }
                    TurnBoundary::End => ResolutionContinuation::EndTurnProgramsComplete { seat },
                    TurnBoundary::Start => ResolutionContinuation::StartTurnProgramsComplete,
                }),
                return_phase: self.position.phase,
                return_decision_seat: self.position.decision_seat,
            })),
            outcomes,
            random_draws,
        )?;
        Ok(true)
    }

    /// Whether any card in the game has an authored program for this boundary.
    fn has_authored_turn_program(&self, boundary: TurnBoundary) -> bool {
        self.rules.cards.iter().any(|card| {
            let (start, end) = match &card.facts {
                CardFacts::Minion(facts) => (
                    &facts.at_start_of_controller_turn_program,
                    &facts.at_end_of_controller_turn_program,
                ),
                CardFacts::Site(facts) => (
                    &facts.at_start_of_controller_turn_program,
                    &facts.at_end_of_controller_turn_program,
                ),
                CardFacts::Aura(_) => {
                    return card.abilities.turn_program(boundary).is_some();
                }
                _ => return false,
            };
            match boundary {
                TurnBoundary::Start => start.is_some(),
                TurnBoundary::End => end.is_some(),
            }
        })
    }

    /// Whether the card is an Aura that burns its square and moves on at the end of every turn.
    pub(super) const fn wanders(facts: &CardFacts) -> bool {
        matches!(
            facts,
            CardFacts::Aura(facts) if matches!(
                facts.effect,
                AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
            )
        )
    }

    /// Whether the card's end-of-turn trigger comes from older facts rather than an authored
    /// program.
    fn is_older_end_turn_trigger(&self, card_id: CardId) -> bool {
        matches!(
            &self.rules.cards[usize::from(card_id.0)].facts,
            CardFacts::Minion(facts) if facts.at_end_of_controller_turn_program.is_none()
        ) || Self::wanders(&self.rules.cards[usize::from(card_id.0)].facts)
    }

    /// Minions and sites whose program triggers at this boundary of `seat`'s turn, and the Auras of either
    /// player that trigger at the end of every turn.
    fn turn_program_sources(
        &self,
        boundary: TurnBoundary,
        seat: Seat,
    ) -> Vec<(CardId, RealmReference)> {
        self.position
            .units
            .iter()
            .filter(|unit| {
                unit.controller == seat
                    && self
                        .compiled_ability(unit.card.card_id, boundary.entry())
                        .is_some()
                    && !self.minion_abilities_lost(unit)
            })
            .map(|unit| &unit.card)
            .chain(Cell::ALL.into_iter().filter_map(|cell| {
                let site = self.position.sites[cell.index()].as_ref()?;
                (site.controller == seat
                    && self
                        .compiled_ability(site.card.card_id, boundary.entry())
                        .is_some()
                    && !self.site_abilities_lost(cell))
                .then_some(&site.card)
            }))
            .chain(
                self.position
                    .auras
                    .iter()
                    .map(|aura| &aura.card)
                    .filter(|card| {
                        boundary == TurnBoundary::End
                            && Self::wanders(&self.rules.cards[usize::from(card.card_id.0)].facts)
                    }),
            )
            .chain(
                self.position
                    .auras
                    .iter()
                    .filter(|aura| {
                        // An Aura's end-of-turn program goes off at the end of every turn.
                        (aura.controller == seat || boundary == TurnBoundary::End)
                            && self
                                .compiled_ability(aura.card.card_id, boundary.entry())
                                .is_some()
                    })
                    .map(|aura| &aura.card),
            )
            .map(|card| (card.card_id, RealmReference::from_card(card)))
            .collect()
    }

    /// Reports a trigger at this boundary that does not resolve through the ordered batch.
    fn has_uncompiled_turn_trigger(
        &self,
        boundary: TurnBoundary,
        seat: Seat,
    ) -> Result<bool, GameError> {
        match boundary {
            TurnBoundary::Start => Ok(!self.start_turn_trigger_instance_ids(seat).is_empty()),
            TurnBoundary::End => self.has_uncompiled_end_turn_trigger(seat),
        }
    }

    /// Builds the triggers that can go on the batch.
    ///
    /// A program with a declared target and no legal candidate cannot be used, so it never
    /// joins and never competes with another trigger. One that says what to do without a target
    /// can.
    fn turn_program_triggers(
        &self,
        boundary: TurnBoundary,
        seat: Seat,
        sources: &[(CardId, RealmReference)],
    ) -> Result<Vec<GenesisTrigger>, GameError> {
        let mut triggers = Vec::with_capacity(sources.len());
        for (card_id, reference) in sources {
            if let Some(aura) = self
                .position
                .auras
                .iter()
                .find(|aura| reference.matches(&aura.card))
            {
                let source = EffectSource {
                    instance_id: aura.card.instance_id.clone(),
                    owner: aura.card.owner,
                    controller: aura.controller,
                    realm: Some(reference.clone()),
                    actor: None,
                    region: aura
                        .cells
                        .first()
                        .map_or(Region::Surface, |cell| self.wandering_region(*cell)),
                    cells: aura.cells.clone(),
                    damage: UnitDamageSource {
                        card: aura.card.card_id,
                        origin: DamageOrigin::Other,
                        current_power: 0,
                        lethal: false,
                    },
                };
                triggers.push(
                    if Self::wanders(&self.rules.cards[usize::from(card_id.0)].facts) {
                        GenesisTrigger::WanderingAura {
                            card_id: *card_id,
                            source,
                        }
                    } else {
                        GenesisTrigger::Compiled(self.effect_frame(
                            *card_id,
                            boundary.entry(),
                            source,
                            None,
                            None,
                            None,
                        )?)
                    },
                );
                continue;
            }
            let site = self.referenced_site_cell(reference).and_then(|cell| {
                let site = self.position.sites[cell.index()].as_ref()?;
                Some(Self::site_effect_source(site, cell, seat))
            });
            let source = match site {
                Some(source) => source,
                None => self.unit_effect_source(&UnitTarget::Minion {
                    seat,
                    instance_id: reference.instance_id().clone(),
                })?,
            };
            let program = self
                .compiled_ability(*card_id, boundary.entry())
                .ok_or(GameError::IllegalAction)?;
            if !program.asks_whether_declared()
                && self
                    .selection_choices(
                        seat,
                        Some(&source.instance_id),
                        (source.region, &source.cells),
                        program.selection,
                    )
                    .is_empty()
            {
                continue;
            }
            triggers.push(GenesisTrigger::Compiled(self.effect_frame(
                *card_id,
                boundary.entry(),
                source,
                None,
                None,
                None,
            )?));
        }
        Ok(triggers)
    }

    /// Closes the start-of-turn window once an action settles in the Draw phase.
    ///
    /// Some uncompiled start-of-turn triggers enter that phase before their own deaths finish,
    /// so the window outlives them.
    pub(super) fn close_start_turn_window(&mut self) -> Result<(), GameError> {
        if self.position.phase == Phase::Draw
            && self
                .position
                .turn_programs
                .as_ref()
                .is_some_and(|programs| programs.boundary == TurnBoundary::Start)
        {
            self.reject_late_turn_triggers()?;
            self.position.turn_programs = None;
        }
        Ok(())
    }

    /// Ends a batch of older end-of-turn triggers before the fixed steps behind it.
    ///
    /// Those steps then resolve, and are saved, as in a turn where none of them was due.
    pub(super) fn finish_older_turn_programs(&mut self) -> Result<(), GameError> {
        if self
            .position
            .turn_programs
            .as_ref()
            .is_some_and(|programs| programs.fixed_slots)
        {
            self.reject_late_turn_triggers()?;
            if self.has_authored_turn_program(TurnBoundary::End) {
                if let Some(programs) = &mut self.position.turn_programs {
                    programs.batched = false;
                    programs.fixed_slots = false;
                }
            } else {
                self.position.turn_programs = None;
            }
        }
        Ok(())
    }

    /// Whether an authored turn batch is resolving.
    pub(super) fn turn_programs_resolving(&self) -> bool {
        self.position
            .turn_programs
            .as_ref()
            .is_some_and(|programs| programs.batched)
    }

    /// Settles between the steps of an authored turn batch, nested Genesis included.
    ///
    /// Outside such a batch, and inside a death chain that settles for itself, this does nothing.
    pub(super) fn settle_within_turn_programs(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        Ok(self.turn_programs_resolving()
            && self.position.pending_deathrites.is_none()
            && self.settle_consequences(outcomes)?)
    }

    /// Settles everything the last step changed: regions, lost marks, control and power.
    ///
    /// Returns whether that opened work the caller must wait behind.
    pub(super) fn settle_consequences(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        // The units themselves count too: a Deathrite's token can take the place of the dead.
        let marks = |game: &Self| {
            let units = game.position.units.iter();
            units
                .map(|unit| {
                    let reference = RealmReference::from_card(&unit.card);
                    (reference, unit.controller, unit.stealthed, unit.warded)
                })
                .collect::<Vec<_>>()
        };
        loop {
            self.reject_late_turn_triggers()?;
            let before = marks(self);
            self.settle_continuous_control(outcomes)?;
            self.settle_region_occupancy(outcomes)?;
            self.settle_nearby_enemy_stealth(outcomes)?;
            self.settle_static_power_deaths(outcomes)?;
            if self.position.terminal.is_some() || self.position.pending_deathrites.is_some() {
                return Ok(true);
            }
            // A death can end control of a unit whose return changes something else.
            if marks(self) == before {
                return Ok(false);
            }
        }
    }

    /// Whether a changed source is ignored at this boundary rather than refused.
    ///
    /// A wandering Aura burns at every end of turn, so its deaths and damage can send a stolen
    /// minion home or wake a sleeping one in ordinary play. Until the rules settle it, only the
    /// triggers recorded as the window opened count, and each needs its source unchanged.
    pub(super) fn ignores_changed_turn_triggers(&self, boundary: TurnBoundary) -> bool {
        boundary == TurnBoundary::End
            && self
                .rules
                .cards
                .iter()
                .any(|card| Self::wanders(&card.facts))
    }

    /// The rules do not say whether a source that arrives or regains its ability while turn
    /// triggers resolve still triggers. One that has no legal target could not trigger either way.
    ///
    /// Runs wherever such a source can appear and before anything can remove or suppress it, so
    /// one that is gone again before the window closes is still reported.
    pub(super) fn reject_late_turn_triggers(&self) -> Result<(), GameError> {
        let Some(programs) = &self.position.turn_programs else {
            return Ok(());
        };
        let seat = self.position.active_seat;
        let mut late = self.turn_program_sources(programs.boundary, seat);
        late.retain(|(_, reference)| !programs.sources.contains(reference));
        if (!self.ignores_changed_turn_triggers(programs.boundary)
            && !self.turn_program_triggers(programs.boundary, seat, &late)?.is_empty())
            // These are read again as the turn is cleaned up, so they can't simply be ignored.
            // An authored batch starts only when no uncompiled trigger is due.
            || (programs.batched && !programs.fixed_slots && self.has_uncompiled_turn_trigger(programs.boundary, seat)?)
        {
            return Err(GameError::UnsupportedMechanic(format!(
                "{0}-of-turn trigger gained during the {0} phase is unresolved",
                programs.boundary.as_str()
            )));
        }
        Ok(())
    }

    /// Whether a waiting turn trigger still resolves: a departed source leaves it ignored.
    ///
    /// The rules do not settle a source that stays but loses its ability or changes
    /// controller first.
    pub(super) fn waiting_turn_trigger_resolves(
        &self,
        boundary: TurnBoundary,
        source: &effect::EffectSource,
    ) -> Result<bool, GameError> {
        let site = source
            .realm
            .as_ref()
            .and_then(|reference| self.referenced_site_cell(reference));
        if let Some(cell) = site {
            let changed = self.site_abilities_lost(cell)
                || self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| site.controller != source.controller);
            if changed && !self.ignores_changed_turn_triggers(boundary) {
                return Err(GameError::UnsupportedMechanic(
                    "turn trigger whose site lost its ability or changed controller is unresolved"
                        .to_owned(),
                ));
            }
            return Ok(!changed);
        }
        // No effect takes an Aura's ability or changes who controls it.
        if source.realm.as_ref().is_some_and(|reference| {
            self.position
                .auras
                .iter()
                .any(|aura| reference.matches(&aura.card))
        }) {
            return Ok(true);
        }
        let Some(unit) = source.realm.as_ref().and_then(|reference| {
            self.position
                .units
                .iter()
                .find(|unit| reference.matches(&unit.card))
        }) else {
            return Ok(false);
        };
        if unit.controller != source.controller || self.minion_abilities_lost(unit) {
            if self.ignores_changed_turn_triggers(boundary) {
                return Ok(false);
            }
            return Err(GameError::UnsupportedMechanic(
                "turn trigger whose source lost its ability or changed controller is unresolved"
                    .to_owned(),
            ));
        }
        Ok(true)
    }
}
