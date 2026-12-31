//! Returning minions to their owners' hands.

use super::super::{Game, GameError, OutcomeLog};
use crate::game::{CardSource, IdentityHash, Location, Seat, UnitKind, json, seat_index};

impl Game {
    /// Returns every recipient. The caller settles what follows.
    pub(in crate::game) fn op_return_to_hand(
        &mut self,
        recipients: &[(IdentityHash, UnitKind, Seat)],
        source: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        for (instance_id, _, _) in recipients {
            let index = self
                .position
                .units
                .iter()
                .position(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            self.return_minion_to_hand(index, source, outcomes)?;
        }
        self.revert_source_bound_controls(outcomes)
    }

    /// Takes one minion out of the realm into its owner's hand. A token is banished.
    pub(in crate::game) fn return_minion_to_hand(
        &mut self,
        index: usize,
        source: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.units[index].death_marked {
            return Err(GameError::UnsupportedMechanic(
                "return would move a death-marked minion".to_owned(),
            ));
        }
        self.refuse_form_return(&self.position.units[index].card)?;
        let unit = self.position.units.remove(index);
        let instance_id = &unit.card.instance_id.clone();
        let card_id = self.rules.cards[usize::from(unit.card.card_id.0)]
            .id
            .clone();
        let owner = unit.card.owner;
        let token = unit.card.source == CardSource::Token;
        let fell_at = Location {
            cell: unit.location,
            region: unit.region,
        };
        let controller = unit.controller;
        self.release_carried_artifacts(
            UnitKind::Minion,
            controller,
            instance_id,
            fell_at,
            outcomes,
        );
        if token {
            outcomes.push("minion-banished", || {
                json!({
                    "cardId": card_id,
                    "instanceId": instance_id,
                    "owner": owner,
                })
            });
        } else {
            self.position.players[seat_index(owner)]
                .hand_spellbook
                .push(unit.card);
            outcomes.push("minion-returned-to-hand", || {
                json!({
                    "cardId": card_id,
                    "instanceId": instance_id,
                    "owner": owner,
                    "seat": owner,
                    "sourceInstanceId": source,
                })
            });
        }
        Ok(())
    }
}
