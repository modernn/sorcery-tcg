//! Using a Trap that already lies face up once more, when a site that enters allows it.

use super::effect::EffectFrame;
use super::{
    ActionDescriptor, Cell, Game, GameError, IdentityHash, IssuedAction, Phase, Seat, Value, json,
};

/// An open offer, answered before the player does anything else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TrapReuse {
    seat: Seat,
    source: IdentityHash,
    /// The sprung Traps it reaches, by the square they are on.
    traps: Vec<(Cell, IdentityHash)>,
    /// How much less mana the ability costs.
    discount: u8,
}

impl TrapReuse {
    pub(super) fn value(&self) -> Value {
        json!({
            "discount": self.discount,
            "seat": self.seat,
            "sourceInstanceId": self.source,
            "trapInstanceIds": self.traps.iter().map(|(_, trap)| trap).collect::<Vec<_>>(),
        })
    }
}

impl Game {
    /// The square of a Trap the open offer lets `seat` use, and what that saves.
    pub(super) fn reused_trap(&self, seat: Seat, trap: &IdentityHash) -> Option<(Cell, u8)> {
        let offer = self
            .position
            .trap_reuse
            .as_ref()
            .filter(|offer| offer.seat == seat)?;
        offer
            .traps
            .iter()
            .find(|(_, instance_id)| instance_id == trap)
            .map(|(cell, _)| (*cell, offer.discount))
    }

    /// Lets the controller use one sprung Trap beside the source again, whoever has it.
    pub(super) fn op_reuse_trap(
        &mut self,
        frame: &EffectFrame,
        discount: u8,
    ) -> Result<(), GameError> {
        let seat = frame.source.controller;
        if self.position.trap_reuse.is_some()
            || self.position.collection_cast.is_some()
            || self.position.active_seat != seat
        {
            return Err(GameError::UnsupportedMechanic(
                "using a Trap again on the opponent's turn or beside another offer".to_owned(),
            ));
        }
        let (_, anchor) = self.effect_anchor(&frame.source)?;
        let mut traps = Vec::new();
        for cell in anchor
            .iter()
            .flat_map(|cell| cell.bordering(crate::board::JoinedEdges::default()))
        {
            if let Some(site) = &self.position.sites[cell.index()]
                && self
                    .position
                    .sprung_traps
                    .iter()
                    .any(|sprung| sprung.matches(&site.card))
            {
                traps.push((cell, site.card.instance_id.clone()));
            }
        }
        if !traps.is_empty() {
            self.position.trap_reuse = Some(TrapReuse {
                seat,
                source: frame.source.instance_id.clone(),
                traps,
                discount,
            });
        }
        Ok(())
    }

    fn trap_reuse_descriptors(&self, offer: &TrapReuse) -> Vec<ActionDescriptor> {
        offer
            .traps
            .iter()
            .filter_map(|(cell, trap)| {
                let site = self.position.sites[cell.index()]
                    .as_ref()
                    .filter(|site| site.card.instance_id == *trap)?;
                Some(self.site_program_descriptors(offer.seat, cell, site))
            })
            .flatten()
            .collect()
    }

    /// Offers the open choice and nothing else. Returns whether one is open.
    pub(super) fn append_trap_reuse_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<bool, GameError> {
        let Some(offer) = &self.position.trap_reuse else {
            return Ok(false);
        };
        let refusal = ActionDescriptor::ChooseAbilityMay {
            accept: false,
            source_instance_id: offer.source.clone(),
        };
        for descriptor in self
            .trap_reuse_descriptors(offer)
            .into_iter()
            .chain([refusal])
        {
            let label = descriptor
                .state_independent_label()
                .ok_or(GameError::IllegalAction)?;
            self.push_action(actions, descriptor, label);
        }
        Ok(true)
    }

    /// Takes the answer to an open offer. Returns whether it was a refusal, which needs nothing
    /// more; the Trap's ability closes the offer itself.
    pub(super) fn answer_trap_reuse(&mut self, action: &IssuedAction) -> Result<bool, GameError> {
        let Some(offer) = &self.position.trap_reuse else {
            return Ok(false);
        };
        if self.position.phase != Phase::Main {
            return Ok(false);
        }
        if action.seat != self.acting_controller()
            || action.state_version != self.position.state_version
        {
            return Err(GameError::IllegalAction);
        }
        if let ActionDescriptor::ChooseAbilityMay {
            accept: false,
            source_instance_id,
        } = &action.descriptor
            && *source_instance_id == offer.source
        {
            self.position.trap_reuse = None;
            self.position.state_version += 1;
            return Ok(true);
        }
        if self
            .trap_reuse_descriptors(offer)
            .contains(&action.descriptor)
        {
            Ok(false)
        } else {
            Err(GameError::IllegalAction)
        }
    }

    /// Withdraws an offer that nothing can come of, once the site has settled.
    pub(super) fn settle_trap_reuse(&mut self) -> Result<(), GameError> {
        let Some(offer) = &self.position.trap_reuse else {
            return Ok(());
        };
        if self.position.phase != Phase::Main {
            return Ok(());
        }
        if self.position.active_seat != offer.seat || self.position.decision_seat != offer.seat {
            return Err(GameError::UnsupportedMechanic(
                "using a Trap again after the turn".to_owned(),
            ));
        }
        if self.trap_reuse_descriptors(offer).is_empty() {
            self.position.trap_reuse = None;
        }
        Ok(())
    }
}
