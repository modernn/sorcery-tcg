//! A yes or no, asked while a program resolves.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::ability::Effect;
use crate::game::choices::{AbilityChoiceSpec, PendingAbilityChoice};
use crate::game::{EngineRandomDraw, IdentityHash, IssuedAction, Phase, Seat, json};

impl Game {
    /// Asks the controller whether the guarded operations happen. When none of them could do
    /// anything there is nothing to ask, and the program goes on past them.
    pub(in crate::game) fn begin_may_choice(
        &mut self,
        mut frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if !self.may_has_effect(&frame)? {
            self.decline_may(&mut frame)?;
            return self.run_effect_frame(frame, outcomes);
        }
        let controller = frame.source.controller;
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec: AbilityChoiceSpec::May,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
        Ok(())
    }

    /// How many operations follow the `may` that the frame has just read.
    fn may_guards(&self, frame: &EffectFrame) -> Result<usize, GameError> {
        let program = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?;
        match frame
            .cursor
            .checked_sub(1)
            .and_then(|index| program.effects.get(index))
        {
            Some(Effect::May { then }) => Ok(usize::from(*then)),
            _ => Err(GameError::IllegalAction),
        }
    }

    /// Whether any guarded operation could still do something. Only a strike says so precisely;
    /// any other operation counts as possible.
    pub(in crate::game) fn may_has_effect(&self, frame: &EffectFrame) -> Result<bool, GameError> {
        let guarded = self.may_guards(frame)?;
        let program = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?;
        for effect in &program.effects[frame.cursor..frame.cursor + guarded] {
            let possible = match effect {
                Effect::Strike {
                    striker,
                    recipients,
                } => self.program_strike(frame, *striker, *recipients)?.is_some(),
                _ => true,
            };
            if possible {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::game) fn decline_may(&self, frame: &mut EffectFrame) -> Result<(), GameError> {
        frame.cursor += self.may_guards(frame)?;
        Ok(())
    }

    pub(in crate::game) fn append_may_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        frame: &EffectFrame,
    ) {
        for accept in [false, true] {
            let descriptor = crate::action::ActionDescriptor::ChooseAbilityMay {
                accept,
                source_instance_id: frame.source.instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .expect("may choice label");
            self.push_action(actions, descriptor, label);
        }
    }

    pub(in crate::game) fn apply_ability_may_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        accept: bool,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.phase != Phase::AbilityChoice
            || !self
                .position
                .pending_ability_choice
                .as_ref()
                .is_some_and(|pending| {
                    pending.spec == AbilityChoiceSpec::May
                        && seat == pending.frame.source.controller
                        && *source == pending.frame.source.instance_id
                })
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending may choice");
        if !accept {
            self.decline_may(&mut pending.frame)?;
        }
        outcomes.push(
            "ability-may-choice-committed",
            || json!({"accept": accept, "seat": seat, "sourceInstanceId": source}),
        );
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }
}
