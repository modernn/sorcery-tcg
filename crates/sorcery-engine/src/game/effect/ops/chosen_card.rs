//! Picking one card outside the realm and doing something with it.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog};
use crate::ability::{CardDestination, CardFilter, CardZone, ChosenCardPlace, SpatialRelation};
use crate::action::{ActionDescriptor, DeckZone};
use crate::game::choices::{AbilityChoiceSpec, PendingAbilityChoice};
use crate::game::resolution::TokenEntryContinuation;
use crate::game::{
    AbilityEntry, ArtifactPlacement, ArtifactPosition, CardFacts, CardInstance, EngineRandomDraw,
    IdentityHash, IssuedAction, Location, Phase, Region, Seat, SummonPlacement, json, other_seat,
    seat_index,
};

impl Game {
    /// The owner's zones a card can be picked from, in order, for a player looking there.
    pub(in crate::game) fn zone_cards(&self, seat: Seat, zone: CardZone) -> Vec<&CardInstance> {
        let own = &self.position.players[seat_index(seat)];
        let other = &self.position.players[seat_index(other_seat(seat))];
        match zone {
            CardZone::Collection => own.collection.iter().collect(),
            CardZone::Hand => own.hand_spellbook.iter().chain(&own.hand_atlas).collect(),
            CardZone::OwnCemetery => own.cemetery.iter().collect(),
            CardZone::AnyCemetery => own.cemetery.iter().chain(&other.cemetery).collect(),
            CardZone::OpponentCemetery => other.cemetery.iter().collect(),
            CardZone::Spellbook => own.spellbook.iter().collect(),
            CardZone::Atlas => own.atlas.iter().collect(),
            // Whose it is, is known only while a program runs.
            CardZone::SameCemetery
            | CardZone::Looked
            | CardZone::CollectionLikeHeld
            | CardZone::WallsAndMonumentsBeside => Vec::new(),
            CardZone::AnyRealm => {
                let units = self.position.units.iter();
                units
                    .filter(|unit| self.minion_facts_of(unit).also_artifact)
                    .map(|unit| &unit.card)
                    .chain(
                        self.position
                            .artifacts
                            .iter()
                            .map(|artifact| &artifact.card),
                    )
                    .collect()
            }
            CardZone::HandOrSpellbook => own.hand_spellbook.iter().chain(&own.spellbook).collect(),
            CardZone::HandCemeteryOrSpellbook => own
                .hand_spellbook
                .iter()
                .chain(&own.cemetery)
                .chain(&own.spellbook)
                .collect(),
            CardZone::OwnDeadThisTurn => own
                .cemetery
                .iter()
                .filter(|card| self.died_this_turn(&card.instance_id))
                .collect(),
            CardZone::OwnRealm => {
                let units = self.position.units.iter();
                let artifacts = self.position.artifacts.iter();
                let auras = self.position.auras.iter();
                units
                    .filter(|unit| unit.controller == seat)
                    .map(|unit| &unit.card)
                    .chain(
                        artifacts
                            .filter(|artifact| {
                                artifact
                                    .bearer()
                                    .is_some_and(|bearer| bearer.seat() == seat)
                            })
                            .map(|artifact| &artifact.card),
                    )
                    .chain(
                        auras
                            .filter(|aura| aura.controller == seat)
                            .map(|aura| &aura.card),
                    )
                    .collect()
            }
        }
    }

    pub(in crate::game) fn card_passes(&self, card: &CardInstance, filter: &CardFilter) -> bool {
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        filter.accepts(&definition.id, &definition.facts)
    }

    pub(in crate::game) fn cards_in_zone(
        &self,
        seat: Seat,
        zone: CardZone,
        filter: &CardFilter,
    ) -> Vec<&CardInstance> {
        self.zone_cards(seat, zone)
            .into_iter()
            .filter(|card| self.card_passes(card, filter))
            .collect()
    }

