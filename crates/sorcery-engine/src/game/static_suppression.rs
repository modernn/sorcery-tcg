//! Minions and sites a continuous effect silences or disables, and the marks it takes away.
//!
//! Which sources work depends on which of them are silenced or disabled themselves. Cards that
//! are no minions come first, then minions in the order they arrived: one that an earlier one
//! reaches does nothing. Everything is worked out live, so nothing happens when it ends.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::ability::{
    CostedKind, LostKeyword, MinionSuppression, ReachedSites, StaticEffect, StaticProgram,
    StrippedMark,
};
use statics::StaticSource;

/// Which of these effects any card in the game has.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Suppressors {
    pub minions: bool,
    pub sites: bool,
    pub strips: bool,
    pub keywords: bool,
    /// Something changes what a card costs.
    pub costs: bool,
    /// Something lets minions be cast to more sites.
    pub opens: bool,
    /// Something asks whether a player lost life or a minion on some turn.
    pub moments: bool,
    /// A continuous rule that only a card or two have.
    pub specials: bool,
    /// Something asks which minions died this turn.
    pub fallen: bool,
}

fn program(facts: &CardFacts) -> Option<&StaticProgram> {
    match facts {
        CardFacts::Minion(facts) => facts.static_program.as_deref(),
        CardFacts::Site(facts) => facts.static_program.as_deref(),
        CardFacts::Artifact(facts) => facts.static_program.as_deref(),
        CardFacts::Aura(facts) => facts.static_program.as_deref(),
        CardFacts::Avatar(facts) => facts.static_program.as_deref(),
        CardFacts::Magic(_) => None,
    }
}

/// An effect that reaches cards of every kind by rarity needs to know it for all of them.
fn ensure_rarities_known(cards: &[CardDefinition]) -> Result<(), GameError> {
    use crate::ability::{Effect, Special};
    let asks = cards.iter().find(|card| {
        program(&card.facts).is_some_and(|program| {
            program.has_special(crate::ability::StaticSpecial::ShunOrdinary)
                || program.has_special(crate::ability::StaticSpecial::CastAllButOrdinary)
        }) || authored_programs(&card.facts).iter().any(|program| {
            program.effects.iter().any(|effect| match effect {
                Effect::Special {
                    what: Special::DestroyNoble,
                } => true,
                Effect::ChooseCard { cards, .. } => cards.rarity.is_some() && cards.kind.is_none(),
                _ => false,
            })
        })
    });
    if let Some(source) = asks
        && let Some(unknown) = cards.iter().find(|card| match &card.facts {
            CardFacts::Avatar(_) => false,
            CardFacts::Minion(facts) => facts.rarity.is_none() && !facts.token && !facts.form,
            CardFacts::Magic(facts) => facts.rarity.is_none(),
            CardFacts::Aura(facts) => facts.rarity.is_none(),
            CardFacts::Artifact(facts) => facts.rarity.is_none() && facts.mana_cost.is_some(),
            CardFacts::Site(facts) => facts.rarity.is_none(),
        })
    {
        return Err(GameError::UnsupportedMechanic(format!(
            "{} asks for rarities and {} lists none",
            source.id, unknown.id
        )));
    }
    Ok(())
}

