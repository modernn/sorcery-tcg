//! Continuous effects read from card data.
//!
//! A continuous effect never resolves. Each time the engine computes a value that such an
//! effect can change, it asks every source in the realm that still has its abilities. The
//! legacy continuous facts are lowered into the same effects here, so there is one rule for
//! who is affected.

use super::{
    CardId, CardInstance, FightOrigin, Game, GameError, IdentityHash, PendingCombat,
    ResolutionContinuation, Seat, UnitKind, UnitPosition,
};
use crate::ability::{
    ControllerRelation, FreeSteps, RealmEdges, SiteAct, SiteDestinationArea, SourceSitesRelation,
    SpatialRelation, StaticAct, StaticBorder, StaticCondition, StaticCount, StaticEffect,
    StaticKeyword, StaticProgram, StaticRecipients, StaticSites, SubtypeName, UnitArea, UnitCohort,
};
use crate::board::{Cell, JoinedEdges, Location, Region};
use crate::facts::{CardFacts, MinionFacts};

/// Turns on which something a condition asks about last happened, by seat.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Moments {
    pub(super) life_lost: [Option<u64>; 2],
    /// The last two turns on which a minion of theirs died.
    pub(super) ally_died: [Vec<u64>; 2],
    /// The minions that died on that turn, when some card asks.
    pub(super) fallen: Option<(u64, Vec<IdentityHash>)>,
    /// Where the walk of the latest attacker began, until it declares an attack.
    pub(super) attack_start: Option<Cell>,
    /// The sites that had their first attack on that turn, when some card asks.
    pub(super) attacked_from: Option<(u64, Vec<IdentityHash>)>,
    /// What changes the price of a player's spells this turn.
    pub(super) deals: [super::spell_deals::SpellDeals; 2],
    /// The Barricades that break once the damage of this moment is dealt.
    pub(super) breaking: Vec<IdentityHash>,
    /// Who has been in a fight on that turn, when some card asks.
    pub(super) fought: Option<(u64, Vec<IdentityHash>)>,
}

impl Moments {
    pub(super) fn value(&self) -> Option<serde_json::Value> {
        (*self != Self::default()).then(|| {
            let mut value =
                serde_json::json!({"allyDied": self.ally_died, "lifeLost": self.life_lost});
            if let Some(fallen) = &self.fallen {
                value["fallen"] = serde_json::json!(fallen);
            }
            if !self.breaking.is_empty() {
                value["breaking"] = serde_json::json!(self.breaking);
            }
            if let Some(fought) = &self.fought {
                value["fought"] = serde_json::json!(fought);
            }
            if let Some(start) = &self.attack_start {
                value["attackStart"] = serde_json::json!(start);
            }
            if let Some(from) = &self.attacked_from {
                value["attackedFrom"] = serde_json::json!(from);
            }
            if self.deals != <[super::spell_deals::SpellDeals; 2]>::default() {
                value["spellDeals"] = serde_json::json!(
                    self.deals
                        .iter()
                        .map(super::spell_deals::SpellDeals::value)
                        .collect::<Vec<_>>()
                );
            }
            value
        })
    }
}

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

impl StaticSource<'_> {
    pub(super) fn instance_id(&self) -> Option<&IdentityHash> {
        self.instance_id
    }

    pub(super) fn bearer(&self) -> Option<&IdentityHash> {
        self.bearer
    }
}

/// A source of continuous effects: a card in the realm, or the minion about to enter.
#[derive(Clone, Copy)]
pub(super) struct StaticSource<'a> {
    instance_id: Option<&'a IdentityHash>,
    pub(super) controller: Seat,
    pub(super) region: Region,
    pub(super) cells: &'a [Cell],
    pub(super) program: Option<&'a StaticProgram>,
    /// Printed minion facts of a minion source, for the lowered legacy effects.
    facts: Option<&'a MinionFacts>,
    /// The source's card, unless it is a minion: some minions no such card can affect.
    card: Option<CardId>,
    /// Who carries the source.
    bearer: Option<&'a IdentityHash>,
    warded: bool,
    stealthed: bool,
    attacking: bool,
    /// Whether its controller's cemetery holds a site or a Bear, when its program asks.
    bear_or_site_dead: bool,
    /// Whether a condition about the board or the turn holds.
    condition_met: bool,
    abilities_lost: bool,
}

