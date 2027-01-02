//! Programs whose source is a site.
//!
//! A Genesis trigger joins the same controller-ordered batch as minion Genesis, and its source is
//! the exact site that entered, never whatever later stands on its square.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use effect::{EffectFrame, EffectSource, RealmReference};

impl Game {
    /// The square of a site that is still the same realm object.
    pub(super) fn referenced_site_cell(&self, reference: &RealmReference) -> Option<Cell> {
        Cell::ALL.into_iter().find(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| reference.matches(&site.card))
        })
    }

    /// The sites on `cells` and near them, Rubble included.
    pub(super) fn sites_near(&self, cells: &[Cell]) -> Vec<Cell> {
        let near: BTreeSet<_> = cells
            .iter()
            .flat_map(|cell| {
                std::iter::once(*cell)
                    .chain(cell.bordering(crate::board::JoinedEdges::default()))
                    .chain(cell.diagonals(crate::board::JoinedEdges::default()))
            })
            .filter(|cell| self.surface_location_exists(*cell))
            .collect();
        near.into_iter().collect()
    }

    /// A site sacrificed as a cost leaves once its ability has resolved, unless something took
    /// it away meanwhile. Returns whether the realm has to settle.
    pub(super) fn bury_sacrificed_site(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(frame.card_id.0)].facts else {
            return Ok(false);
        };
        if !facts
            .activated_program
            .as_ref()
            .is_some_and(|ability| ability.sacrifices_self)
        {
            return Ok(false);
        }
        let Some(cell) = frame
            .source
            .realm
            .as_ref()
            .and_then(|reference| self.referenced_site_cell(reference))
        else {
            return Ok(false);
        };
        self.bury_site(cell, &frame.source.instance_id, outcomes)?;
        Ok(true)
    }

    /// Puts one site into its owner's cemetery and Rubble in its place.
    pub(super) fn bury_site(
        &mut self,
        cell: Cell,
        source: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let site = self.position.sites[cell.index()]
            .clone()
            .ok_or(GameError::IllegalAction)?;
        let (cards, rubble) = self.destroy_sites_into_rubble(vec![(cell, site)], source)?;
        for card in cards {
            self.position.players[seat_index(card.owner)]
                .cemetery
                .push(card);
        }
        for (cell, instance_id) in rubble {
            outcomes.push(
                "rubble-created",
                || json!({"cell": cell, "instanceId": instance_id, "sourceInstanceId": source}),
            );
        }
        Ok(())
    }

    /// The site itself as an ability's source: it lends no power and no Lethal.
    pub(super) fn site_effect_source(site: &SitePosition, cell: Cell, seat: Seat) -> EffectSource {
        EffectSource {
            instance_id: site.card.instance_id.clone(),
            owner: site.card.owner,
            controller: seat,
            realm: Some(RealmReference::from_card(&site.card)),
            actor: None,
            region: Region::Surface,
            cells: vec![cell],
            damage: UnitDamageSource {
                card: site.card.card_id,
                origin: DamageOrigin::Site(site.card.card_id),
                current_power: 0,
                lethal: false,
            },
        }
    }

    /// Puts the Genesis program of a site that just entered on the trigger batch.
    pub(super) fn begin_site_genesis_program(
        &mut self,
        seat: Seat,
        cell: Cell,
        instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        // A site gone before its Genesis is put on the batch has nothing to trigger.
        let Some(site) = self.position.sites[cell.index()]
            .as_ref()
            .filter(|site| site.card.instance_id == *instance_id)
        else {
            return Ok(());
        };
        let source = Self::site_effect_source(site, cell, seat);
        let trigger = GenesisTrigger::Compiled(self.effect_frame(
            site.card.card_id,
            AbilityEntry::Genesis,
            source,
            None,
            None,
            None,
        )?);
        self.begin_genesis_triggers(vec![trigger], outcomes)
    }

    /// Lets the Genesis of the controller's nearby sites of this subtype happen again, as one
    /// batch that the controller orders.
    pub(in crate::game) fn op_reactivate_genesis(
        &mut self,
        source: &EffectSource,
        subtype: &str,
    ) -> Result<(), GameError> {
        let edges = crate::board::JoinedEdges::default();
        let (_, anchor) = self.effect_anchor(source)?;
        let cells: std::collections::BTreeSet<_> = anchor
            .into_iter()
            .flat_map(|cell| cell.bordering(edges).chain(cell.diagonals(edges)))
            .collect();
        for cell in cells {
            let Some(site) = self.position.sites[cell.index()].as_ref().filter(|site| {
                site.controller == source.controller
                    && site.card.instance_id != source.instance_id
                    && !self.site_abilities_lost(cell)
            }) else {
                continue;
            };
            let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            if !facts
                .subtypes
                .as_deref()
                .is_some_and(|names| names.iter().any(|name| name == subtype))
            {
                continue;
            }
            let Some(program) = &facts.genesis_program else {
                continue;
            };
            if matches!(
                program.effects[..],
                [crate::ability::Effect::ReactivateGenesis { .. }]
            ) {
                return Err(GameError::UnsupportedMechanic(
                    "two sites that set off each other's Genesis never end".to_owned(),
                ));
            }
            let trigger = GenesisTrigger::Compiled(self.effect_frame(
                site.card.card_id,
                AbilityEntry::Genesis,
                Self::site_effect_source(site, cell, source.controller),
                None,
                None,
                None,
            )?);
            self.position.waiting_entries.push(trigger);
        }
        Ok(())
    }

    /// The card on the square if it is one of these sites and has a working Genesis program.
    pub(in crate::game) fn site_genesis_named(
        &self,
        cell: crate::board::Cell,
        named: &str,
    ) -> Option<super::CardId> {
        let site = self.position.sites[cell.index()].as_ref()?;
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
        else {
            return None;
        };
        let fits = facts.genesis_program.is_some()
            && !self.site_abilities_lost(cell)
            && facts.subtypes.iter().flatten().any(|own| own == named);
        fits.then_some(site.card.card_id)
    }

    /// Whoever controls the chosen site has its Genesis ability once more.
    pub(in crate::game) fn set_off_chosen_genesis(
        &mut self,
        frame: &EffectFrame,
    ) -> Result<(), GameError> {
        let Some(cell) = self.chosen_site_cell(frame) else {
            return Ok(());
        };
        let Some(site) = self.position.sites[cell.index()].as_ref() else {
            return Ok(());
        };
        let trigger = GenesisTrigger::Compiled(self.effect_frame(
            site.card.card_id,
            AbilityEntry::Genesis,
            Self::site_effect_source(site, cell, site.controller),
            None,
            None,
            None,
        )?);
        self.position.waiting_entries.push(trigger);
        Ok(())
    }

    /// The rules do not settle a waiting site Genesis whose site stays but loses its ability
    /// or changes controller. A site that left is dropped when the program starts.
    pub(super) fn check_waiting_site_genesis(&self, frame: &EffectFrame) -> Result<(), GameError> {
        let Some(cell) = frame
            .source
            .realm
            .as_ref()
            .and_then(|reference| self.referenced_site_cell(reference))
        else {
            return Ok(());
        };
        let kept = self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| site.controller == frame.source.controller)
            && !self.site_abilities_lost(cell);
        if kept {
            return Ok(());
        }
        Err(GameError::UnsupportedMechanic(
            "site Genesis whose site lost its ability or changed controller is unresolved"
                .to_owned(),
        ))
    }
}