impl Suppressors {
    pub(super) fn of(cards: &[CardDefinition]) -> Result<Self, GameError> {
        let mut found = Self::default();
        let mut apart = None;
        for card in cards {
            let Some(program) = program(&card.facts) else {
                continue;
            };
            found.moments |= matches!(
                program.condition,
                Some(
                    crate::ability::StaticCondition::LostLifeThisTurn
                        | crate::ability::StaticCondition::AllyDiedLastEnemyTurn
                )
            );
            for effect in &program.effects {
                match effect {
                    StaticEffect::Suppress { .. } => {
                        found.minions = true;
                        match &card.facts {
                            // Its own working would depend on the terrain, which depends on
                            // which minions work.
                            CardFacts::Minion(facts)
                                if facts.waterbound || facts.landbound || facts.outerbound =>
                            {
                                return Err(GameError::UnsupportedMechanic(format!(
                                    "{} silences or disables and is bound to terrain",
                                    card.id
                                )));
                            }
                            CardFacts::Minion(_) => {}
                            _ => apart = Some(&card.id),
                        }
                    }
                    StaticEffect::SuppressSite { .. } => found.sites = true,
                    StaticEffect::StripMark { .. } => found.strips = true,
                    StaticEffect::LoseKeyword { .. } => found.keywords = true,
                    StaticEffect::ChangeCosts { .. } => found.costs = true,
                    StaticEffect::OpenSites { .. } => found.opens = true,
                    StaticEffect::Special { .. } => found.specials = true,
                    _ => {}
                }
            }
        }
        found.fallen = cards.iter().any(|card| {
            authored_programs(&card.facts).iter().any(|program| {
                program.effects.iter().any(|effect| {
                    matches!(
                        effect,
                        crate::ability::Effect::ChooseCard {
                            from: crate::ability::CardZone::OwnDeadThisTurn,
                            ..
                        }
                    )
                })
            })
        });
        ensure_rarities_known(cards)?;
        // A card whose rarity nobody gave would quietly cost the wrong amount.
        let names_rarity = |wanted: Option<CostedKind>| {
            move |effect: &StaticEffect| {
                matches!(effect, StaticEffect::ChangeCosts { cards, .. }
                    if cards.rarity.is_some() && wanted.is_none_or(|kind| cards.kind == kind))
            }
        };
        let of_any_kind = cards
            .iter()
            .filter_map(|card| program(&card.facts))
            .flat_map(|program| &program.effects)
            .any(names_rarity(Some(CostedKind::Spell)));
        let by_rarity = cards.iter().find(|card| {
            program(&card.facts)
                .is_some_and(|program| program.effects.iter().any(names_rarity(None)))
        });
        if let Some(source) = by_rarity
            && let Some(unknown) = cards.iter().find(|card| match &card.facts {
                CardFacts::Minion(facts) => facts.rarity.is_none() && !facts.token && !facts.form,
                CardFacts::Magic(facts) => of_any_kind && facts.rarity.is_none(),
                CardFacts::Aura(facts) => of_any_kind && facts.rarity.is_none(),
                CardFacts::Artifact(facts) => {
                    of_any_kind && facts.rarity.is_none() && facts.mana_cost.is_some()
                }
                CardFacts::Avatar(_) | CardFacts::Site(_) => false,
            })
        {
            return Err(GameError::UnsupportedMechanic(format!(
                "{} changes costs by rarity and {} lists none",
                source.id, unknown.id
            )));
        }
        // Who shields others from it would depend on whom it reaches.
        if let Some(source) = apart
            && let Some(guide) = cards.iter().find(|card| {
                matches!(&card.facts, CardFacts::Minion(facts)
                    if facts.nearby_allies_unaffected_by_sites)
            })
        {
            return Err(GameError::UnsupportedMechanic(format!(
                "{source} together with {}",
                guide.id
            )));
        }
        Ok(found)
    }
}

