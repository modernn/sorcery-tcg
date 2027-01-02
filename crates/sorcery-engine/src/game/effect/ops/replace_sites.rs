//! Replacing the sites of a column one after another with the top of their controllers' atlases.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::board::Cell;
use crate::game::{PendingField, Phase, ResolutionContinuation, Seat, seat_index};
use serde_json::json;

impl Game {
    /// The caster's column, from its controller's own back row forward.
    pub(in crate::game) fn column_forward(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Cell>, GameError> {
        let (_, cells) = self.effect_anchor(&frame.source)?;
        let file = cells[0].file_index();
        if cells.iter().any(|cell| cell.file_index() != file) {
            return Err(GameError::UnsupportedMechanic(
                "the column of a caster that stands in two is unresolved".to_owned(),
            ));
        }
        let mut column: Vec<_> = Cell::ALL
            .into_iter()
            .filter(|cell| cell.file_index() == file)
            .collect();
        column.sort_unstable_by_key(|cell| cell.rank_index());
        if frame.source.controller == Seat::North {
            column.reverse();
        }
        Ok(column)
    }

    /// Banishes the site at `cell` and plays the top of its controller's atlas there. Rubble, the
    /// void and a site whose controller has no more sites to play are left as they are.
    pub(in crate::game) fn replace_site(
        &mut self,
        frame: &EffectFrame,
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(site) = self.position.sites[cell.index()].clone().filter(|site| {
            !self.site_stays_put(cell)
                && !self.position.players[seat_index(site.controller)]
                    .atlas
                    .is_empty()
        }) else {
            return Ok(());
        };
        let (seat, source) = (site.controller, &frame.source.instance_id);
        let banished = site.card.instance_id.clone();
        let (_, rubble) = self.destroy_sites_into_rubble(vec![(cell, site)], source)?;
        outcomes.push(
            "site-banished",
            || json!({"cell": cell, "instanceId": banished, "seat": seat, "sourceInstanceId": source}),
        );
        let [(_, placeholder)] = &rubble[..] else {
            return Err(GameError::IllegalAction);
        };
        // No Rubble is ever there: the new site takes the place at once.
        let version = self.position.state_version;
        self.play_top_site(seat, cell, placeholder, version, false, outcomes)
    }

    fn genesis_answer_waits(&self) -> Option<Seat> {
        let position = &self.position;
        if let PendingField::Pending(pending) = &position.pending_genesis_token {
            Some(pending.seat)
        } else if let PendingField::Pending(pending) = &position.pending_genesis_spell {
            Some(pending.seat)
        } else if let PendingField::Pending(pending) = &position.pending_genesis_spell_order {
            Some(pending.seat)
        } else {
            None
        }
    }

    /// Goes on with the program once the new site's Genesis is done, its questions included.
    pub(in crate::game) fn continue_after_site(
        &mut self,
        frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let next = ResolutionContinuation::Effect(Box::new(frame));
        let Some(seat) = self
            .genesis_answer_waits()
            .filter(|_| self.position.terminal.is_none())
        else {
            // The site may have been the opponent's; whoever's turn it is goes on, also once
            // whatever the site started has its answer.
            let active = self.position.active_seat;
            let mut waits = self.position.pending_damage_order.is_some();
            if let Some(pending) = &mut self.position.pending_deathrites {
                pending.return_decision_seat = active;
                waits = true;
            }
            if let Some(pending) = &mut self.position.pending_trigger_order {
                pending.return_decision_seat = active;
                waits = true;
            }
            if let Some(pending) = &mut self.position.pending_ability_choice {
                pending.return_decision_seat = active;
                waits = true;
            }
            if !waits {
                self.position.decision_seat = active;
            }
            return self.continue_resolution(next, outcomes);
        };
        if self.position.pending_deathrites.is_some()
            || self.position.pending_trigger_order.is_some()
            || self.position.pending_ability_choice.is_some()
            || self.position.pending_damage_order.is_some()
        {
            return Err(GameError::UnsupportedMechanic(
                "a played site that asks twice during a program is unresolved".to_owned(),
            ));
        }
        self.position.decision_seat = seat;
        self.position.after_genesis_answer = Some(Box::new(next));
        Ok(())
    }

    /// Resumes what waited for the answer a played site asked for.
    pub(in crate::game) fn resume_after_genesis_answer(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.after_genesis_answer.is_none() || self.genesis_answer_waits().is_some() {
            return Ok(());
        }
        let next = *self
            .position
            .after_genesis_answer
            .take()
            .ok_or(GameError::IllegalAction)?;
        self.position.decision_seat = self.position.active_seat;
        if self.position.terminal.is_none() {
            self.position.phase = Phase::Main;
        }
        self.continue_resolution(next, outcomes)
    }
}
