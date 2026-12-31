//! Continuous effects read from card data.
//!
//! A continuous effect never resolves. Each time the engine computes a value that such an
//! effect can change, it asks every source in the realm that still has its abilities. The
//! legacy continuous facts are lowered into the same effects here, so there is one rule for
//! who is affected.

use super::{Game, GameError, IdentityHash, Seat, UnitKind, UnitPosition};
use crate::ability::{
    ControllerRelation, SpatialRelation, StaticEffect, SubtypeName, UnitArea, UnitCohort,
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
        recipients: UnitCohort {
            area,
            relation,
            kind,
            controller: ControllerRelation::Allied,
            exclude_source: true,
            subtype: subtype.map(|name| SubtypeName::new(name).expect("short subtype name")),
            or_subtype: None,
            legacy_subtype_flags: subtype.is_some(),
        },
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
        for source in &self.position.units {
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(source.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            let authored = facts
                .static_program
                .as_deref()
                .map_or(&[][..], |program| &program.effects);
            let lowered = lowered_effects(facts);
            if authored.is_empty() && lowered.iter().all(Option::is_none) {
                continue;
            }
            if self.minion_abilities_lost(source) {
                continue;
            }
            for effect in authored.iter().chain(lowered.iter().flatten()) {
                let StaticEffect::ModPower { recipients, amount } = effect;
                if self.static_cohort_contains(source, recipients, subject)? {
                    bonus = bonus
                        .checked_add(u16::from(*amount))
                        .ok_or(GameError::IllegalAction)?;
                }
            }
        }
        Ok(bonus)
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