    /// Takes a card out of whichever of these zones it is in.
    pub(in crate::game) fn take_from_zones(
        &mut self,
        instance_id: &IdentityHash,
    ) -> Option<CardInstance> {
        for player in &mut self.position.players {
            for zone in [
                &mut player.collection,
                &mut player.cemetery,
                &mut player.hand_spellbook,
                &mut player.hand_atlas,
                &mut player.spellbook,
                &mut player.atlas,
            ] {
                if let Some(index) = zone
                    .iter()
                    .position(|card| card.instance_id == *instance_id)
                {
                    return Some(zone.remove(index));
                }
            }
        }
        None
    }

    /// Who picks the card of the `choose-card` the frame has just read.
    fn card_chooser(&self, frame: &EffectFrame) -> Seat {
        let by_opponent = self
            .compiled_ability(frame.card_id, frame.entry)
            .zip(frame.cursor.checked_sub(1))
            .and_then(|(program, index)| program.effects.get(index))
            .is_some_and(|effect| {
                matches!(
                    effect,
                    crate::ability::Effect::ChooseCard {
                        by_opponent: true,
                        ..
                    }
                )
            });
        if by_opponent {
            other_seat(frame.source.controller)
        } else {
            frame.source.controller
        }
    }

    fn card_choices(
        &self,
        frame: &EffectFrame,
    ) -> Result<(Vec<IdentityHash>, bool, CardZone), GameError> {
        let program = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?;
        let Some(crate::ability::Effect::ChooseCard {
            from,
            cards,
            optional,
            ..
        }) = frame
            .cursor
            .checked_sub(1)
            .and_then(|index| program.effects.get(index))
        else {
            return Err(GameError::IllegalAction);
        };
        // Copies of one card in a place are the same choice.
        let mut seen = Vec::new();
        let mut found = Vec::new();
        let (seat, zone) = match (from, frame.card_cemetery) {
            (CardZone::SameCemetery, Some(seat)) => (seat, CardZone::OwnCemetery),
            _ => (self.card_chooser(frame), *from),
        };
        let mut candidates = self.cards_in_zone(seat, zone, cards);
        if zone == CardZone::Looked {
            candidates = self.cards_in_zone(seat, CardZone::Spellbook, cards);
            candidates.retain(|card| {
                frame.looked.contains(&card.instance_id)
                    && !frame.taken_names.contains(&card.card_id)
            });
        } else if zone == CardZone::CollectionLikeHeld {
            let rarity = self.artifact_rarity(frame.held_card.as_ref());
            candidates = self.cards_in_zone(seat, CardZone::Collection, cards);
            candidates.retain(|card| {
                rarity.is_some() && self.artifact_rarity(Some(&card.instance_id)) == rarity
            });
        }
        if zone == CardZone::WallsAndMonumentsBeside {
            candidates = self.walls_and_monuments_beside(frame)?;
        }
        for card in candidates {
            if matches!(
                zone,
                CardZone::OwnRealm | CardZone::AnyRealm | CardZone::WallsAndMonumentsBeside
            ) {
                found.push(card.instance_id.clone());
                continue;
            }
            let owner = &self.position.players[seat_index(card.owner)];
            let place = [&owner.hand_spellbook, &owner.hand_atlas, &owner.cemetery]
                .into_iter()
                .position(|zone| zone.iter().any(|own| own.instance_id == card.instance_id));
            let same = (card.card_id, card.owner, place);
            if frame
                .magic
                .as_ref()
                .is_some_and(|magic| magic.instance_id == card.instance_id)
                || seen.contains(&same)
            {
                continue;
            }
            seen.push(same);
            found.push(card.instance_id.clone());
        }
        found.sort_unstable();
        Ok((found, *optional, *from))
    }

    /// The rarity of an artifact in somebody's hand or collection.
    fn artifact_rarity(&self, card: Option<&IdentityHash>) -> Option<crate::deck::Rarity> {
        let card = self.card_outside(card?)?;
        match &self.rules.cards[usize::from(card.card_id.0)].facts {
            CardFacts::Artifact(facts) => facts.rarity,
            CardFacts::Minion(facts) if facts.also_artifact => facts.rarity,
            _ => None,
        }
    }

    fn note_card_cemetery(&self, frame: &mut EffectFrame) {
        frame.card_cemetery = [Seat::North, Seat::South].into_iter().find(|seat| {
            self.position.players[seat_index(*seat)]
                .cemetery
                .iter()
                .any(|card| Some(&card.instance_id) == frame.chosen_card.as_ref())
        });
    }

