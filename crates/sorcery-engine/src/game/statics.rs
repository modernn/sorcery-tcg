//! Continuous effects read from card data.
//!
//! A continuous effect never resolves. Each time the engine computes a value that such an
//! effect can change, it asks every source in the realm that still has its abilities. The
//! legacy continuous facts are lowered into the same effects here, so there is one rule for
//! who is affected.

use super::{Game, GameError, IdentityHash, Seat, UnitKind, UnitPosition};
use crate::ability::{
    ControllerRelation, SiteDestinationArea, SpatialRelation, StaticCondition, StaticCount,
    StaticEffect, StaticKeyword, StaticProgram, StaticRecipients, SubtypeName, UnitArea,
    UnitCohort,
};
use crate::board::{Cell, Region};
use crate::facts::{CardFacts, MinionFacts};

/// A unit, or a minion about to enter, as a continuous effect sees it.
#[derive(Clone, Copy)]
pub(super) struct StaticSubject<'a> {
    /// Absent for a minion that is not in the realm yet, which is never its own source.
    pub(super) instance_id: Option<&'a IdentityHash>,
    pub(super) kind: UnitKind,
    pub(super) controller: Seat,
    pub(super) region: Region,
    pub(super) cells: &'a [Cell],
    /// Printed minion facts, absent for an Avatar.
    pub(super) minion: Option<&'a MinionFacts>,
}

/// The effects lowered from legacy facts, which no card data can author with these
/// legacy subtype semantics.
fn lowered_effects(facts: &MinionFacts) -> [Option<StaticEffect>; 2] {
    let allies = |area, relation, kind, subtype: Option<&str>| StaticEffect::ModPower {
        per: None,
        recipients: StaticRecipients::Query(UnitCohort {
            area,
            relation,
            kind,
            controller: ControllerRelation::Allied,
            exclude_source: true,
            subtype: subtype.map(|name| SubtypeName::new(name).expect("short subtype name")),
            or_subtype: None,
            legacy_subtype_flags: subtype.is_some(),
        }),
        amount: 1,
    };
    [
        facts
            .other_nearby_allies_power_bonus
            .then(|| allies(UnitArea::Source, Some(SpatialRelation::Nearby), None, None)),
        facts.other_controlled_mortals_power_bonus.then(|| {
            allies(
                UnitArea::Realm { region: None },
                None,
                Some(UnitKind::Minion),
                Some("Mortal"),
            )
        }),
    ]
}