impl<'a> StaticSource<'a> {
    /// A card in the realm that is no minion.
    fn standing(
        card: &'a CardInstance,
        program: &'a StaticProgram,
        controller: Seat,
        region: Region,
        cells: &'a [Cell],
        bearer: Option<&'a IdentityHash>,
    ) -> Self {
        Self {
            instance_id: Some(&card.instance_id),
            controller,
            region,
            cells,
            program: Some(program),
            facts: None,
            card: Some(card.card_id),
            bearer,
            warded: false,
            stealthed: false,
            attacking: false,
            bear_or_site_dead: false,
            condition_met: false,
            abilities_lost: false,
        }
    }

    /// The authored effects whose program condition holds, then the lowered legacy ones.
    pub(super) fn effects(self) -> impl Iterator<Item = StaticEffect> + 'a {
        let authored = self
            .program
            .filter(|program| match &program.condition {
                None => true,
                Some(StaticCondition::SourceHasWard) => self.warded,
                Some(StaticCondition::SourceHasStealth) => self.stealthed,
                Some(StaticCondition::SourceAttacking) => self.attacking,
                Some(StaticCondition::CemeteryHasSiteOrBear) => self.bear_or_site_dead,
                Some(_) => self.condition_met,
            })
            .map_or(&[][..], |program| &program.effects);
        authored
            .iter()
            .cloned()
            .chain(self.facts.into_iter().flat_map(lowered_effects).flatten())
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
            untapped: false,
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
    /// Notes that a player lost life, when some card asks.
    pub(super) fn note_life_lost(&mut self, seat: Seat) {
        if self.rules.suppressors.moments {
            self.position.moments.life_lost[super::seat_index(seat)] =
                Some(self.position.turn_number);
        }
    }

    /// Notes which minion went to its owner's cemetery, when some card asks.
    pub(super) fn note_fallen(&mut self, instance_id: &IdentityHash) {
        if !self.rules.suppressors.fallen {
            return;
        }
        let turn = self.position.turn_number;
        match &mut self.position.moments.fallen {
            Some((when, fallen)) if *when == turn => fallen.push(instance_id.clone()),
            other => *other = Some((turn, vec![instance_id.clone()])),
        }
    }

    pub(super) fn died_this_turn(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .moments
            .fallen
            .as_ref()
            .is_some_and(|(turn, fallen)| {
                *turn == self.position.turn_number && fallen.contains(instance_id)
            })
    }

