//! What a unit does with an ability another card lends it, and other cards named in the realm.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, UnitSet};
use crate::ability::{DeckEnd, SpatialRelation};
use crate::action::DeckZone;
use crate::game::{
    ArtifactPlacement, CardFacts, CardInstance, Cell, DamageCasualties, IdentityHash, Seat,
    UnitKind, json, seat_index,
};

impl Game {
    /// Damages the unit whose ability this is.
    pub(in crate::game) fn damage_source(
        &mut self,
        frame: &mut EffectFrame,
        amount: u16,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let Some((instance_id, (kind, seat))) = frame.source.realm.as_ref().and_then(|reference| {
            self.referenced_unit(reference)
                .map(|unit| (reference.instance_id().clone(), unit))
        }) else {
            return Ok(DamageCasualties::default());
        };
        if amount == 0 {
            return Ok(DamageCasualties::default());
        }
        let casualties = self.deal_damage_group(
            frame,
            vec![(instance_id, kind, seat, vec![amount])],
            None,
            "damage-allocated",
            outcomes,
        )?;
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }

    /// The artifact lies where the target is then, and the target is destroyed.
    pub(super) fn throw_lender(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let (Some(lender), Some((target, UnitKind::Minion, _))) = (
            self.lender_of(frame),
            self.effect_recipients(frame, UnitSet::Target)?.pop(),
        ) else {
            return Ok(Vec::new());
        };
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == target)
            .ok_or(GameError::IllegalAction)?;
        let (location, region) = (unit.location, unit.region);
        let artifact = self
            .position
            .artifacts
            .iter_mut()
            .find(|artifact| artifact.card.instance_id == lender)
            .ok_or(GameError::IllegalAction)?;
        artifact.placement = ArtifactPlacement::Loose { location, region };
        outcomes.push("artifact-thrown", || {
            json!({"cell": location, "instanceId": lender, "region": region,
                "sourceInstanceId": frame.source.instance_id, "targetInstanceId": target})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        let source = frame.source.instance_id.clone();
        self.destroy_minions(vec![target], &source, outcomes)
    }

    pub(super) fn roll_for_spells(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        if self.roll_die(frame, 20, outcomes)? < 14 {
            return Ok(Vec::new());
        }
        let source = frame.source.instance_id.clone();
        if let Some(lender) = self.lender_of(frame) {
            self.banish_units(&[lender], outcomes)?;
            frame.pending_settlement = Some(EffectSettlement::Region);
        }
        self.apply_draws_from(
            frame.source.controller,
            &source,
            (DeckZone::Spellbook, DeckEnd::Top),
            3,
            outcomes,
        );
        Ok(Vec::new())
    }

    pub(super) fn walls_and_monuments_beside(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<&CardInstance>, GameError> {
        let wanted = |card: &CardInstance| -> Result<bool, GameError> {
            let card = &self.rules.cards[usize::from(card.card_id.0)];
            let subtypes = match &card.facts {
                CardFacts::Minion(facts) => facts.subtypes.as_deref(),
                CardFacts::Artifact(facts) => facts.subtypes.as_deref(),
                CardFacts::Site(facts) => Some(facts.subtypes.as_deref().unwrap_or_default()),
                _ => None,
            };
            let subtypes = subtypes.ok_or_else(|| {
                GameError::UnsupportedMechanic(format!("{} lists no subtypes", card.id))
            })?;
            Ok(subtypes
                .iter()
                .any(|own| own == "Wall" || own == "Monument"))
        };
        let (region, cells) = self.effect_anchor(&frame.source)?;
        let places = self.selected_locations(region, &cells, SpatialRelation::Adjacent);
        let mut found = Vec::new();
        for unit in &self.position.units {
            if unit.region == region
                && places
                    .iter()
                    .any(|place| Self::unit_occupies_cell(unit, place.cell))
                && wanted(&unit.card)?
            {
                found.push(&unit.card);
            }
        }
        for artifact in &self.position.artifacts {
            if places.contains(&self.artifact_location(artifact)?) && wanted(&artifact.card)? {
                found.push(&artifact.card);
            }
        }
        for place in &places {
            if region != crate::game::Region::Void
                && let Some(site) = &self.position.sites[place.cell.index()]
                && wanted(&site.card)?
            {
                found.push(&site.card);
            }
        }
        Ok(found)
    }

    pub(super) fn destroy_chosen_card(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let Some(picked) = frame.chosen_card.take() else {
            return Ok(Vec::new());
        };
        let (mut minions, mut artifacts, mut sites) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(cell) = Cell::ALL.into_iter().find(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| site.card.instance_id == picked)
        }) {
            sites.push(cell);
        } else if self
            .position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == picked)
        {
            minions.push(picked);
        } else {
            artifacts.push(picked);
        }
        frame.pending_settlement = Some(EffectSettlement::Region);
        let source = frame.source.instance_id.clone();
        self.raze(&source, (minions, artifacts, Vec::new(), sites), outcomes)
    }

    pub(super) fn banish_chosen_artifact(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(picked) = frame.chosen_card.take() else {
            return Ok(());
        };
        if self.is_artifact_minion(&picked) {
            frame.pending_settlement = Some(EffectSettlement::Consequences);
            return self.banish_units(&[picked], outcomes);
        }
        let artifact = self.take_targeted_artifact(&picked)?;
        outcomes.push("artifact-banished", || {
            json!({"cardId": self.rules.cards[usize::from(artifact.card.card_id.0)].id,
                "instanceId": picked, "owner": artifact.card.owner})
        });
        frame.pending_settlement = Some(EffectSettlement::Region);
        Ok(())
    }

    /// A Ward does not stop a sacrifice.
    pub(super) fn sacrifice_all_for_power(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let mut dead = Vec::new();
        for seat in [Seat::North, Seat::South] {
            let mut own: Vec<_> = self
                .position
                .units
                .iter()
                .filter(|unit| unit.controller == seat)
                .map(|unit| unit.card.instance_id.clone())
                .collect();
            own.sort_unstable();
            let gained = u16::try_from(own.len()).map_err(|_| GameError::IllegalAction)?;
            let avatar = &mut self.position.players[seat_index(seat)].avatar;
            avatar.lasting_power = avatar
                .lasting_power
                .checked_add(gained)
                .ok_or(GameError::IllegalAction)?;
            outcomes.push("minions-sacrificed-for-power", || {
                json!({"gained": gained, "instanceIds": own, "seat": seat,
                    "sourceInstanceId": frame.source.instance_id})
            });
            dead.extend(own);
        }
        frame.pending_settlement = Some(EffectSettlement::Region);
        dead.sort_unstable();
        Ok(dead)
    }
}