    /// Asks for the card. A single one that must be taken needs no question. Returns the frame
    /// back when there is nothing to ask.
    pub(in crate::game) fn begin_card_choice(
        &mut self,
        mut frame: EffectFrame,
    ) -> Result<Option<EffectFrame>, GameError> {
        frame.chosen_card = None;
        frame.chosen_card_place = None;
        let (found, optional, _) = self.card_choices(&frame)?;
        if found.is_empty() {
            return Ok(Some(frame));
        }
        if let ([only], false) = (&found[..], optional) {
            frame.chosen_card = Some(only.clone());
            self.note_card_cemetery(&mut frame);
            return Ok(Some(frame));
        }
        let controller = self.card_chooser(&frame);
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec: AbilityChoiceSpec::Card,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
        Ok(None)
    }

    pub(in crate::game) fn append_card_choice_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        frame: &EffectFrame,
    ) -> Result<(), GameError> {
        let (found, optional, _) = self.card_choices(frame)?;
        for card in found.into_iter().map(Some).chain(optional.then_some(None)) {
            let name = card.as_ref().and_then(|id| {
                self.position
                    .players
                    .iter()
                    .flat_map(|player| {
                        player
                            .collection
                            .iter()
                            .chain(&player.cemetery)
                            .chain(&player.hand_spellbook)
                            .chain(&player.hand_atlas)
                            .chain(&player.spellbook)
                            .chain(&player.atlas)
                    })
                    .chain(self.position.units.iter().map(|unit| &unit.card))
                    .chain(
                        self.position
                            .artifacts
                            .iter()
                            .map(|artifact| &artifact.card),
                    )
                    .chain(self.position.auras.iter().map(|aura| &aura.card))
                    .chain(self.position.sites.iter().flatten().map(|site| &site.card))
                    .find(|card| card.instance_id == *id)
                    .map(|card| self.rules.cards[usize::from(card.card_id.0)].id.clone())
            });
            let label = name.map_or_else(
                || "Choose no card".to_owned(),
                |name| format!("Choose {name}"),
            );
            self.push_action(
                actions,
                ActionDescriptor::ChooseAbilityCard {
                    card_instance_id: card,
                    source_instance_id: frame.source.instance_id.clone(),
                },
                label,
            );
        }
        Ok(())
    }

    pub(in crate::game) fn card_choice_is_empty(
        &self,
        frame: &EffectFrame,
    ) -> Result<bool, GameError> {
        Ok(self.card_choices(frame)?.0.is_empty())
    }

    pub(in crate::game) fn apply_ability_card_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        card: Option<&IdentityHash>,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let Some(pending) = self
            .position
            .pending_ability_choice
            .as_ref()
            .filter(|pending| {
                self.position.phase == Phase::AbilityChoice
                    && pending.spec == AbilityChoiceSpec::Card
                    && seat == self.card_chooser(&pending.frame)
                    && *source == pending.frame.source.instance_id
            })
        else {
            return Err(GameError::IllegalAction);
        };
        let (found, optional, from) = self.card_choices(&pending.frame)?;
        if card.map_or(!optional, |card| !found.contains(card)) {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending card choice");
        pending.frame.chosen_card = card.cloned();
        self.note_card_cemetery(&mut pending.frame);
        outcomes.push("ability-card-choice-committed", || {
            // What someone found in their own deck or hand is nobody else's business.
            let shown = card.filter(|_| {
                matches!(
                    from,
                    CardZone::OwnCemetery
                        | CardZone::AnyCemetery
                        | CardZone::OpponentCemetery
                        | CardZone::SameCemetery
                        | CardZone::OwnDeadThisTurn
                        | CardZone::OwnRealm
                        | CardZone::AnyRealm
                        | CardZone::WallsAndMonumentsBeside
                )
            });
            json!({"cardInstanceId": shown, "chosen": card.is_some(), "seat": seat,
                "sourceInstanceId": source})
        });
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    fn chosen_card(&self, frame: &EffectFrame) -> Option<&CardInstance> {
        self.card_outside(frame.chosen_card.as_ref()?)
    }

    /// The card with this identity in a hand, deck, cemetery or collection.
    pub(in crate::game) fn card_outside(&self, id: &IdentityHash) -> Option<&CardInstance> {
        self.position.players.iter().find_map(|player| {
            player
                .collection
                .iter()
                .chain(&player.cemetery)
                .chain(&player.hand_spellbook)
                .chain(&player.hand_atlas)
                .chain(&player.spellbook)
                .chain(&player.atlas)
                .find(|card| card.instance_id == *id)
        })
    }

    /// Where the chosen minion or artifact could enter.
    pub(in crate::game) fn chosen_card_places(
        &self,
        frame: &EffectFrame,
        at: ChosenCardPlace,
    ) -> Result<Vec<Location>, GameError> {
        let Some(card) = self.chosen_card(frame) else {
            return Ok(Vec::new());
        };
        let places = match at {
            ChosenCardPlace::Source | ChosenCardPlace::NearSource => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                let relation = if at == ChosenCardPlace::Source {
                    SpatialRelation::Here
                } else {
                    SpatialRelation::Nearby
                };
                self.selected_locations(region, &cells, relation)
            }
            ChosenCardPlace::Chosen => {
                let Some(unit) = frame
                    .chosen
                    .as_ref()
                    .filter(|unit| self.realm_reference_exists(unit))
                else {
                    return Ok(Vec::new());
                };
                let (region, cells) = self.referenced_geometry(unit)?;
                self.selected_locations(region, &cells, SpatialRelation::Here)
            }
            ChosenCardPlace::ChosenSite => frame
                .chosen_site
                .as_ref()
                .and_then(|site| self.site_destination_cell(site))
                .map(|cell| Location {
                    cell,
                    region: Region::Surface,
                })
                .into_iter()
                .collect(),
        };
        let facts = match &self.rules.cards[usize::from(card.card_id.0)].facts {
            CardFacts::Artifact(_) => return Ok(places),
            CardFacts::Minion(facts) => facts,
            _ => return Ok(Vec::new()),
        };
        if facts.occupies_square_area_two || facts.occupies_outer_squares {
            return Err(GameError::UnsupportedMechanic(
                "an ability that brings in a large minion is unresolved".to_owned(),
            ));
        }
        let seat = frame.source.controller;
        Ok(places
            .into_iter()
            .filter(|place| {
                !self.summon_kept_out(&[place.cell], seat)
                    && self.teleport_entry_allowed(
                        *place,
                        seat,
                        self.prospective_minion_entry_power(
                            seat,
                            facts,
                            std::slice::from_ref(&place.cell),
                            None,
                        ),
                    )
            })
            .collect())
    }

    /// Brings the chosen card into the realm. Returns false when it must wait for a place.
    pub(in crate::game) fn op_bring_in_card(
        &mut self,
        frame: &mut EffectFrame,
        at: ChosenCardPlace,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let places = self.chosen_card_places(frame, at)?;
        let place = match (&places[..], frame.chosen_card_place.take()) {
            ([], _) => return Ok(true),
            (_, Some(place)) if places.contains(&place) => place,
            ([only], _) => *only,
            _ => return Ok(false),
        };
        let Some(mut card) = frame
            .chosen_card
            .take()
            .and_then(|id| self.take_from_zones(&id))
        else {
            return Ok(true);
        };
        let seat = frame.source.controller;
        match &self.rules.cards[usize::from(card.card_id.0)].facts {
            CardFacts::Minion(_) => {}
            _ => {
                card.enter_realm()?;
                outcomes.push("artifact-brought-in", || {
                    json!({
                        "cardId": self.rules.cards[usize::from(card.card_id.0)].id,
                        "instanceId": card.instance_id,
                        "location": place,
                        "owner": card.owner,
                        "seat": seat,
                        "sourceInstanceId": frame.source.instance_id,
                    })
                });
                self.position.artifacts.push(ArtifactPosition {
                    card,
                    placement: ArtifactPlacement::Loose {
                        location: place.cell,
                        region: place.region,
                    },
                });
                frame.pending_settlement = Some(EffectSettlement::Region);
                return Ok(true);
            }
        }
        let entry = self.card_entry(frame, seat, card, place)?;
        if frame.entry == AbilityEntry::Deathrite {
            self.enter_deathrite_tokens(frame, vec![entry], outcomes)?;
        } else {
            self.finish_token_entries(vec![entry], outcomes)?;
        }
        Ok(true)
    }

    /// The opponent's pick and the controller's enter together, each under its own player.
    pub(in crate::game) fn raise_both(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let own = frame.source.controller;
        let mut entries = Vec::new();
        for (seat, card) in [
            (other_seat(own), frame.held_card.take()),
            (own, frame.chosen_card.take()),
        ] {
            let mut theirs = frame.clone();
            theirs.source.controller = seat;
            theirs.chosen_card = card;
            let places = self.chosen_card_places(&theirs, ChosenCardPlace::Source)?;
            if let Some(place) = places.first()
                && let Some(card) = theirs
                    .chosen_card
                    .and_then(|card| self.take_from_zones(&card))
            {
                entries.push(self.card_entry(frame, seat, card, *place)?);
            }
        }
        if !entries.is_empty() {
            self.finish_token_entries(entries, outcomes)?;
        }
        Ok(())
    }

    /// The minion `card` as it enters under `seat`.
    fn card_entry(
        &self,
        frame: &EffectFrame,
        seat: Seat,
        card: CardInstance,
        place: Location,
    ) -> Result<TokenEntryContinuation, GameError> {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card.card_id.0)].facts else {
            return Err(GameError::IllegalAction);
        };
        let unit = SummonPlacement {
            controller: seat,
            lance_count: facts.lance_count.unwrap_or(0),
            location: place.cell,
            occupied_cells: None,
            region: place.region,
            stealthed: facts.stealth,
            warded: Self::facts_start_warded(facts),
            card,
        }
        .into_unit();
        Ok(TokenEntryContinuation {
            seat,
            token: self.without_silenced_entry_marks(unit),
            source_instance_id: frame.source.instance_id.clone(),
            mana_paid: 0,
        })
    }

    /// Puts the chosen card somewhere outside the realm.
    pub(in crate::game) fn op_move_card(
        &mut self,
        frame: &mut EffectFrame,
        to: CardDestination,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let Some(card) = frame
            .chosen_card
            .take()
            .and_then(|id| self.take_from_zones(&id))
        else {
            return;
        };
        let zone = match self.rules.cards[usize::from(card.card_id.0)].facts {
            CardFacts::Site(_) => DeckZone::Atlas,
            _ => DeckZone::Spellbook,
        };
        outcomes.push("card-moved", || {
            json!({
                "instanceId": card.instance_id,
                "owner": card.owner,
                "sourceInstanceId": frame.source.instance_id,
                "to": to,
            })
        });
        let player = &mut self.position.players[seat_index(card.owner)];
        match (to, zone) {
            (CardDestination::Hand, DeckZone::Atlas) => player.hand_atlas.push(card),
            (CardDestination::Hand, DeckZone::Spellbook) => player.hand_spellbook.push(card),
            (CardDestination::Cemetery, _) => player.cemetery.push(card),
            (CardDestination::Banished, _) => {}
            (CardDestination::DeckTop, DeckZone::Atlas) => player.atlas.insert(0, card),
            (CardDestination::DeckTop, DeckZone::Spellbook) => player.spellbook.insert(0, card),
            (CardDestination::DeckBottom, DeckZone::Atlas) => player.atlas.push(card),
            (CardDestination::DeckBottom, DeckZone::Spellbook) => player.spellbook.push(card),
        }
    }

    /// Spells cast from a cemetery that are banished once they get there again.
    pub(in crate::game) fn banish_spent_spells(&mut self, outcomes: &mut OutcomeLog<'_>) {
        for spell in std::mem::take(&mut self.position.banished_when_spent) {
            let mut gone = false;
            for player in &mut self.position.players {
                let before = player.cemetery.len();
                player.cemetery.retain(|card| card.instance_id != spell);
                gone |= player.cemetery.len() != before;
            }
            if gone {
                outcomes.push("spell-banished", || json!({"instanceId": spell}));
            } else {
                self.position.banished_when_spent.push(spell);
            }
        }
    }
}
