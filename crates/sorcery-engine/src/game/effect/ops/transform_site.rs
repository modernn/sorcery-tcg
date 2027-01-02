//! A site that turns into a minion form of itself and leaves Rubble in its place.
//!
//! The form is another definition of the same card. The realm object goes on, with its identity,
//! its owner and controller, and whatever refers to it. Outside the realm the card is the site
//! again, so its definition changes back on the way out.

use super::super::SiteDestinationReference;
use super::super::{EffectFrame, Game, GameError, OutcomeLog, RealmReference};
use crate::ability::FloodDuration;
use crate::canonical::identity_hash;
use crate::game::{
    CardFacts, CardId, CardInstance, Cell, Region, SummonPlacement, invalid, json, site_form,
};

impl Game {
    /// Turns the source into its form on the surface of its square, which has no site until the
    /// next step puts Rubble there. Nothing leaves or enters the realm.
    pub(in crate::game) fn op_transform_self(
        &mut self,
        frame: &EffectFrame,
        form: &str,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(cell) = frame
            .source
            .realm
            .as_ref()
            .and_then(|source| self.referenced_site_cell(source))
        else {
            return Ok(());
        };
        let form_index = self
            .rules
            .cards
            .iter()
            .position(|card| card.id == form)
            .ok_or_else(|| invalid("the form of a site is missing"))?;
        let site = self.position.sites[cell.index()]
            .take()
            .ok_or(GameError::IllegalAction)?;
        self.site_left_control(site.controller)?;
        self.forget_site_entry_usage(&site.card);
        let reference = RealmReference::from_card(&site.card);
        let is_reference = |other: &RealmReference| *other == reference;
        let entered_this_turn = self.position.new_form_sites.iter().any(is_reference);
        let activated = self.position.site_activations.iter().any(is_reference);
        self.position.new_form_sites.retain(|new| *new != reference);
        self.position
            .site_activations
            .retain(|used| *used != reference);
        let site_card_id = self.rules.cards[usize::from(site.card.card_id.0)]
            .id
            .clone();
        let mut card = site.card;
        card.card_id = CardId(u16::try_from(form_index).map_err(|_| GameError::IllegalAction)?);
        let (instance_id, controller) = (card.instance_id.clone(), site.controller);
        let mut unit = SummonPlacement {
            card,
            controller,
            lance_count: 0,
            location: cell,
            occupied_cells: None,
            region: Region::Surface,
            stealthed: false,
            warded: false,
        }
        .into_unit();
        unit.summoning_sickness = entered_this_turn;
        unit.last_activated_turn = activated.then_some(self.position.turn_number);
        self.position.units.push(unit);
        // It is no arrival, but every minion needs a place in that order while one is kept.
        self.record_arrival(&instance_id)?;
        self.record_entry(&instance_id, &[])?;
        self.drop_departed_site_floods();
        outcomes.push("site-transformed", || {
            json!({
                "cardId": site_card_id,
                "cell": cell,
                "formCardId": form,
                "instanceId": instance_id,
                "seat": controller,
            })
        });
        Ok(())
    }

    /// Puts Rubble under the source once its site has gone. Whatever was below stays there: it is
    /// underwater when the Rubble is flooded. Returns whether the realm has to settle.
    pub(in crate::game) fn op_place_rubble(
        &mut self,
        frame: &EffectFrame,
        flooded: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(source) = &frame.source.realm else {
            return Ok(false);
        };
        let Some(cell) = self
            .position
            .units
            .iter()
            .find(|unit| source.matches(&unit.card))
            .map(|unit| unit.location)
        else {
            return Ok(false);
        };
        if self.surface_location_exists(cell) {
            return Ok(false);
        }
        let instance_id = identity_hash(&json!({
            "cell": cell,
            "kind": "rubble",
            "sourceInstanceId": source.instance_id(),
            "transformedSiteInstanceId": source.instance_id(),
        }))?;
        self.position.rubble[cell.index()] = Some(instance_id.clone());
        outcomes.push("rubble-created", || {
            json!({
                "cell": cell,
                "instanceId": instance_id,
                "sourceInstanceId": source.instance_id(),
            })
        });
        if flooded {
            let rubble = SiteDestinationReference::Rubble { cell, instance_id };
            self.flood_site(Some(&rubble), source, FloodDuration::Lasting, outcomes);
        } else {
            self.settle_overlay_layers(&[cell]);
        }
        Ok(true)
    }

    /// The card as printed: a site that left the realm as its minion form is that site again.
    pub(in crate::game) fn printed_card(&self, mut card: CardInstance) -> CardInstance {
        let definition = &self.rules.cards[usize::from(card.card_id.0)];
        if matches!(&definition.facts, CardFacts::Minion(facts) if facts.form)
            && let Some(index) = self
                .rules
                .cards
                .iter()
                .position(|site| site_form(&site.facts) == Some(definition.id.as_str()))
            && let Ok(index) = u16::try_from(index)
        {
            card.card_id = CardId(index);
        }
        card
    }

    /// Whether the card comes back as the site or stays a minion is not settled.
    pub(in crate::game) fn refuse_form_return(&self, card: &CardInstance) -> Result<(), GameError> {
        if matches!(&self.rules.cards[usize::from(card.card_id.0)].facts,
            CardFacts::Minion(facts) if facts.form)
        {
            return Err(GameError::UnsupportedMechanic(
                "returning a site that became a minion to hand is unresolved".to_owned(),
            ));
        }
        Ok(())
    }

    /// Remembers that a site with a minion form entered this turn.
    pub(in crate::game) fn record_new_form_site(&mut self, cell: Cell) {
        if let Some(site) = &self.position.sites[cell.index()]
            && site_form(&self.rules.cards[usize::from(site.card.card_id.0)].facts).is_some()
        {
            self.position
                .new_form_sites
                .push(RealmReference::from_card(&site.card));
        }
    }
}
