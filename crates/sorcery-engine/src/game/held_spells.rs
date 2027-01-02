//! A spell a minion drew for itself: it waits outside the hand and only that minion may cast it.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use effect::{EffectFrame, RealmReference};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HeldSpell {
    pub(super) card: CardInstance,
    /// The exact minion in the realm that may cast it.
    pub(super) holder: RealmReference,
    /// Taken from the other player's hand, which gets it back.
    pub(super) stolen: bool,
}

/// The card and the caster of a cast. A chained Magic stays in the hand while its targets are
/// picked, so it is not offered from anywhere else.
pub(super) fn cast_parts(descriptor: &ActionDescriptor) -> Option<(&IdentityHash, &IdentityHash)> {
    match descriptor {
        ActionDescriptor::SummonMinion {
            card_instance_id,
            caster_instance_id,
            ..
        }
        | ActionDescriptor::CastAura {
            card_instance_id,
            caster_instance_id,
            ..
        }
        | ActionDescriptor::CastArtifact {
            card_instance_id,
            caster_instance_id,
            ..
        }
        | ActionDescriptor::CastMagic {
            card_instance_id,
            caster_instance_id,
            ..
        } => Some((card_instance_id, caster_instance_id)),
        _ => None,
    }
}

impl Game {
    /// The source draws its controller's top spell for itself.
    pub(in crate::game) fn op_draw_held_spell(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let holder = frame.source.realm.clone().ok_or(GameError::IllegalAction)?;
        if !self.realm_reference_exists(&holder) {
            return Ok(());
        }
        let seat = frame.source.controller;
        let deck = &mut self.position.players[seat_index(seat)].spellbook;
        if deck.is_empty() {
            self.finish_deck_empty(seat, outcomes);
            return Ok(());
        }
        let card = deck.remove(0);
        self.position.held_spells.push(HeldSpell {
            card,
            holder,
            stolen: false,
        });
        self.note_draw(seat);
        outcomes.push("spell-drawn", || {
            json!({
                "heldBySource": true,
                "seat": seat,
                "sourceInstanceId": frame.source.instance_id,
            })
        });
        Ok(())
    }

    /// The held spells whose minion `seat` controls now.
    pub(super) fn held_spells_of(&self, seat: Seat) -> impl Iterator<Item = &HeldSpell> {
        self.position.held_spells.iter().filter(move |held| {
            self.position
                .units
                .iter()
                .any(|unit| unit.controller == seat && held.holder.matches(&unit.card))
        })
    }

    /// Each held spell is offered as if it were in the hand, and only from its own minion.
    pub(super) fn append_held_spell_casts(
        &self,
        seat: Seat,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        for card in &self.position.players[seat_index(seat)].cemetery {
            if !self.castable_from_cemetery(card) {
                continue;
            }
            let mut projected = self.clone();
            projected.take_from_zones(&card.instance_id);
            projected.position.players[seat_index(seat)]
                .hand_spellbook
                .push(card.clone());
            let mut offered = Vec::new();
            projected.append_main_actions(&mut offered)?;
            actions.extend(offered.into_iter().filter(|action| {
                cast_parts(&action.descriptor).is_some_and(|(spell, _)| *spell == card.instance_id)
            }));
        }
        let held: Vec<_> = self.held_spells_of(seat).cloned().collect();
        for HeldSpell { card, holder, .. } in held {
            let mut projected = self.clone();
            projected.position.held_spells.clear();
            projected.position.players[seat_index(seat)]
                .hand_spellbook
                .push(card.clone());
            let mut offered = Vec::new();
            projected.append_main_actions(&mut offered)?;
            actions.extend(offered.into_iter().filter(|action| {
                cast_parts(&action.descriptor).is_some_and(|(spell, caster)| {
                    *spell == card.instance_id && caster == holder.instance_id()
                })
            }));
        }
        Ok(())
    }

    fn castable_from_cemetery(&self, card: &CardInstance) -> bool {
        match &self.rules.cards[usize::from(card.card_id.0)].facts {
            CardFacts::Minion(facts) => facts.cast_from_cemetery,
            CardFacts::Magic(facts) => facts.cast_from_cemetery_then_banished,
            _ => false,
        }
    }

    /// Hands a card its player casts from their own cemetery to that cast.
    pub(super) fn take_cemetery_spell(
        &mut self,
        action: &IssuedAction,
    ) -> Result<Option<IdentityHash>, GameError> {
        let Some((spell, _)) = cast_parts(&action.descriptor) else {
            return Ok(None);
        };
        let player = &self.position.players[seat_index(action.seat)];
        let Some(card) = player
            .cemetery
            .iter()
            .find(|card| card.instance_id == *spell)
        else {
            return Ok(None);
        };
        // Other abilities bring cards in from there by themselves.
        if self.position.phase != Phase::Main || !self.castable_from_cemetery(card) {
            return Ok(None);
        }
        let magic = matches!(
            self.rules.cards[usize::from(card.card_id.0)].facts,
            CardFacts::Magic(_)
        );
        let card = self
            .take_from_zones(spell)
            .ok_or(GameError::IllegalAction)?;
        self.position.players[seat_index(action.seat)]
            .hand_spellbook
            .push(card);
        if magic {
            self.position.banished_when_spent.push(spell.clone());
        }
        Ok(Some(spell.clone()))
    }

    /// Hands a held spell to the cast that is about to use it. Returns its identity.
    pub(super) fn take_held_spell(
        &mut self,
        action: &IssuedAction,
    ) -> Result<Option<IdentityHash>, GameError> {
        let Some((spell, caster)) = cast_parts(&action.descriptor) else {
            return Ok(None);
        };
        let Some(index) = self
            .position
            .held_spells
            .iter()
            .position(|held| held.card.instance_id == *spell)
        else {
            return Ok(None);
        };
        let held = self.position.held_spells.remove(index);
        if held.holder.instance_id() != caster || !self.realm_reference_exists(&held.holder) {
            return Err(GameError::IllegalAction);
        }
        self.position.players[seat_index(action.seat)]
            .hand_spellbook
            .push(held.card);
        Ok(Some(spell.clone()))
    }

    /// A spell whose minion has left the realm goes to its owner's cemetery.
    pub(super) fn bury_abandoned_spells(&mut self, outcomes: &mut OutcomeLog<'_>) {
        if self.position.held_spells.is_empty() {
            return;
        }
        for held in std::mem::take(&mut self.position.held_spells) {
            if self.realm_reference_exists(&held.holder) {
                self.position.held_spells.push(held);
                continue;
            }
            let (instance_id, owner) = (held.card.instance_id.clone(), held.card.owner);
            let player = &mut self.position.players[seat_index(owner)];
            let kind = if held.stolen {
                player.hand_spellbook.push(held.card);
                "stolen-spell-returned"
            } else {
                player.cemetery.push(held.card);
                "held-spell-buried"
            };
            outcomes.push(kind, || {
                json!({
                    "instanceId": instance_id,
                    "owner": owner,
                    "sourceInstanceId": held.holder.instance_id(),
                })
            });
        }
    }
}
