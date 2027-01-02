//! Abilities a card gives to units near it: "its bearer may tap to ...".
//!
//! The unit uses the ability as its own: it taps, it deals the damage, and its controller makes
//! every choice. The card that lends it is kept as the frame's actor.

use super::effect::{AbilityEntry, EffectFrame, RealmReference};
use super::{
    ActionDescriptor, CardFacts, CardId, Cell, DeckZone, Game, GameError, IdentityHash,
    IssuedAction, OutcomeLog, Region, Seat, UnitTarget, invalid, json, seat_index,
};
use crate::ability::{DeckEnd, LentAbility, LentTo};

/// A card that lends, and where it is.
struct Lender<'a> {
    ability: &'a LentAbility,
    card: CardId,
    reference: RealmReference,
    controller: Seat,
    region: Region,
    cells: Vec<Cell>,
    bearer: Option<&'a IdentityHash>,
}

/// A unit that could use it.
struct Borrower<'a> {
    target: UnitTarget,
    region: Region,
    cells: &'a [Cell],
}

impl Game {
    fn lenders(&self) -> Vec<Lender<'_>> {
        if !self.rules.has_lent_abilities {
            return Vec::new();
        }
        let position = &self.position;
        let lent = |card: CardId| self.rules.cards[usize::from(card.0)].facts.lent();
        let mut found = Vec::new();
        for unit in &position.units {
            if let Some(ability) = lent(unit.card.card_id)
                && !unit.death_marked
                && !self.minion_abilities_lost(unit)
            {
                found.push(Lender {
                    ability,
                    card: unit.card.card_id,
                    reference: RealmReference::from_card(&unit.card),
                    controller: unit.controller,
                    region: unit.region,
                    cells: Self::unit_occupied_cells(unit).to_vec(),
                    bearer: None,
                });
            }
        }
        for artifact in &position.artifacts {
            if let Some(ability) = lent(artifact.card.card_id)
                && self.artifact_source_active(artifact)
                && let Ok(place) = self.artifact_location(artifact)
            {
                let bearer = artifact.bearer();
                found.push(Lender {
                    ability,
                    card: artifact.card.card_id,
                    reference: RealmReference::from_card(&artifact.card),
                    controller: bearer.map_or(artifact.card.owner, UnitTarget::seat),
                    region: place.region,
                    cells: vec![place.cell],
                    bearer: bearer.map(UnitTarget::instance_id),
                });
            }
        }
        for aura in &position.auras {
            if let Some(ability) = lent(aura.card.card_id) {
                found.push(Lender {
                    ability,
                    card: aura.card.card_id,
                    reference: RealmReference::from_card(&aura.card),
                    controller: aura.controller,
                    region: Region::Surface,
                    cells: aura.cells.clone(),
                    bearer: None,
                });
            }
        }
        for cell in Cell::ALL {
            if let Some(site) = &position.sites[cell.index()]
                && let Some(ability) = lent(site.card.card_id)
                && !self.site_abilities_lost(cell)
            {
                found.push(Lender {
                    ability,
                    card: site.card.card_id,
                    reference: RealmReference::from_card(&site.card),
                    controller: site.controller,
                    region: Region::Surface,
                    cells: vec![cell],
                    bearer: None,
                });
            }
        }
        found
    }

    /// The units of this player that can tap now.
    fn borrowers(&self, seat: Seat) -> Vec<Borrower<'_>> {
        let avatar = &self.position.players[seat_index(seat)].avatar;
        let mut found = Vec::new();
        if !avatar.tapped {
            found.push(Borrower {
                target: UnitTarget::Avatar {
                    instance_id: avatar.card.instance_id.clone(),
                    seat,
                },
                region: Region::Surface,
                cells: std::slice::from_ref(&avatar.location),
            });
        }
        for unit in &self.position.units {
            if unit.controller == seat
                && !unit.tapped
                && !unit.death_marked
                && (!unit.summoning_sickness || self.minion_has_active_charge(unit))
                && !self.minion_abilities_lost(unit)
            {
                found.push(Borrower {
                    target: UnitTarget::Minion {
                        instance_id: unit.card.instance_id.clone(),
                        seat,
                    },
                    region: unit.region,
                    cells: Self::unit_occupied_cells(unit),
                });
            }
        }
        found
    }

    fn lends_to(&self, lender: &Lender<'_>, unit: &Borrower<'_>) -> Result<bool, GameError> {
        let minion = self
            .position
            .units
            .iter()
            .find(|minion| minion.card.instance_id == *unit.target.instance_id());
        let shares_square = || unit.cells.iter().any(|cell| lender.cells.contains(cell));
        let here = match lender.ability.to {
            LentTo::Bearer => lender.bearer == Some(unit.target.instance_id()),
            LentTo::Here => unit.region == lender.region && shares_square(),
            LentTo::MinionsInArea => {
                minion.is_some() && unit.region == lender.region && shares_square()
            }
            LentTo::OthersAtSite => {
                unit.region != Region::Void
                    && lender.region != Region::Void
                    && unit.target.instance_id() != lender.reference.instance_id()
                    && shares_square()
            }
            LentTo::AlliesAtSite => {
                unit.region != Region::Void
                    && unit.target.seat() == lender.controller
                    && shares_square()
            }
        };
        let Some(subtype) = lender.ability.subtype.filter(|_| here) else {
            return Ok(here);
        };
        match minion {
            Some(minion) => self.minion_has_subtype(minion, subtype.as_str()),
            None => Ok(false),
        }
    }

    fn lent_descriptors(
        &self,
        lender: &Lender<'_>,
        unit: &Borrower<'_>,
    ) -> Result<Vec<ActionDescriptor>, GameError> {
        if !self.lends_to(lender, unit)? {
            return Ok(Vec::new());
        }
        let user = unit.target.instance_id();
        Ok(self
            .selection_choices(
                unit.target.seat(),
                Some(user),
                (unit.region, unit.cells),
                lender.ability.program.selection,
            )
            .into_iter()
            .map(|choice| ActionDescriptor::ActivateProgram {
                source_instance_id: lender.reference.instance_id().clone(),
                target: choice.target,
                target_location: choice.target_location,
                banished_instance_id: None,
                user_instance_id: Some(user.clone()),
            })
            .collect())
    }

    pub(super) fn append_lent_ability_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
    ) -> Result<(), GameError> {
        let lenders = self.lenders();
        if lenders.is_empty() {
            return Ok(());
        }
        let units = self.borrowers(seat);
        for lender in &lenders {
            for unit in &units {
                for descriptor in self.lent_descriptors(lender, unit)? {
                    let label = descriptor
                        .state_independent_label()
                        .ok_or_else(|| invalid("activate-program action requires a label"))?;
                    self.push_action(actions, descriptor, label);
                }
            }
        }
        Ok(())
    }

    pub(super) fn apply_lent_ability_action(
        &mut self,
        action: &IssuedAction,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let ActionDescriptor::ActivateProgram {
            source_instance_id,
            target,
            target_location,
            user_instance_id: Some(user),
            ..
        } = &action.descriptor
        else {
            return Err(GameError::IllegalAction);
        };
        let seat = action.seat;
        let (card, reference, unit) = {
            let lenders = self.lenders();
            let lender = lenders
                .iter()
                .find(|lender| lender.reference.instance_id() == source_instance_id)
                .ok_or(GameError::IllegalAction)?;
            let units = self.borrowers(seat);
            let unit = units
                .iter()
                .find(|unit| unit.target.instance_id() == user)
                .ok_or(GameError::IllegalAction)?;
            if !self
                .lent_descriptors(lender, unit)?
                .contains(&action.descriptor)
            {
                return Err(GameError::IllegalAction);
            }
            (lender.card, lender.reference.clone(), unit.target.clone())
        };
        match &unit {
            UnitTarget::Avatar { .. } => {
                self.position.players[seat_index(seat)].avatar.tapped = true;
            }
            UnitTarget::Minion { instance_id, .. } => {
                self.position
                    .units
                    .iter_mut()
                    .find(|minion| minion.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?
                    .tapped = true;
            }
        }
        outcomes.push("lent-ability-activated", || {
            json!({
                "lenderInstanceId": source_instance_id,
                "seat": seat,
                "sourceInstanceId": user,
                "targetInstanceId": target.as_ref().map(UnitTarget::instance_id),
                "targetLocation": target_location,
            })
        });
        let mut source = self.unit_effect_source(&unit)?;
        source.actor = Some(reference);
        let mut frame = self.effect_frame(
            card,
            AbilityEntry::Lent,
            source,
            target.as_ref(),
            *target_location,
            None,
        )?;
        frame.settle_before_start();
        self.run_effect_frame(frame, outcomes)?;
        self.position.state_version += 1;
        Ok(())
    }

    /// The card that lent the running ability, while it is still in the realm.
    pub(super) fn lender_of(&self, frame: &EffectFrame) -> Option<IdentityHash> {
        frame
            .source
            .actor
            .as_ref()
            .filter(|lender| {
                frame.entry == AbilityEntry::Lent && self.realm_reference_exists(lender)
            })
            .map(|lender| lender.instance_id().clone())
    }

    /// The printed cost of the top spell, which the controller shows and draws.
    pub(super) fn draw_shown_spell(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<u16, GameError> {
        let seat = frame.source.controller;
        let Some(top) = self.position.players[seat_index(seat)].spellbook.first() else {
            self.apply_draws_from(
                seat,
                &frame.source.instance_id,
                (DeckZone::Spellbook, DeckEnd::Top),
                1,
                outcomes,
            );
            return Ok(0);
        };
        let (card, instance_id) = (top.card_id, top.instance_id.clone());
        let card = &self.rules.cards[usize::from(card.0)];
        let cost = match &card.facts {
            CardFacts::Minion(facts) => facts.mana_cost.unwrap_or(0),
            CardFacts::Magic(facts) => facts.mana_cost,
            CardFacts::Aura(facts) => facts.mana_cost,
            CardFacts::Artifact(facts) => facts.mana_cost.unwrap_or(0),
            CardFacts::Avatar(_) | CardFacts::Site(_) => return Err(GameError::IllegalAction),
        };
        outcomes.push("top-spell-revealed", || {
            json!({"cardId": card.id, "instanceId": instance_id, "seat": seat,
                "sourceInstanceId": frame.source.instance_id})
        });
        self.apply_draws_from(
            seat,
            &frame.source.instance_id,
            (DeckZone::Spellbook, DeckEnd::Top),
            1,
            outcomes,
        );
        u16::try_from(cost).map_err(|_| GameError::IllegalAction)
    }
}