impl Game {
    /// Whether a continuous effect silences or disables the minion now; disabled wins.
    pub(super) fn static_minion_suppression(
        &self,
        unit: &UnitPosition,
    ) -> Option<MinionSuppression> {
        if !self.rules.suppressors.minions || self.minion_is_unchangeable(unit) {
            return None;
        }
        let reaches = |source: StaticSource<'_>, target: &UnitPosition| {
            let subject = Self::minion_subject(target, self.minion_facts_of(target));
            let mut found = None;
            for effect in source.effects() {
                if let StaticEffect::Suppress { recipients, how } = &effect
                    && found != Some(MinionSuppression::Disabled)
                    // Manifest validation rules out an unanswerable recipient query.
                    && self
                        .static_recipient(source, recipients, subject)
                        .unwrap_or(false)
                    && !(*how == MinionSuppression::Disabled
                        && self.minion_facts_of(target).cannot_be_disabled)
                {
                    found = Some(*how);
                }
            }
            found
        };
        let mut working = self.standing_sources();
        let mut minions: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|source| {
                self.minion_facts_of(source)
                    .static_program
                    .as_deref()
                    .is_some_and(|program| {
                        program
                            .effects
                            .iter()
                            .any(|effect| matches!(effect, StaticEffect::Suppress { .. }))
                    })
                    && !source.death_marked
                    && !continuous::EffectiveView::without_statics(self).abilities_lost(source)
            })
            .collect();
        minions.sort_by_key(|source| source.card.realm_entry);
        for source in minions {
            if working
                .iter()
                .all(|earlier| reaches(*earlier, source).is_none())
            {
                working.push(self.suppressing_source(source));
            }
        }
        working
            .into_iter()
            .filter_map(|source| reaches(source, unit))
            .max_by_key(|how| *how == MinionSuppression::Disabled)
    }

    /// Whether a continuous effect silences or disables the site on `cell` now.
    pub(super) fn static_site_suppression(&self, cell: Cell) -> Option<MinionSuppression> {
        if !self.rules.suppressors.sites || self.site_cannot_be_modified(cell) {
            return None;
        }
        let mut sources = Vec::new();
        for from in Cell::ALL {
            if let Some(site) = &self.position.sites[from.index()]
                && !self.site_abilities_lost_otherwise(from)
            {
                sources.push((
                    site.card.realm_entry,
                    &site.card,
                    from,
                    site.controller,
                    true,
                ));
            }
        }
        for artifact in &self.position.artifacts {
            if self.artifact_source_active(artifact)
                && let Ok(location) = self.artifact_location(artifact)
            {
                let seat = artifact
                    .bearer()
                    .map_or(artifact.card.owner, UnitTarget::seat);
                let entry = artifact.card.realm_entry;
                sources.push((entry, &artifact.card, location.cell, seat, false));
            }
        }
        sources.sort_by_key(|source| source.0);
        let mut reached: Vec<(Cell, MinionSuppression)> = Vec::new();
        for (_, card, from, seat, is_site) in sources {
            if is_site && reached.iter().any(|(other, _)| *other == from) {
                continue;
            }
            let Some(program) = program(&self.rules.cards[usize::from(card.card_id.0)].facts)
            else {
                continue;
            };
            for effect in &program.effects {
                let StaticEffect::SuppressSite { sites, how } = effect else {
                    continue;
                };
                reached.extend(
                    Cell::ALL
                        .into_iter()
                        .filter(|other| match sites {
                            ReachedSites::Source => *other == from,
                            ReachedSites::AheadOfSource => {
                                let ahead = match seat {
                                    Seat::North => from.rank_index() - other.rank_index(),
                                    Seat::South => other.rank_index() - from.rank_index(),
                                };
                                ahead == 1 && other.file_index() == from.file_index()
                            }
                            ReachedSites::OthersNearSource => {
                                *other != from && Self::footprints_nearby(&[from], &[*other])
                            }
                        })
                        .map(|other| (other, *how)),
                );
            }
        }
        reached
            .into_iter()
            .filter(|(other, _)| *other == cell)
            .map(|(_, how)| how)
            .max_by_key(|how| *how == MinionSuppression::Disabled)
    }

    /// Whether a continuous effect takes this keyword from the minion now.
    pub(super) fn static_loses_keyword(&self, unit: &UnitPosition, keyword: LostKeyword) -> bool {
        self.rules.suppressors.keywords
            && self
                .any_static_effect(unit, |source, effect, subject| match effect {
                    StaticEffect::LoseKeyword {
                        recipients,
                        keyword: lost,
                    } if *lost == keyword => self.static_recipient(source, recipients, subject),
                    _ => Ok(false),
                })
                // Manifest validation rules out an unanswerable recipient query.
                .unwrap_or(false)
    }

    /// Takes every mark for good that a continuous effect takes away now.
    pub(super) fn strip_marks(&mut self, outcomes: &mut OutcomeLog<'_>) -> Result<(), GameError> {
        if !self.rules.suppressors.strips {
            return Ok(());
        }
        for index in 0..self.position.units.len() {
            for mark in [StrippedMark::Stealth, StrippedMark::Ward] {
                let unit = &self.position.units[index];
                let held = match mark {
                    StrippedMark::Stealth => unit.stealthed,
                    StrippedMark::Ward => unit.warded,
                };
                if !held
                    || unit.death_marked
                    || !self.any_static_effect(unit, |source, effect, subject| match effect {
                        StaticEffect::StripMark {
                            recipients,
                            mark: lost,
                            ..
                        } if *lost == mark => self.static_recipient(source, recipients, subject),
                        _ => Ok(false),
                    })?
                {
                    continue;
                }
                let unit = &mut self.position.units[index];
                let event = match mark {
                    StrippedMark::Stealth => {
                        unit.stealthed = false;
                        "stealth-lost"
                    }
                    StrippedMark::Ward => {
                        unit.warded = false;
                        "ward-broken"
                    }
                };
                let (instance_id, seat) = (unit.card.instance_id.clone(), unit.controller);
                outcomes.push(event, || json!({"instanceId": instance_id, "seat": seat}));
            }
        }
        let near: Vec<Cell> = {
            let sources = self.static_sources(self.avatar_subject(Seat::North))?;
            sources
                .into_iter()
                .filter(|source| {
                    source.region == Region::Surface
                        && source.effects().any(|effect| {
                            matches!(effect, StaticEffect::StripMark { sites: true, .. })
                        })
                })
                .flat_map(|source| {
                    Cell::ALL
                        .into_iter()
                        .filter(move |cell| Self::footprints_nearby(source.cells, &[*cell]))
                })
                .collect()
        };
        for cell in near {
            self.break_site_ward(cell, outcomes);
        }
        Ok(())
    }

    fn break_site_ward(&mut self, cell: Cell, outcomes: &mut OutcomeLog<'_>) {
        if let Some(site) = &mut self.position.sites[cell.index()]
            && std::mem::take(&mut site.warded)
        {
            let (instance_id, seat) = (site.card.instance_id.clone(), site.controller);
            outcomes.push(
                "ward-broken",
                || json!({"instanceId": instance_id, "seat": seat}),
            );
        }
    }

    /// Breaks every Ward near the source, its own square included, in its layer and on sites.
    pub(super) fn op_break_wards_nearby(
        &mut self,
        frame: &effect::EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let (region, cells) = self.effect_anchor(&frame.source)?;
        for index in 0..self.position.units.len() {
            let unit = &self.position.units[index];
            if unit.region != region
                || !Self::footprints_nearby(&cells, Self::unit_occupied_cells(unit))
            {
                continue;
            }
            let unit = &mut self.position.units[index];
            if std::mem::take(&mut unit.warded) {
                let (instance_id, seat) = (unit.card.instance_id.clone(), unit.controller);
                outcomes.push(
                    "ward-broken",
                    || json!({"instanceId": instance_id, "seat": seat}),
                );
            }
        }
        if region == Region::Surface {
            for cell in Cell::ALL {
                if Self::footprints_nearby(&cells, &[cell]) {
                    self.break_site_ward(cell, outcomes);
                }
            }
        }
        Ok(())
    }
}