impl Game {
    /// The power continuous effects add to `subject`.
    pub(super) fn static_power_bonus(&self, subject: StaticSubject<'_>) -> Result<u16, GameError> {
        let mut bonus = 0_u16;
        // A minion that is not in the realm yet cannot be asked what its own effects count
        // from where it will stand, so its power there is unanswerable.
        if subject.instance_id.is_none()
            && subject
                .minion
                .and_then(|facts| facts.static_program.as_deref())
                .is_some_and(|program| {
                    program.effects.iter().any(|effect| {
                        matches!(
                            effect,
                            StaticEffect::ModPower {
                                recipients: StaticRecipients::Source(_),
                                ..
                            }
                        )
                    })
                })
        {
            return Err(GameError::IllegalAction);
        }
        for source in &self.position.units {
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(source.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            let lowered = lowered_effects(facts);
            let authored = self.active_static_program(source, facts);
            if authored.is_none() && lowered.iter().all(Option::is_none) {
                continue;
            }
            if self.minion_abilities_lost(source) {
                continue;
            }
            let authored = authored.map_or(&[][..], |program| &program.effects);
            for effect in authored.iter().chain(lowered.iter().flatten()) {
                let StaticEffect::ModPower {
                    recipients,
                    amount,
                    per,
                } = effect
                else {
                    continue;
                };
                if self.static_recipient(source, recipients, subject)? {
                    let times = per
                        .as_ref()
                        .map_or(Ok(1), |per| self.static_count(source, per))?;
                    bonus = u16::from(*amount)
                        .checked_mul(times)
                        .and_then(|added| bonus.checked_add(added))
                        .ok_or(GameError::IllegalAction)?;
                }
            }
        }
        Ok(bonus)
    }

    /// The source's authored program, when its condition holds. The caller still asks
    /// whether the source has its printed abilities.
    fn active_static_program<'a>(
        &self,
        source: &UnitPosition,
        facts: &'a MinionFacts,
    ) -> Option<&'a StaticProgram> {
        let program = facts.static_program.as_deref()?;
        match program.condition {
            None => Some(program),
            Some(StaticCondition::SourceHasWard) => source.warded.then_some(program),
        }
    }

    fn static_recipient(
        &self,
        source: &UnitPosition,
        recipients: &StaticRecipients,
        subject: StaticSubject<'_>,
    ) -> Result<bool, GameError> {
        match recipients {
            StaticRecipients::Source(_) => {
                Ok(subject.instance_id == Some(&source.card.instance_id))
            }
            StaticRecipients::Query(cohort) => self.static_cohort_contains(source, cohort, subject),
        }
    }

    /// Whether a continuous effect currently grants `keyword` to the minion `unit`. The
    /// grant is not printed on the recipient, so the recipient's Silence leaves it.
    pub(super) fn static_grants_keyword(
        &self,
        unit: &UnitPosition,
        keyword: StaticKeyword,
    ) -> bool {
        let CardFacts::Minion(unit_facts) =
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        let subject = StaticSubject {
            instance_id: Some(&unit.card.instance_id),
            kind: UnitKind::Minion,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            minion: Some(unit_facts),
        };
        self.position.units.iter().any(|source| {
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(source.card.card_id.0)].facts
            else {
                return false;
            };
            let Some(program) = self.active_static_program(source, facts) else {
                return false;
            };
            let grants = |effect: &StaticEffect| match effect {
                StaticEffect::GrantKeyword {
                    recipients,
                    keyword: granted,
                } if *granted == keyword => {
                    // An unanswerable membership grants nothing.
                    self.static_recipient(source, recipients, subject)
                        .unwrap_or(false)
                }
                _ => false,
            };
            program.effects.iter().any(grants) && !self.minion_abilities_lost(source)
        })
    }

    /// What a counted continuous amount counts right now, relative to its source.
    fn static_count(&self, source: &UnitPosition, per: &StaticCount) -> Result<u16, GameError> {
        let count = match per {
            StaticCount::Cemetery { cemetery } => {
                if let Some(card_id) = cemetery.card_id.as_deref()
                    && !self.rules.cards.iter().any(|card| *card.id == *card_id)
                {
                    return Err(GameError::IllegalAction);
                }
                let mut matching = 0_usize;
                for card in &self.position.players[super::seat_index(source.controller)].cemetery {
                    let definition = &self.rules.cards[usize::from(card.card_id.0)];
                    if cemetery
                        .card_id
                        .as_deref()
                        .is_some_and(|card_id| *definition.id != *card_id)
                    {
                        continue;
                    }
                    if let Some(subtype) = cemetery.subtype {
                        let CardFacts::Minion(facts) = &definition.facts else {
                            continue;
                        };
                        if !Self::facts_subtype_membership(facts, subtype.as_str(), false)? {
                            continue;
                        }
                    }
                    matching += 1;
                }
                matching
            }
            StaticCount::Count { count } => {
                let mut matching = 0_usize;
                for unit in &self.position.units {
                    let CardFacts::Minion(facts) =
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                    else {
                        return Err(GameError::IllegalAction);
                    };
                    matching += usize::from(self.static_cohort_contains(
                        source,
                        count,
                        StaticSubject {
                            instance_id: Some(&unit.card.instance_id),
                            kind: UnitKind::Minion,
                            controller: unit.controller,
                            region: unit.region,
                            cells: Self::unit_occupied_cells(unit),
                            minion: Some(facts),
                        },
                    )?);
                }
                for (seat, player) in [Seat::North, Seat::South]
                    .into_iter()
                    .zip(&self.position.players)
                {
                    matching += usize::from(self.static_cohort_contains(
                        source,
                        count,
                        StaticSubject {
                            instance_id: Some(&player.avatar.card.instance_id),
                            kind: UnitKind::Avatar,
                            controller: seat,
                            region: Region::Surface,
                            cells: std::slice::from_ref(&player.avatar.location),
                            minion: None,
                        },
                    )?);
                }
                matching
            }
            StaticCount::Sites { sites } if sites.area == SiteDestinationArea::NearSource => self
                .sites_near_cells(
                    Self::unit_occupied_cells(source),
                    sites.controller,
                    source.controller,
                ),
            StaticCount::Sites { sites } => self
                .site_destination_cells(*sites, source.controller)
                .into_iter()
                .filter(|cell| self.position.sites[cell.index()].is_some())
                .count(),
        };
        u16::try_from(count).map_err(|_| GameError::IllegalAction)
    }

    fn static_cohort_contains(
        &self,
        source: &UnitPosition,
        cohort: &UnitCohort,
        subject: StaticSubject<'_>,
    ) -> Result<bool, GameError> {
        if cohort.exclude_source && subject.instance_id == Some(&source.card.instance_id) {
            return Ok(false);
        }
        if cohort.kind.is_some_and(|kind| kind != subject.kind) {
            return Ok(false);
        }
        let allied = subject.controller == source.controller;
        match cohort.controller {
            ControllerRelation::Any => {}
            ControllerRelation::Allied if allied => {}
            ControllerRelation::Enemy if !allied => {}
            ControllerRelation::Allied | ControllerRelation::Enemy => return Ok(false),
        }
        let in_area = match (cohort.area, cohort.relation) {
            (UnitArea::Source, Some(SpatialRelation::Nearby)) => {
                source.region == subject.region
                    && Self::footprints_nearby(Self::unit_occupied_cells(source), subject.cells)
            }
            (UnitArea::Realm { region }, None) => {
                region.is_none_or(|region| region == subject.region)
            }
            // Validation admits no other shape.
            _ => return Err(GameError::IllegalAction),
        };
        if !in_area {
            return Ok(false);
        }
        let Some(subtype) = cohort.subtype else {
            return Ok(true);
        };
        let Some(minion) = subject.minion else {
            return Ok(false);
        };
        let has = |name: SubtypeName| {
            Self::facts_subtype_membership(minion, name.as_str(), cohort.legacy_subtype_flags)
        };
        Ok(has(subtype)? || cohort.or_subtype.map(has).transpose()?.unwrap_or(false))
    }
}