    /// The working sources of a rule that only a card or two have.
    pub(super) fn static_special(
        &self,
        wanted: crate::ability::StaticSpecial,
    ) -> Vec<StaticSource<'_>> {
        if !self.rules.suppressors.specials {
            return Vec::new();
        }
        let units = self
            .position
            .units
            .iter()
            .filter(|unit| {
                self.minion_facts_of(unit).static_program.is_some()
                    && !self.minion_abilities_lost(unit)
            })
            .map(|unit| self.suppressing_source(unit));
        self.standing_sources()
            .into_iter()
            .chain(units)
            .filter(|source| {
                source.program.is_some_and(|program| {
                    program.effects.iter().any(
                        |effect| matches!(effect, StaticEffect::Special { what } if *what == wanted),
                    )
                })
            })
            .collect()
    }

    /// Notes that a minion of this player died, when some card asks.
    pub(super) fn note_ally_died(&mut self, seat: Seat) {
        if !self.rules.suppressors.moments {
            return;
        }
        let turn = self.position.turn_number;
        let turns = &mut self.position.moments.ally_died[super::seat_index(seat)];
        if turns.last() != Some(&turn) {
            turns.push(turn);
        }
        if turns.len() > 2 {
            turns.remove(0);
        }
    }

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

    /// Nobody controls an artifact that lies loose.
    pub(super) fn is_loose_artifact(&self, source: StaticSource<'_>) -> bool {
        source.bearer.is_none()
            && source.card.is_some_and(|card| {
                matches!(
                    self.rules.cards[usize::from(card.0)].facts,
                    CardFacts::Artifact(_)
                )
            })
    }

    /// The sources that are no minions: avatars, sites, artifacts and Auras.
    pub(super) fn standing_sources(&self) -> Vec<StaticSource<'_>> {
        static CELLS: [Cell; Cell::ALL.len()] = Cell::ALL;
        let facts = |card: &CardInstance| &self.rules.cards[usize::from(card.card_id.0)].facts;
        let mut sources = Vec::new();
        for (seat, player) in [Seat::North, Seat::South]
            .into_iter()
            .zip(&self.position.players)
        {
            if let CardFacts::Avatar(avatar) = facts(&player.avatar.card)
                && let Some(program) = avatar.static_program.as_deref()
            {
                let cells = std::slice::from_ref(&player.avatar.location);
                let card = &player.avatar.card;
                sources.push(StaticSource::standing(
                    card,
                    program,
                    seat,
                    Region::Surface,
                    cells,
                    None,
                ));
            }
        }
        for (index, site) in self.position.sites.iter().enumerate() {
            if let Some(site) = site
                && let CardFacts::Site(printed) = facts(&site.card)
                && let Some(program) = printed.static_program.as_deref()
                && !self.site_abilities_lost(CELLS[index])
            {
                let cells = std::slice::from_ref(&CELLS[index]);
                sources.push(StaticSource::standing(
                    &site.card,
                    program,
                    site.controller,
                    Region::Surface,
                    cells,
                    None,
                ));
            }
        }
        for artifact in &self.position.artifacts {
            if let CardFacts::Artifact(printed) = facts(&artifact.card)
                && let Some(program) = printed.static_program.as_deref()
                && self.artifact_source_active(artifact)
                && let Ok(location) = self.artifact_location(artifact)
            {
                let bearer = artifact.bearer();
                sources.push(StaticSource::standing(
                    &artifact.card,
                    program,
                    bearer.map_or(artifact.card.owner, super::UnitTarget::seat),
                    location.region,
                    std::slice::from_ref(&CELLS[location.cell.index()]),
                    bearer.map(super::UnitTarget::instance_id),
                ));
            }
        }
        for aura in &self.position.auras {
            if let CardFacts::Aura(printed) = facts(&aura.card)
                && let Some(program) = printed.static_program.as_deref()
            {
                let controller = aura.controller;
                sources.push(StaticSource::standing(
                    &aura.card,
                    program,
                    controller,
                    Region::Surface,
                    &aura.cells,
                    None,
                ));
            }
        }
        for source in &mut sources {
            source.condition_met = self.condition_holds(source);
        }
        sources
    }

    /// Whether the condition of a source that asks about the board or the turn holds.
    fn condition_holds(&self, source: &StaticSource<'_>) -> bool {
        let Some(condition) = source
            .program
            .and_then(|program| program.condition.as_ref())
            .filter(|condition| condition.asks_position())
        else {
            return false;
        };
        let seat = source.controller;
        let index = super::seat_index(seat);
        let turn = self.position.turn_number;
        let units = || {
            self.position.units.iter().map(|unit| {
                (
                    &unit.card,
                    unit.controller,
                    unit.region,
                    Self::unit_occupied_cells(unit),
                    unit.warded,
                )
            })
        };
        let avatars = || {
            [Seat::North, Seat::South]
                .into_iter()
                .zip(&self.position.players)
                .map(|(seat, player)| {
                    let avatar = &player.avatar;
                    (
                        &avatar.card,
                        seat,
                        Region::Surface,
                        std::slice::from_ref(&avatar.location),
                        false,
                    )
                })
        };
        // Steps from the own edge, the nearest row being 0.
        let steps = |cell: Cell| match seat {
            Seat::North => 3 - cell.rank_index(),
            Seat::South => cell.rank_index(),
        };
        let forward = |cells: &[Cell]| cells.iter().map(|cell| steps(*cell)).max().unwrap_or(0);
        let named = |card: &CardInstance, name: &str| {
            self.rules.cards[usize::from(card.card_id.0)].id == name
        };
        match condition {
            StaticCondition::EnemyTurn => self.position.active_seat != seat,
            StaticCondition::LostLifeThisTurn => {
                self.position.moments.life_lost[index] == Some(turn)
            }
            StaticCondition::AllyDiedLastEnemyTurn => {
                // Turns alternate; on the opponent's own turn their last one is two back.
                let back = if self.position.active_seat == seat {
                    1
                } else {
                    2
                };
                turn.checked_sub(back)
                    .is_some_and(|last| self.position.moments.ally_died[index].contains(&last))
            }
            StaticCondition::AloneFurthestForward => {
                let own = forward(source.cells);
                units()
                    .chain(avatars())
                    .all(|(card, controller, _, cells, _)| {
                        controller != seat
                            || source.instance_id == Some(&card.instance_id)
                            || forward(cells) < own
                    })
            }
            StaticCondition::NoEnemyHere => {
                !units()
                    .chain(avatars())
                    .any(|(_, controller, region, cells, _)| {
                        controller != seat
                            && region == source.region
                            && cells.iter().any(|cell| source.cells.contains(cell))
                    })
            }
            StaticCondition::NoAlliedWardAdjacent => {
                !units().any(|(_, controller, region, cells, warded)| {
                    warded
                        && controller == seat
                        && region == source.region
                        && Self::footprints_here_or_bordering(source.cells, cells)
                }) && !Cell::ALL.into_iter().any(|cell| {
                    source.region != Region::Void
                        && self.position.sites[cell.index()]
                            .as_ref()
                            .is_some_and(|site| site.warded && site.controller == seat)
                        && Self::footprints_here_or_bordering(source.cells, &[cell])
                })
            }
            StaticCondition::BearerIsMinion => source
                .bearer
                .is_some_and(|bearer| units().any(|(card, ..)| card.instance_id == *bearer)),
            StaticCondition::AnyCemeteryHas(name) => self
                .position
                .players
                .iter()
                .flat_map(|player| &player.cemetery)
                .any(|card| named(card, name)),
            StaticCondition::OwnBackRowAwayFrom(names) => {
                source.cells.iter().any(|cell| steps(*cell) == 0)
                    && !units().chain(avatars()).any(|(card, _, region, cells, _)| {
                        region == source.region
                            && Self::footprints_nearby(source.cells, cells)
                            && names.iter().any(|name| named(card, name))
                    })
            }
            StaticCondition::SourceHasWard
            | StaticCondition::SourceHasStealth
            | StaticCondition::SourceAttacking
            | StaticCondition::CemeteryHasSiteOrBear => false,
        }
    }

    /// The minion as a source whose abilities work.
    pub(super) fn suppressing_source<'a>(&'a self, unit: &'a UnitPosition) -> StaticSource<'a> {
        let facts = self.minion_facts_of(unit);
        let mut source = StaticSource {
            instance_id: Some(&unit.card.instance_id),
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            program: facts.static_program.as_deref(),
            facts: Some(facts),
            card: None,
            bearer: None,
            warded: unit.warded,
            stealthed: unit.stealthed,
            attacking: self.minion_is_attacking(&unit.card.instance_id),
            bear_or_site_dead: self.bear_or_site_dead(facts, unit.controller),
            condition_met: false,
            abilities_lost: false,
        };
        source.condition_met = self.condition_holds(&source);
        source
    }

    /// Every source of continuous effects as `subject` sees the realm: the minions in it
    /// and, when `subject` is a minion about to enter, that minion where it will stand.
    pub(super) fn static_sources<'a>(
        &'a self,
        subject: StaticSubject<'a>,
    ) -> Result<Vec<StaticSource<'a>>, GameError> {
        let mut sources = self.standing_sources();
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
                abilities_lost: self.minion_abilities_lost(unit),
                ..self.suppressing_source(unit)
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
            let mut source = StaticSource {
                instance_id: None,
                controller: subject.controller,
                region: subject.region,
                cells: subject.cells,
                program: facts.static_program.as_deref(),
                facts: Some(facts),
                card: None,
                bearer: None,
                warded: Self::facts_start_warded(facts) && !silenced && !disabled,
                stealthed: facts.stealth && !silenced && !disabled,
                attacking: false,
                bear_or_site_dead: self.bear_or_site_dead(facts, subject.controller),
                condition_met: false,
                abilities_lost: silenced || disabled,
            };
            source.condition_met = self.condition_holds(&source);
            sources.push(source);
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
                if self.static_recipient(source, &recipients, subject)? {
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

    pub(super) fn static_recipient(
        &self,
        source: StaticSource<'_>,
        recipients: &StaticRecipients,
        subject: StaticSubject<'_>,
    ) -> Result<bool, GameError> {
        if source.card.is_some_and(|card| {
            self.shielded_from(card, (subject.region, subject.cells, subject.controller))
        }) {
            return Ok(false);
        }
        match recipients {
            StaticRecipients::Source(_) => Ok(source.is(subject)),
            StaticRecipients::Bearer(_) => {
                Ok(source.bearer.is_some() && source.bearer == subject.instance_id)
            }
            StaticRecipients::Query(cohort) => self.static_cohort_contains(source, cohort, subject),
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
                ..
            } if *granted == keyword => self.static_recipient(source, recipients, subject),
            _ => Ok(false),
        })
    }

    /// Whether a card that is no minion makes the minion a Spellcaster of every element. Asked
    /// while working out who is disabled, so no minion can be the source.
    pub(super) fn standing_card_makes_spellcaster(&self, unit: &UnitPosition) -> bool {
        let subject = StaticSubject {
            instance_id: Some(&unit.card.instance_id),
            kind: UnitKind::Minion,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            minion: Some(self.minion_facts_of(unit)),
            incoming_site: None,
        };
        self.standing_sources().into_iter().any(|source| {
            source.effects().any(|effect| {
                matches!(effect, StaticEffect::GrantKeyword {
                    ref recipients,
                    keyword: StaticKeyword::Spellcaster,
                    ..
                // Manifest validation rules out an unanswerable recipient query.
                } if self.static_recipient(source, recipients, subject).unwrap_or(false))
            })
        })
    }

    /// Whether a minion about to be summoned underground there would have Burrowing at once.
    pub(super) fn summoned_with_burrowing(&self, minion: &MinionFacts, cells: &[Cell]) -> bool {
        let subject = StaticSubject {
            instance_id: None,
            kind: UnitKind::Minion,
            // Manifest validation allows only recipients of any controller here.
            controller: Seat::North,
            region: Region::Underground,
            cells,
            minion: Some(minion),
            incoming_site: None,
        };
        self.standing_sources().into_iter().any(|source| {
            source.effects().any(|effect| {
                matches!(effect, StaticEffect::GrantKeyword {
                    ref recipients,
                    while_summoned: true,
                    ..
                } if self.static_recipient(source, recipients, subject).unwrap_or(false))
            })
        })
    }

    /// How much power continuous effects take from `subject`, after everything that adds to it.
    pub(super) fn static_power_loss(&self, subject: StaticSubject<'_>) -> Result<u16, GameError> {
        let mut loss = 0_u16;
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if let StaticEffect::LosePower { recipients, amount } = &effect
                    && self.static_recipient(source, recipients, subject)?
                {
                    loss = loss.saturating_add(u16::from(*amount));
                }
            }
        }
        Ok(loss)
    }

    /// Whether a continuous effect takes the printed power of `subject` away.
    pub(super) fn static_no_power(&self, subject: StaticSubject<'_>) -> Result<bool, GameError> {
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if let StaticEffect::NoPower { recipients } = &effect
                    && self.static_recipient(source, recipients, subject)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The steps continuous effects add to a unit's Movement.
    pub(super) fn static_movement_bonus(
        &self,
        subject: StaticSubject<'_>,
    ) -> Result<u16, GameError> {
        let mut bonus = 0_u16;
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if let StaticEffect::ModMovement { recipients, amount } = &effect
                    && self.static_recipient(source, recipients, subject)?
                {
                    bonus += u16::from(*amount);
                }
            }
        }
        Ok(bonus)
    }

    /// The longest Ranged a continuous effect gives the unit.
    pub(super) fn static_ranged_steps(&self, subject: StaticSubject<'_>) -> Option<u8> {
        // Manifest validation rules out an unanswerable recipient query.
        self.static_sources(subject)
            .ok()?
            .into_iter()
            .flat_map(|source| source.effects().map(move |effect| (source, effect)))
            .filter_map(|(source, effect)| match effect {
                StaticEffect::GrantRanged { recipients, steps }
                    if self
                        .static_recipient(source, &recipients, subject)
                        .unwrap_or(false) =>
                {
                    Some(steps)
                }
                _ => None,
            })
            .max()
    }

    /// A minion in the realm as a continuous effect sees it.
    pub(super) fn minion_subject<'a>(
        unit: &'a UnitPosition,
        facts: &'a MinionFacts,
    ) -> StaticSubject<'a> {
        StaticSubject {
            instance_id: Some(&unit.card.instance_id),
            kind: UnitKind::Minion,
            controller: unit.controller,
            region: unit.region,
            cells: Self::unit_occupied_cells(unit),
            minion: Some(facts),
            incoming_site: None,
        }
    }

    /// Whether a continuous effect currently forbids the minion `unit` from doing `act`.
    ///
    /// # Errors
    ///
    /// Fails when a recipient query cannot be answered, which manifest validation rules out.
    pub(super) fn static_forbids(
        &self,
        unit: &UnitPosition,
        act: StaticAct,
    ) -> Result<bool, GameError> {
        self.static_cannot(Self::minion_subject(unit, self.minion_facts_of(unit)), act)
    }

    /// Whether the minion can't go under water or come up from it, whoever makes it.
    pub(super) fn held_between_levels(&self, index: usize) -> bool {
        // Manifest validation rules out an unanswerable recipient query.
        self.static_forbids(&self.position.units[index], StaticAct::SubmergeOrSurface)
            .unwrap_or(false)
    }

    /// The same for any unit.
    pub(super) fn static_cannot(
        &self,
        subject: StaticSubject<'_>,
        act: StaticAct,
    ) -> Result<bool, GameError> {
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if let StaticEffect::Cannot {
                    act: forbidden,
                    recipients,
                } = &effect
                    && *forbidden == act
                    && self.static_recipient(source, recipients, subject)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The same for an Avatar or a minion in a fight.
    pub(super) fn combatant_cannot(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
        act: StaticAct,
    ) -> Result<bool, GameError> {
        if kind == UnitKind::Avatar {
            return self.static_cannot(self.avatar_subject(seat), act);
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        self.static_forbids(unit, act)
    }

    /// An Avatar as a continuous effect sees it.
    pub(super) fn avatar_subject(&self, seat: Seat) -> StaticSubject<'_> {
        let avatar = &self.position.players[super::seat_index(seat)].avatar;
        StaticSubject {
            instance_id: Some(&avatar.card.instance_id),
            kind: UnitKind::Avatar,
            controller: seat,
            region: Region::Surface,
            cells: std::slice::from_ref(&avatar.location),
            minion: None,
            incoming_site: None,
        }
    }

    /// Whether a continuous effect keeps the site on `cell` from being attacked.
    pub(super) fn site_cannot_be_attacked(&self, cell: Cell) -> bool {
        // No source here is about to enter, so any Avatar sees the same ones.
        let Ok(sources) = self.static_sources(self.avatar_subject(Seat::North)) else {
            return false;
        };
        sources.into_iter().any(|source| {
            // A site is attacked on its surface, which is not near anything below or in the void.
            source.region == Region::Surface
                && source.effects().any(|effect| match effect {
                    StaticEffect::SitesCannot {
                        act: SiteAct::BeAttacked,
                        sites: StaticSites::Source,
                    } => source.cells.contains(&cell),
                    StaticEffect::SitesCannot {
                        act: SiteAct::BeAttacked,
                        sites: StaticSites::NearSource,
                    } => Self::footprints_nearby(source.cells, std::slice::from_ref(&cell)),
                    _ => false,
                })
        })
    }

    /// Whether a step in the minion's own move costs it nothing.
    pub(super) fn step_is_free(
        &self,
        unit: &UnitPosition,
        from: (Region, &[Cell]),
        to: (Region, &[Cell]),
    ) -> Result<bool, GameError> {
        let subject = StaticSubject {
            region: from.0,
            cells: from.1,
            ..Self::minion_subject(unit, self.minion_facts_of(unit))
        };
        let wet = |(region, cells): (Region, &[Cell])| {
            matches!(region, Region::Surface | Region::Underwater)
                && cells.iter().all(|cell| self.is_water_site(*cell))
        };
        let empty = |(region, cells): (Region, &[Cell])| {
            region != Region::Void
                && cells.iter().all(|cell| {
                    self.is_land_site(*cell)
                        && !self.position.units.iter().any(|other| {
                            other.card.instance_id != unit.card.instance_id
                                && Self::unit_occupies_cell(other, *cell)
                        })
                        && !self
                            .position
                            .players
                            .iter()
                            .any(|player| player.avatar.location == *cell)
                })
        };
        for source in self.static_sources(subject)? {
            for effect in source.effects() {
                if let StaticEffect::FreeSteps {
                    recipients,
                    between,
                } = &effect
                    && match between {
                        FreeSteps::Water => wet(from) && wet(to),
                        FreeSteps::EmptyLand => empty(from) && empty(to),
                        FreeSteps::Sideways => {
                            from.1 != to.1 && from.1[0].rank_index() == to.1[0].rank_index()
                        }
                    }
                    && self.static_recipient(source, recipients, subject)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The edges continuous effects join for this unit's movement.
    pub(super) fn static_joined_edges(&self, subject: StaticSubject<'_>) -> JoinedEdges {
        let mut joined = JoinedEdges::default();
        // Manifest validation rules out an unanswerable recipient query.
        for source in self.static_sources(subject).unwrap_or_default() {
            for effect in source.effects() {
                if let StaticEffect::JoinedEdges { recipients, edges } = &effect
                    && self
                        .static_recipient(source, recipients, subject)
                        .unwrap_or(false)
                {
                    joined.top_bottom |= *edges != RealmEdges::Sides;
                    joined.sides |= *edges != RealmEdges::TopBottom;
                }
            }
        }
        joined
    }

    /// The squares further away that count as adjacent to `current` for a step into `region`.
    pub(super) fn linked_cells(&self, current: Location, region: Region, seat: Seat) -> Vec<Cell> {
        let mut linked = Vec::new();
        if (current.region == Region::Void) != (region == Region::Void) {
            for source in self.standing_sources() {
                if !source
                    .effects()
                    .any(|effect| matches!(effect, StaticEffect::LinkedToVoid {}))
                {
                    continue;
                }
                if region == Region::Void && source.cells.contains(&current.cell) {
                    linked.extend(Cell::ALL);
                } else if region != Region::Void {
                    linked.extend(source.cells);
                }
            }
        } else if region != Region::Void {
            for link in &self.position.site_links {
                if link.seat.is_none_or(|whose| whose == seat) && link.cells.contains(&current.cell)
                {
                    linked.extend(&link.cells);
                }
            }
        }
        linked.retain(|cell| *cell != current.cell);
        linked.sort_unstable();
        linked.dedup();
        linked
    }

    /// Whether a site closes the border between two squares to a unit of `seat` on the ground.
    pub(super) fn border_closed(&self, from: Cell, to: Cell, seat: Seat) -> bool {
        self.standing_sources().into_iter().any(|source| {
            source.effects().any(|effect| {
                let StaticEffect::NoCrossing { border, controller } = effect else {
                    return false;
                };
                let whose = match controller {
                    ControllerRelation::Any => true,
                    ControllerRelation::Allied => source.controller == seat,
                    ControllerRelation::Enemy => source.controller != seat,
                };
                let crosses = source.cells.iter().any(|cell| match border {
                    StaticBorder::IntoSource => to == *cell && from != *cell,
                    StaticBorder::AheadOfSource => {
                        let ahead = match source.controller {
                            Seat::North => cell.rank_index() - 1,
                            Seat::South => cell.rank_index() + 1,
                        };
                        let other = if from == *cell {
                            to
                        } else if to == *cell {
                            from
                        } else {
                            return false;
                        };
                        other.file_index() == cell.file_index() && other.rank_index() == ahead
                    }
                });
                whose
                    && crosses
                    && !source.card.is_some_and(|card| {
                        let cells = std::slice::from_ref(&from);
                        self.shielded_from(card, (Region::Surface, cells, seat))
                    })
            })
        })
    }

    /// Whether a continuous effect keeps the minion from taking this step of its own.
    pub(super) fn own_step_forbidden(
        &self,
        unit: &UnitPosition,
        from: (Region, &[Cell]),
        to: (Region, &[Cell]),
    ) -> Result<bool, GameError> {
        let standing = Self::minion_subject(unit, self.minion_facts_of(unit));
        let at = |(region, cells)| StaticSubject {
            region,
            cells,
            ..standing
        };
        let between_levels = matches!(
            (from.0, to.0),
            (Region::Surface, Region::Underwater) | (Region::Underwater, Region::Surface)
        );
        if between_levels && self.static_cannot(at(from), StaticAct::SubmergeOrSurface)? {
            return Ok(true);
        }
        for source in self.static_sources(standing)? {
            for effect in source.effects() {
                if let StaticEffect::Cannot {
                    act: StaticAct::Leave,
                    recipients,
                } = &effect
                    && self.static_recipient(source, recipients, at(from))?
                    && !self.static_recipient(source, recipients, at(to))?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether any continuous effect in the realm satisfies `matches` for the minion `unit`.
    pub(super) fn any_static_effect(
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
            program: Some(program),
            facts: Some(source_facts),
            card: None,
            bearer: None,
            warded: source.warded,
            stealthed: source.stealthed,
            attacking: self.minion_is_attacking(&source.card.instance_id),
            bear_or_site_dead: false,
            condition_met: false,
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
                && self.static_cohort_contains(source, recipients, subject)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What a counted continuous amount counts right now, relative to its source. A minion
    /// about to enter (`entering`) is counted where it will stand.
    pub(super) fn static_count(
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
                            incoming_site: None,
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
                            incoming_site: None,
                        },
                    )?);
                }
                if entering.instance_id.is_none() {
                    matching += usize::from(self.static_cohort_contains(source, count, entering)?);
                }
                matching
            }
            // Whose site is arriving, whether it replaces one and whether it is water do not
            // reach these counts.
            StaticCount::Sites { .. }
            | StaticCount::SourceSites { .. }
            | StaticCount::Voids { .. }
            | StaticCount::BodyOfWater { .. }
            | StaticCount::ConnectedLand { .. }
                if entering.incoming_site.is_some() =>
            {
                return Err(GameError::UnsupportedMechanic(
                    "a continuous site count while a site is entering is unresolved".to_owned(),
                ));
            }
            StaticCount::SourceSites { source_sites } => {
                let reached = |cell: &Cell| {
                    let here = std::slice::from_ref(cell);
                    match source_sites.relation {
                        SourceSitesRelation::Adjacent => {
                            Self::footprints_here_or_bordering(source.cells, here)
                        }
                        SourceSitesRelation::Nearby => Self::footprints_nearby(source.cells, here),
                    }
                };
                Cell::ALL
                    .into_iter()
                    .filter(reached)
                    .filter(|cell| {
                        let Some(site) = &self.position.sites[cell.index()] else {
                            // Rubble is a site too, without any element.
                            return source_sites.element.is_none()
                                && self.surface_location_exists(*cell);
                        };
                        let CardFacts::Site(facts) =
                            &self.rules.cards[usize::from(site.card.card_id.0)].facts
                        else {
                            return false;
                        };
                        source_sites.element.is_none_or(|element| {
                            self.effective_site_affinity(*cell, facts.affinity)
                                [element.element().index()]
                                > 0
                        })
                    })
                    .count()
            }
            StaticCount::Wards { .. } => {
                let units = self.position.units.iter().filter(|unit| unit.warded);
                let sites = self.position.sites.iter().flatten();
                // A minion about to enter isn't in the realm, and prints no Ward of its own.
                units.count() + sites.filter(|site| site.warded).count()
            }
            StaticCount::Voids { .. } => Cell::ALL
                .into_iter()
                .filter(|cell| {
                    !self.surface_location_exists(*cell)
                        && source
                            .cells
                            .iter()
                            .any(|own| own.rank_index() == cell.rank_index())
                })
                .count(),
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
        &self,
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
            _ if self.is_loose_artifact(source) => return Ok(false),
            ControllerRelation::Allied if allied => {}
            ControllerRelation::Enemy if !allied => {}
            ControllerRelation::Allied | ControllerRelation::Enemy => return Ok(false),
        }
        let shares = |cells: &[Cell]| cells.iter().any(|cell| subject.cells.contains(cell));
        let in_area = match (cohort.area, cohort.relation) {
            (UnitArea::Source, Some(SpatialRelation::Nearby)) => {
                source.region == subject.region
                    && Self::footprints_nearby(source.cells, subject.cells)
            }
            (UnitArea::Source, Some(SpatialRelation::Adjacent)) => {
                source.region == subject.region
                    && Self::footprints_here_or_bordering(source.cells, subject.cells)
            }
            (UnitArea::Source, Some(SpatialRelation::Here)) => {
                source.region == subject.region && shares(source.cells)
            }
            // Atop or below the same site, Rubble included.
            (UnitArea::Source, Some(SpatialRelation::SourceSite)) => {
                subject.region != Region::Void && shares(source.cells)
            }
            (UnitArea::SitesNearSource, None) => {
                subject.region != Region::Void
                    && Self::footprints_nearby(source.cells, subject.cells)
            }
            (UnitArea::SourceBodyOfWater, None) => {
                subject.region != Region::Void
                    && source.cells.iter().any(|cell| {
                        let water = self.body_of_water(*cell);
                        subject.cells.iter().any(|cell| water.contains(cell))
                    })
            }
            (UnitArea::AboveSource, None) => {
                matches!(source.region, Region::Underground | Region::Underwater)
                    && subject.region == Region::Surface
                    && shares(source.cells)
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
