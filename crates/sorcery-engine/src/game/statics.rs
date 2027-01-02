//! Continuous effects read from card data.
//!
//! A continuous effect never resolves. Each time the engine computes a value that such an
//! effect can change, it asks every source in the realm that still has its abilities. The
//! legacy continuous facts are lowered into the same effects here, so there is one rule for
//! who is affected.

use super::{
    FightOrigin, Game, GameError, IdentityHash, PendingCombat, ResolutionContinuation, Seat,
    UnitKind, UnitPosition,
};
use crate::ability::{
    ControllerRelation, SiteDestinationArea, SpatialRelation, StaticAct, StaticCondition,
    StaticCount, StaticEffect, StaticKeyword, StaticRecipients, SubtypeName, UnitArea, UnitCohort,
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
    /// The cell of a site entering together with a minion that is about to enter.
    pub(super) incoming_site: Option<Cell>,
}

/// A source of continuous effects: a minion in the realm, or the minion about to enter.
#[derive(Clone, Copy)]
struct StaticSource<'a> {
    instance_id: Option<&'a IdentityHash>,
    controller: Seat,
    region: Region,
    cells: &'a [Cell],
    facts: &'a MinionFacts,
    warded: bool,
    stealthed: bool,
    attacking: bool,
    /// Whether its controller's cemetery holds a site or a Bear, when its program asks.
    bear_or_site_dead: bool,
    abilities_lost: bool,
}

