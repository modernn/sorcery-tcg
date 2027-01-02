//! What makes one player's next spell cheaper, or paid in another way, for a turn.

use super::effect::RealmReference;
use super::{
    CardFacts, CardId, Cell, Game, GameError, IdentityHash, MinionFacts, OutcomeLog, Region, Seat,
    json, seat_index,
};
use crate::ability::StaticSpecial;

/// What holds for one player during one turn.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct SpellDeals {
    turn: u64,
    /// The first Knight of the turn was cast.
    knight_cast: bool,
    /// The next spell is paid with life.
    life_for_mana: bool,
    /// Each makes the next Dragon cast to where it is free.
    dragon_hosts: Vec<RealmReference>,
}

impl SpellDeals {
    pub(super) fn value(&self) -> serde_json::Value {
        json!({"dragonHosts": self.dragon_hosts.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "knightCast": self.knight_cast, "lifeForMana": self.life_for_mana, "turn": self.turn})
    }
}

/// A Knight, or a minion with Sir or Dame in its name.
fn is_knightly(minion: &MinionFacts) -> bool {
    minion
        .subtypes
        .iter()
        .flatten()
        .any(|subtype| subtype == "Knight")
        || minion
            .name_words
            .iter()
            .any(|word| matches!(word.as_str(), "Knight" | "Knights" | "Sir" | "Dame"))
}

impl Game {
    fn deals_now(&self, seat: Seat) -> Option<&SpellDeals> {
        Some(&self.position.moments.deals[seat_index(seat)])
            .filter(|deals| deals.turn == self.position.turn_number)
    }

    fn deals_to_change(&mut self, seat: Seat) -> &mut SpellDeals {
        let turn = self.position.turn_number;
        let deals = &mut self.position.moments.deals[seat_index(seat)];
        if deals.turn != turn {
            *deals = SpellDeals {
                turn,
                ..SpellDeals::default()
            };
        }
        deals
    }

    pub(super) fn life_pays_next_spell(&mut self, seat: Seat) {
        self.deals_to_change(seat).life_for_mana = true;
    }

    pub(super) fn host_next_dragon(&mut self, seat: Seat, host: RealmReference) {
        self.deals_to_change(seat).dragon_hosts.push(host);
    }

    /// What the player can spend on a spell now.
    pub(super) fn spell_funds(&self, seat: Seat) -> u64 {
        let player = &self.position.players[seat_index(seat)];
        if self
            .deals_now(seat)
            .is_some_and(|deals| deals.life_for_mana)
        {
            player.avatar.life.into()
        } else {
            player.mana.into()
        }
    }

    pub(super) fn knight_is_cheaper(&self, seat: Seat, minion: &MinionFacts) -> bool {
        self.rules.suppressors.specials
            && self.position.active_seat == seat
            && is_knightly(minion)
            && !self.deals_now(seat).is_some_and(|deals| deals.knight_cast)
            && self
                .static_special(StaticSpecial::FirstKnightCheaper)
                .iter()
                .any(|source| source.controller == seat)
    }

    /// The place among the hosts of the one that makes this Dragon free.
    fn dragon_host(&self, seat: Seat, minion: &MinionFacts, to: Option<Cell>) -> Option<usize> {
        let to = to?;
        let dragon = minion
            .subtypes
            .iter()
            .flatten()
            .any(|subtype| subtype == "Dragon");
        self.deals_now(seat)
            .filter(|_| dragon)?
            .dragon_hosts
            .iter()
            .position(|host| {
                self.realm_reference_exists(host)
                    && self.referenced_geometry(host).is_ok_and(|(region, cells)| {
                        region == Region::Surface && cells.contains(&to)
                    })
            })
    }

    pub(super) fn dragon_is_free(
        &self,
        seat: Seat,
        minion: &MinionFacts,
        to: Option<Cell>,
    ) -> bool {
        self.dragon_host(seat, minion, to).is_some()
    }

    /// Takes the price of a spell, and ends what was good for that one spell only. Returns the
    /// mana that was paid.
    pub(super) fn pay_for_spell(
        &mut self,
        seat: Seat,
        cost: u64,
        (card, instance_id): (CardId, &IdentityHash),
        to: Option<Cell>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<u16, GameError> {
        let amount = u16::try_from(cost).map_err(|_| GameError::IllegalAction)?;
        let host = match &self.rules.cards[usize::from(card.0)].facts {
            CardFacts::Minion(facts) => {
                Some((is_knightly(facts), self.dragon_host(seat, facts, to)))
            }
            _ => None,
        };
        let with_life = self
            .deals_now(seat)
            .is_some_and(|deals| deals.life_for_mana);
        if with_life {
            self.deals_to_change(seat).life_for_mana = false;
            let amount = u8::try_from(amount).map_err(|_| GameError::IllegalAction)?;
            if amount > 0 {
                self.pay_avatar_life(seat, amount, instance_id, outcomes)?;
            }
        } else {
            let player = &mut self.position.players[seat_index(seat)];
            player.mana = player
                .mana
                .checked_sub(amount)
                .ok_or(GameError::IllegalAction)?;
        }
        if let Some((knightly, host)) = host {
            if knightly && self.rules.suppressors.specials {
                self.deals_to_change(seat).knight_cast = true;
            }
            if let Some(host) = host {
                self.deals_to_change(seat).dragon_hosts.remove(host);
            }
        }
        Ok(if with_life { 0 } else { amount })
    }
}
