//! Two units that fight because a card says so, and cards that turn into others.
//!
//! What transforms stays the same object: marks, damage, artifacts and its controller are kept,
//! nothing enters or leaves, and the original card is banished (Codex, Transform).

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet};
use super::pull::unit_target;
use crate::ability::Special;
use crate::board::Cell;
use crate::game::{
    CardFacts, CardId, CardSource, CombatTarget, FightOrigin, PendingCombat, UnitKind, invalid,
    json,
};

impl Game {
    pub(super) fn fight_or_transform(
        &mut self,
        frame: &mut EffectFrame,
        what: Special,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if what == Special::FightHeld {
            return self.fight_held(frame, outcomes);
        }
        let Some(cell) = self.chosen_unit_site(frame)? else {
            return Ok(());
        };
        if what == Special::WardChosenSite {
            let site = self.position.sites[cell.index()]
                .as_ref()
                .ok_or(GameError::IllegalAction)?
                .card
                .instance_id
                .clone();
            return self.apply_grant_ward_site(cell, &site, &frame.source.instance_id, outcomes);
        }
        self.transform_site_at(frame, cell, outcomes)
    }

    fn chosen_unit_site(&self, frame: &EffectFrame) -> Result<Option<Cell>, GameError> {
        let Some((id, kind, seat)) = self.chosen_unit(frame)? else {
            return Ok(None);
        };
        let &[cell] = self.unit_target_occupied_cells(&unit_target(id, kind, seat))? else {
            return Err(GameError::UnsupportedMechanic(
                "the site of a large unit is unresolved".to_owned(),
            ));
        };
        Ok(self.position.sites[cell.index()].is_some().then_some(cell))
    }

    fn fight_held(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some((one, one_kind, one_seat)) = frame.held_unit.take().and_then(|held| {
            self.referenced_unit(&held)
                .map(|(kind, seat)| (held.instance_id().clone(), kind, seat))
        }) else {
            return Ok(());
        };
        let Some((other, other_kind, other_seat)) =
            self.effect_recipients(frame, UnitSet::Chosen)?.pop()
        else {
            return Ok(());
        };
        if self.unit_shielded_from(frame.card_id, one_kind, one_seat, &one) {
            return Ok(());
        }
        let fighter = unit_target(one.clone(), one_kind, one_seat);
        let opponent = unit_target(other.clone(), other_kind, other_seat);
        let region = self.unit_target_region(&fighter)?;
        let cell = self.unit_target_occupied_cells(&fighter)?[0];
        self.position.pending_combat = Some(PendingCombat {
            allocations: Vec::new(),
            attacker_instance_id: one,
            attacker_kind: one_kind,
            attacking_seat: one_seat,
            cell,
            combatants: vec![opponent.clone()],
            defenders: Vec::new(),
            origin: FightOrigin::Effect,
            original_target: Some(match other_kind {
                UnitKind::Avatar => CombatTarget::Avatar {
                    instance_id: other,
                    seat: other_seat,
                },
                UnitKind::Minion => CombatTarget::Minion {
                    instance_id: other,
                    seat: other_seat,
                },
            }),
            region,
            struck_first: Vec::new(),
            target_removed: false,
        });
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        self.begin_fight(vec![opponent], outcomes)
    }

    /// The target minion, or the one chosen, is this token from now on.
    pub(in crate::game) fn turn_target_into(
        &mut self,
        frame: &mut EffectFrame,
        token: &str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let set = if frame.chosen.is_some() {
            UnitSet::Chosen
        } else {
            UnitSet::Target
        };
        let Some((id, UnitKind::Minion, _)) = self.effect_recipients(frame, set)?.pop() else {
            return Ok(());
        };
        let form = self
            .rules
            .cards
            .iter()
            .position(|card| card.id == token)
            .ok_or_else(|| invalid("the token is missing"))?;
        let form = CardId(u16::try_from(form).map_err(|_| GameError::IllegalAction)?);
        let index = self
            .position
            .units
            .iter()
            .position(|unit| unit.card.instance_id == id)
            .ok_or(GameError::IllegalAction)?;
        let unit = &self.position.units[index];
        if self.minion_is_unchangeable(unit) {
            return Ok(());
        }
        if unit.occupied_cells.is_some() || unit.rings_realm {
            return Err(GameError::UnsupportedMechanic(
                "a large minion that turns into a small one is unresolved".to_owned(),
            ));
        }
        let unit = &mut self.position.units[index];
        let before = std::mem::replace(&mut unit.card.card_id, form);
        unit.card.source = CardSource::Token;
        outcomes.push("minion-transformed", || {
            json!({"cardId": self.rules.cards[usize::from(before.0)].id, "formCardId": token,
                "instanceId": id, "sourceInstanceId": frame.source.instance_id})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    fn transform_site_at(
        &mut self,
        frame: &mut EffectFrame,
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.site_is_fixed(cell) || self.site_is_kept(cell) {
            return Ok(());
        }
        let Some(form) = frame
            .chosen_card
            .take()
            .and_then(|card| self.take_from_zones(&card))
        else {
            return Ok(());
        };
        if !matches!(
            self.rules.cards[usize::from(form.card_id.0)].facts,
            CardFacts::Site(_)
        ) {
            return Err(GameError::IllegalAction);
        }
        let site = self.position.sites[cell.index()]
            .as_mut()
            .ok_or(GameError::IllegalAction)?;
        let before = std::mem::replace(&mut site.card.card_id, form.card_id);
        // The card lying there is the other one now, and it goes back to whoever owns it.
        site.card.owner = form.owner;
        let (id, seat) = (site.card.instance_id.clone(), site.controller);
        outcomes.push("site-transformed", || {
            json!({"cardId": self.rules.cards[usize::from(before.0)].id, "cell": cell,
                "formCardId": self.rules.cards[usize::from(form.card_id.0)].id,
                "instanceId": id, "seat": seat})
        });
        self.settle_overlay_layers(&[cell]);
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }
}
