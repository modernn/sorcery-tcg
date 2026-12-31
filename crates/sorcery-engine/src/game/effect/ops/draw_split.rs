//! Several cards from either deck: how many come from each is said before the first is seen.
//!
//! The rules do not say who orders a mixed split, or when. Provisionally the player picks the
//! deck of each card in turn. A deck may be named beyond what it holds: only the draw loses.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::action::{ActionDescriptor, DeckZone};
use crate::game::choices::AbilityChoiceSpec;
use crate::game::{EngineRandomDraw, IdentityHash, IssuedAction, Phase, Seat, json};

impl EffectFrame {
    pub(in crate::game) const fn has_draw_split(&self) -> bool {
        self.draw_split.is_some()
    }

    /// Counts one drawn card, and leaves the operation open for the rest of its split.
    pub(in crate::game) fn take_from_draw_split(
        &mut self,
        zone: DeckZone,
    ) -> Result<(), GameError> {
        let Some((sites, spells)) = &mut self.draw_split else {
            return Ok(());
        };
        let left = match zone {
            DeckZone::Atlas => sites,
            DeckZone::Spellbook => spells,
        };
        *left = left.checked_sub(1).ok_or(GameError::IllegalAction)?;
        self.cursor -= 1;
        Ok(())
    }
}

impl Game {
    /// The deck and number of cards of a split that has only one deck left, which it closes.
    pub(in crate::game) fn single_deck_left(frame: &mut EffectFrame) -> Option<(DeckZone, u8)> {
        let last = match frame.draw_split? {
            (0, spells) => (DeckZone::Spellbook, spells),
            (sites, 0) => (DeckZone::Atlas, sites),
            _ => return None,
        };
        frame.draw_split = None;
        Some(last)
    }

    pub(in crate::game) fn append_draw_split_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        frame: &EffectFrame,
        count: u8,
    ) {
        for sites in 0..=count {
            let descriptor = ActionDescriptor::ChooseAbilityDrawSplit {
                sites,
                source_instance_id: frame.source.instance_id.clone(),
                spells: count - sites,
            };
            let label = descriptor
                .state_independent_label()
                .expect("draw split label");
            self.push_action(actions, descriptor, label);
        }
    }

    pub(in crate::game) fn apply_ability_draw_split_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        (sites, spells): (u8, u8),
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .ok_or(GameError::IllegalAction)?;
        if self.position.phase != Phase::AbilityChoice
            || seat != pending.frame.source.controller
            || *source != pending.frame.source.instance_id
            || !matches!(pending.spec, AbilityChoiceSpec::DrawSplit(count)
                if sites.checked_add(spells) == Some(count))
        {
            return Err(GameError::IllegalAction);
        }
        pending.frame.draw_split = Some((sites, spells));
        pending.frame.cursor -= 1;
        outcomes.push(
            "ability-draw-split-committed",
            || json!({"seat": seat, "sites": sites, "sourceInstanceId": source, "spells": spells}),
        );
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }
}
