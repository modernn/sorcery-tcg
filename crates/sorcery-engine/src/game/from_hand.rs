//! A minion card in hand that a minion in the realm can turn into.
//!
//! The realm object goes on, with its damage, its place, what it carries, who controls it and what
//! refers to it. It keeps its identity and takes the new card's definition and owner; the identity
//! of the card from the hand goes with the old card, which is banished. Nothing is cast or enters.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    /// Every minion, whoever has it, that the cards in `seat`'s hand could be put onto, and what that costs.
    fn hand_turns(&self, seat: Seat) -> Result<Vec<(usize, UnitTarget, u16)>, GameError> {
        let player = &self.position.players[seat_index(seat)];
        let mut turns = Vec::new();
        for (index, card) in player.hand_spellbook.iter().enumerate() {
            let CardFacts::Minion(facts) = &self.rules.cards[usize::from(card.card_id.0)].facts
            else {
                continue;
            };
            let (Some(turn), Some(cost)) = (&facts.turns_from_hand, facts.mana_cost) else {
                continue;
            };
            if !self.thresholds_met(seat, turn.thresholds) {
                continue;
            }
            for unit in &self.position.units {
                if unit.death_marked {
                    continue;
                }
                let old = self.minion_facts_of(unit);
                let mut fits = false;
                for subtype in &turn.subtypes {
                    fits = fits
                        || subtype == "Bear" && old.is_bear
                        || self.minion_has_subtype(unit, subtype)?;
                }
                // A token has no cost of its own.
                let price = cost.saturating_sub(old.mana_cost.unwrap_or(0));
                if fits && price <= u64::from(player.mana) {
                    let price = u16::try_from(price).map_err(|_| GameError::IllegalAction)?;
                    turns.push((index, Self::minion_target(unit), price));
                }
            }
        }
        Ok(turns)
    }

    fn minion_target(unit: &UnitPosition) -> UnitTarget {
        UnitTarget::Minion {
            instance_id: unit.card.instance_id.clone(),
            seat: unit.controller,
        }
    }

    fn hand_turn_descriptor(
        &self,
        seat: Seat,
        index: usize,
        target: &UnitTarget,
    ) -> ActionDescriptor {
        ActionDescriptor::ActivateProgram {
            source_instance_id: self.position.players[seat_index(seat)].hand_spellbook[index]
                .instance_id
                .clone(),
            target: Some(target.clone()),
            target_location: None,
            banished_instance_id: None,
            user_instance_id: None,
        }
    }

    pub(super) fn append_hand_turns(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) -> Result<(), GameError> {
        for (index, target, _) in self.hand_turns(seat)? {
            let descriptor = self.hand_turn_descriptor(seat, index, &target);
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("activate-program action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    pub(super) fn in_hand(&self, seat: Seat, instance_id: &IdentityHash) -> bool {
        self.position.players[seat_index(seat)]
            .hand_spellbook
            .iter()
            .any(|card| card.instance_id == *instance_id)
    }

    pub(super) fn apply_hand_turn_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let seat = action.seat;
        let (index, target, price) = self
            .hand_turns(seat)?
            .into_iter()
            .find(|(index, target, _)| {
                self.hand_turn_descriptor(seat, *index, target) == action.descriptor
            })
            .ok_or(GameError::IllegalAction)?;
        let player = &mut self.position.players[seat_index(seat)];
        player.mana -= price;
        let mut card = player.hand_spellbook.remove(index);
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *target.instance_id())
            .ok_or(GameError::IllegalAction)?;
        std::mem::swap(&mut card.instance_id, &mut unit.card.instance_id);
        std::mem::swap(&mut card.realm_entry, &mut unit.card.realm_entry);
        std::mem::swap(&mut card, &mut unit.card);
        unit.untap();
        let cell = unit.location;
        let name = |card: &CardInstance| &self.rules.cards[usize::from(card.card_id.0)].id;
        let new = unit.card.clone();
        outcomes.push("minion-turned", || {
            json!({
                "banishedInstanceId": card.instance_id,
                "cardId": name(&new),
                "cell": cell,
                "formerCardId": name(&card),
                "formerOwner": card.owner,
                "instanceId": new.instance_id,
                "manaPaid": price,
                "owner": new.owner,
                "seat": seat,
            })
        });
        self.record_flood_source(&new.instance_id);
        self.settle_carried_flood_layers();
        self.position.state_version += 1;
        self.settle_consequences(outcomes)?;
        Ok(())
    }

    /// Whether a minion in the realm keeps anything from crossing its edges.
    pub(super) fn edges_sealed(&self) -> bool {
        self.position.units.iter().any(|unit| {
            self.minion_facts_of(unit).seals_realm_edges && !self.minion_abilities_lost(unit)
        })
    }

    /// The edges this card joins for itself now.
    pub(super) fn edges_joined_by(&self, facts: &MinionFacts) -> JoinedEdges {
        if facts.joined_edges == JoinedEdges::default() || self.edges_sealed() {
            JoinedEdges::default()
        } else {
            facts.joined_edges
        }
    }
}

/// What a large minion across a joined edge does when the edge closes, or one that turns into a
/// small minion, is not settled.
pub(super) fn ensure_large_minions_supported(cards: &[CardDefinition]) -> Result<(), GameError> {
    let minions = || {
        cards.iter().filter_map(|card| match &card.facts {
            CardFacts::Minion(facts) => Some((card, facts)),
            _ => None,
        })
    };
    let seals = minions().any(|(_, facts)| facts.seals_realm_edges);
    for (card, facts) in minions() {
        let large = facts.occupies_square_area_two || facts.occupies_outer_squares;
        let refused = large
            && (seals && facts.joined_edges != JoinedEdges::default()
                || minions().any(|(_, other)| {
                    other.turns_from_hand.as_ref().is_some_and(|turn| {
                        turn.subtypes.iter().any(|subtype| {
                            subtype == "Bear" && facts.is_bear
                                || Game::facts_subtype_membership(facts, subtype, true)
                                    .unwrap_or(true)
                        })
                    })
                }));
        if refused {
            return Err(GameError::UnsupportedMechanic(format!(
                "{} beside a card that closes the realm's edges or that it could turn into",
                card.id
            )));
        }
    }
    Ok(())
}