impl<'a> StaticSource<'a> {
    /// The authored effects whose program condition holds, then the lowered legacy ones.
    fn effects(self) -> impl Iterator<Item = StaticEffect> + 'a {
        let authored = self
            .facts
            .static_program
            .as_deref()
            .filter(|program| match program.condition {
                None => true,
                Some(StaticCondition::SourceHasWard) => self.warded,
                Some(StaticCondition::SourceHasStealth) => self.stealthed,
                Some(StaticCondition::SourceAttacking) => self.attacking,
                Some(StaticCondition::CemeteryHasSiteOrBear) => self.bear_or_site_dead,
            })
            .map_or(&[][..], |program| &program.effects);
        authored
            .iter()
            .cloned()
            .chain(lowered_effects(self.facts).into_iter().flatten())
            .filter(move |_| !self.abilities_lost)
    }

    fn is(self, subject: StaticSubject<'_>) -> bool {
        self.instance_id == subject.instance_id
    }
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
            exclude_caster: false,
            subtype: subtype.map(|name| SubtypeName::new(name).expect("short subtype name")),
            or_subtype: None,
            legacy_subtype_flags: subtype.is_some(),
            without_keyword: None,
            disabled: false,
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
    /// Read only for a minion whose continuous effects depend on it.
    fn bear_or_site_dead(&self, facts: &MinionFacts, seat: Seat) -> bool {
        facts.static_program.as_deref().is_some_and(|program| {
            program.condition == Some(StaticCondition::CemeteryHasSiteOrBear)
        }) && self.position.players[super::seat_index(seat)]
            .cemetery
            .iter()
            .any(
                |card| match &self.rules.cards[usize::from(card.card_id.0)].facts {
                    CardFacts::Site(_) => true,
                    CardFacts::Minion(facts) => facts.is_bear,
                    _ => false,
                },
            )
    }

    /// Whether the minion has declared an attack that is not over. Deathrites between first and
    /// normal strikes are still inside it; an intercepted minion's own attack was declined.
    pub(super) fn minion_is_attacking(&self, instance_id: &IdentityHash) -> bool {
        fn waiting(continuation: &ResolutionContinuation) -> Option<&PendingCombat> {
            match continuation {
                ResolutionContinuation::FirstStrike(strikes) => Some(&strikes.pending),
                ResolutionContinuation::Sequence(parts) => parts.iter().find_map(waiting),
                _ => None,
            }
        }
        self.position
            .pending_combat
            .as_ref()
            .or_else(|| {
                let pending = self.position.pending_deathrites.as_ref()?;
                waiting(pending.continuation.as_ref()?)
            })
            .is_some_and(|combat| {
                combat.origin == FightOrigin::Attack
                    && combat.original_target.is_some()
                    && combat.attacker_instance_id == *instance_id
            })
    }

    /// Every source of continuous effects as `subject` sees the realm: the minions in it
    /// and, when `subject` is a minion about to enter, that minion where it will stand.
    fn static_sources<'a>(
        &'a self,
        subject: StaticSubject<'a>,
    ) -> Result<Vec<StaticSource<'a>>, GameError> {
        let mut sources = Vec::with_capacity(self.position.units.len() + 1);
        for unit in &self.position.units {
            let CardFacts::Minion(facts) =
                &self.rules.cards[usize::from(unit.card.card_id.0)].facts
            else {
                return Err(GameError::IllegalAction);
            };
            if facts.static_program.is_none()
                && !facts.other_nearby_allies_power_bonus
                && !facts.other_controlled_mortals_power_bonus
            {
                continue;
            }
            sources.push(StaticSource {
                instance_id: Some(&unit.card.instance_id),
                controller: unit.controller,
                region: unit.region,
                cells: Self::unit_occupied_cells(unit),
                facts,
                warded: unit.warded,
                stealthed: unit.stealthed,
                attacking: self.minion_is_attacking(&unit.card.instance_id),
                bear_or_site_dead: self.bear_or_site_dead(facts, unit.controller),
                abilities_lost: self.minion_abilities_lost(unit),
            });
        }
        if let (None, Some(facts)) = (subject.instance_id, subject.minion) {
            // It enters with the Ward it prints unless Silence already covers where it
            // lands. Silence there removes its printed continuous effects, and so does
            // arriving disabled, away from the terrain it is bound to.
            let view = super::continuous::EffectiveView::new(self);
            let silenced = view.silenced_cells(subject.cells, subject.incoming_site);
            // Only its own authored effects are in question: the lowered legacy bonuses
            // never apply to their own source.
            if (facts.waterbound || facts.landbound)
                && facts.static_program.is_some()
                && subject.incoming_site.is_some()
            {
                // What the arriving site is does not reach this question.
                return Err(GameError::UnsupportedMechanic(
                    "a terrain-bound minion entering with a site is unresolved".to_owned(),
                ));
            }
            if facts.disabled_unless_adjacent_allied_spellcaster
                && facts.static_program.is_some()
                && (facts.burrowing
                    || facts.submerge
                    || !facts.enters_carrying.is_empty()
                    || facts.gains_power_ranged_and_spellcaster_atop_tower)
            {
                // The region it will enter, whether it lands atop a Tower and what it carries do
                // not reach this question, and each can decide whether a Spellcaster is near.
                return Err(GameError::UnsupportedMechanic(
                    "whether a minion that needs a Spellcaster enters disabled is unresolved"
                        .to_owned(),
                ));
            }
            let silenced = silenced && !facts.occupies_outer_squares;
            let disabled = (silenced || !facts.cannot_be_disabled)
                && !facts.occupies_outer_squares
                && ((facts.waterbound
                    && !subject.cells.iter().any(|cell| self.is_water_site(*cell)))
                    || (facts.outerbound && !Self::on_outer_square(subject.cells))
                    || view.disabled_atop(
                        (subject.region, subject.cells, subject.controller),
                        subject.incoming_site,
                    )
                    || (facts.landbound
                        && !subject.cells.iter().any(|cell| self.is_land_site(*cell)))
                    || (!silenced
                        && view.enters_without_spellcaster(
                            facts,
                            subject.controller,
                            subject.region,
                            subject.cells,
                        )));
            sources.push(StaticSource {
                instance_id: None,
                controller: subject.controller,
                region: subject.region,
                cells: subject.cells,
                facts,
                warded: Self::facts_start_warded(facts) && !silenced && !disabled,
                stealthed: facts.stealth && !silenced && !disabled,
                attacking: false,
                bear_or_site_dead: self.bear_or_site_dead(facts, subject.controller),
                abilities_lost: silenced || disabled,
            });
        }
        Ok(sources)
    }

    /// The power continuous effects add to `subject`. A minion about to enter is asked as
    /// if it already stood there: it is its own source and is counted by every count.
    pub(super) fn static_power_bonus(&self, subject: StaticSubject<'_>) -> Result<u16, GameError> {
        let mut bonus = 0_u16;
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                let StaticEffect::ModPower {
                    recipients,
                    amount,
                    per,
                } = effect
                else {
                    continue;
                };
                if Self::static_recipient(source, &recipients, subject)? {
                    let times = per
                        .as_ref()
                        .map_or(Ok(1), |per| self.static_count(source, per, subject))?;
                    bonus = u16::from(amount)
                        .checked_mul(times)
                        .and_then(|added| bonus.checked_add(added))
                        .ok_or(GameError::IllegalAction)?;
                }
            }
        }
        Ok(bonus)
    }

    fn static_recipient(
        source: StaticSource<'_>,
        recipients: &StaticRecipients,
        subject: StaticSubject<'_>,
    ) -> Result<bool, GameError> {
        match recipients {
            StaticRecipients::Source(_) => Ok(source.is(subject)),
            StaticRecipients::Query(cohort) => {
                Self::static_cohort_contains(source, cohort, subject)
            }
        }
    }

    /// Whether a continuous effect currently grants `keyword` to the minion `unit`. The
    /// grant is not printed on the recipient, so the recipient's Silence leaves it.
    ///
    /// # Errors
    ///
    /// Fails when a recipient query cannot be answered, which manifest validation rules out.
    pub(super) fn static_grants_keyword(
        &self,
        unit: &UnitPosition,
        keyword: StaticKeyword,
    ) -> Result<bool, GameError> {
        self.any_static_effect(unit, |source, effect, subject| match effect {
            StaticEffect::GrantKeyword {
                recipients,
                keyword: granted,
            } if *granted == keyword => Self::static_recipient(source, recipients, subject),
            _ => Ok(false),
        })
    }

    /// Whether a continuous effect currently forbids the minion `unit` from doing `act`.
    ///
    /// # Errors
    ///
    /// Fails when the unit is not a minion.
    pub(super) fn static_forbids(
        &self,
        unit: &UnitPosition,
        act: StaticAct,
    ) -> Result<bool, GameError> {
        self.any_static_effect(unit, |source, effect, subject| {
            Ok(
                matches!(effect, StaticEffect::Cannot { act: forbidden, .. } if *forbidden == act)
                    && source.is(subject),
            )
        })
    }

    /// Whether any continuous effect in the realm satisfies `matches` for the minion `unit`.
    fn any_static_effect(
        &self,
        unit: &UnitPosition,
        matches: impl Fn(StaticSource<'_>, &StaticEffect, StaticSubject<'_>) -> Result<bool, GameError>,
    ) -> Result<bool, GameError> {
        let CardFacts::Minion(unit_facts) =
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let subject = StaticSubject {
            instance_id: Some(&unit.card.instance_id),
            kind: UnitKind::Minion,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            minion: Some(unit_facts),
            incoming_site: None,
        };
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if matches(source, &effect, subject)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether the continuous control that `source` prints reaches the minion `unit`.
    pub(super) fn static_control_reaches(
        &self,
        source: &UnitPosition,
        unit: &UnitPosition,
    ) -> Result<bool, GameError> {
        let facts =
            |unit: &UnitPosition| match &self.rules.cards[usize::from(unit.card.card_id.0)].facts {
                CardFacts::Minion(facts) => Ok(facts),
                _ => Err(GameError::IllegalAction),
            };
        let (source_facts, unit_facts) = (facts(source)?, facts(unit)?);
        let Some(program) = source_facts.static_program.as_deref() else {
            return Ok(false);
        };
        let source = StaticSource {
            instance_id: Some(&source.card.instance_id),
            controller: source.controller,
            region: source.region,
            cells: Self::unit_occupied_cells(source),
            facts: source_facts,
            warded: source.warded,
            stealthed: source.stealthed,
            attacking: self.minion_is_attacking(&source.card.instance_id),
            bear_or_site_dead: false,
            abilities_lost: false,
        };
        let subject = StaticSubject {
            instance_id: Some(&unit.card.instance_id),
            kind: UnitKind::Minion,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            minion: Some(unit_facts),
            incoming_site: None,
        };
        for effect in &program.effects {
            if let StaticEffect::GainControl { recipients } = effect
                && Self::static_cohort_contains(source, recipients, subject)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What a counted continuous amount counts right now, relative to its source. A minion
    /// about to enter (`entering`) is counted where it will stand.
    fn static_count(
        &self,
        source: StaticSource<'_>,
        per: &StaticCount,
        entering: StaticSubject<'_>,
    ) -> Result<u16, GameError> {
        let count = match per {
            StaticCount::Cemetery { cemetery } => {
                // A minion being summoned from a cemetery has left it once it stands in the realm.
                let leaving = entering
                    .instance_id
                    .is_none()
                    .then_some(self.position.pending_cemetery_summon.as_ref())
                    .flatten()
                    .map(|pending| &pending.card_instance_id);
                let mut matching = 0_usize;
                for card in &self.position.players[super::seat_index(source.controller)].cemetery {
                    if leaving == Some(&card.instance_id) {
                        continue;
                    }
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
                    matching += usize::from(Self::static_cohort_contains(
                        source,
                        count,
                        StaticSubject {
                            instance_id: Some(&unit.card.instance_id),
                            kind: UnitKind::Minion,
                            controller: unit.controller,
                            region: unit.region,
                            cells: Self::unit_occupied_cells(unit),
                            minion: Some(facts),
                            incoming_site: None,
                        },
                    )?);
                }
                for (seat, player) in [Seat::North, Seat::South]
                    .into_iter()
                    .zip(&self.position.players)
                {
                    matching += usize::from(Self::static_cohort_contains(
                        source,
                        count,
                        StaticSubject {
                            instance_id: Some(&player.avatar.card.instance_id),
                            kind: UnitKind::Avatar,
                            controller: seat,
                            region: Region::Surface,
                            cells: std::slice::from_ref(&player.avatar.location),
                            minion: None,
                            incoming_site: None,
                        },
                    )?);
                }
                if entering.instance_id.is_none() {
                    matching += usize::from(Self::static_cohort_contains(source, count, entering)?);
                }
                matching
            }
            // Whose site is arriving, whether it replaces one and whether it is water do not
            // reach these counts.
            StaticCount::Sites { .. }
            | StaticCount::BodyOfWater { .. }
            | StaticCount::ConnectedLand { .. }
                if entering.incoming_site.is_some() =>
            {
                return Err(GameError::UnsupportedMechanic(
                    "a continuous site count while a site is entering is unresolved".to_owned(),
                ));
            }
            // A source about to enter is asked at the cell where it will stand.
            StaticCount::BodyOfWater { .. } => match source.cells {
                [cell] => self.body_of_water(*cell).len(),
                _ => return Err(GameError::IllegalAction),
            },
            StaticCount::ConnectedLand { .. } => match source.cells {
                [cell] => self.connected_land(*cell).len(),
                _ => return Err(GameError::IllegalAction),
            },
            StaticCount::Sites { sites } if sites.area == SiteDestinationArea::NearSource => {
                self.sites_near_cells(source.cells, *sites, source.controller)
            }
            StaticCount::Sites { sites } => self
                .site_destination_cells(*sites, source.controller)
                .into_iter()
                .filter(|cell| self.position.sites[cell.index()].is_some())
                .count(),
        };
        u16::try_from(count).map_err(|_| GameError::IllegalAction)
    }

    fn static_cohort_contains(
        source: StaticSource<'_>,
        cohort: &UnitCohort,
        subject: StaticSubject<'_>,
    ) -> Result<bool, GameError> {
        if cohort.exclude_source && source.is(subject) {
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
                    && Self::footprints_nearby(source.cells, subject.cells)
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
