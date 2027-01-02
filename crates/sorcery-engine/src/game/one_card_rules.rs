//! Continuous rules that only a card or two have: what a site is safe from, where projectiles
//! stop, and who can't come in.

use super::statics::StaticSource;
use super::{
    CardFacts, CardId, Cell, Element, Game, GameError, IdentityHash, OutcomeLog, Region, Seat,
    Thresholds, UnitDamageSource, UnitKind, UnitPosition, UnitTarget, json, seat_index,
};
use crate::ability::StaticSpecial;
use crate::deck::Rarity;

impl Game {
    /// Whether nothing moves, destroys or modifies the site now.
    pub(super) fn site_is_fixed(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
                ) && !self.site_abilities_lost(cell)
                    || self.site_is_kept(cell)
            })
    }

    /// Whether a minion at the site keeps it as it is. What floods or silences sites asks this
    /// before anything knows which abilities work, so only what was put on the minion itself
    /// counts against it here.
    pub(super) fn site_is_kept(&self, cell: Cell) -> bool {
        self.rules.suppressors.specials
            && self.position.units.iter().any(|unit| {
                Self::unit_occupies_cell(unit, cell)
                    && unit.region != Region::Void
                    && !unit.disabled_until_damaged
                    && unit.disable_effects.is_empty()
                    && self
                        .minion_facts_of(unit)
                        .static_program
                        .as_deref()
                        .is_some_and(|program| program.has_special(StaticSpecial::FixOwnSite))
            })
    }

    /// Whether the site survives being destroyed by this source.
    pub(super) fn site_destruction_barred(&self, cell: Cell, source: &IdentityHash) -> bool {
        if self.site_is_fixed(cell) {
            return true;
        }
        let keepers = self.static_special(StaticSpecial::SpareNearSites);
        if keepers.is_empty() {
            return false;
        }
        let by = self.seat_behind(source);
        keepers.iter().any(|keeper| {
            keeper.controller != by
                && keeper.region == Region::Surface
                && Self::footprints_nearby(keeper.cells, &[cell])
        })
    }

    /// Whose doing an effect of this card is: whoever controls it, else whoever owned it when it
    /// died, else the player whose turn it is, as for a Magic that is resolving.
    fn seat_behind(&self, source: &IdentityHash) -> Seat {
        let seats = [Seat::North, Seat::South];
        let position = &self.position;
        seats
            .into_iter()
            .find(|seat| position.players[seat_index(*seat)].avatar.card.instance_id == *source)
            .or_else(|| {
                let unit = position.units.iter();
                unit.clone()
                    .find(|unit| unit.card.instance_id == *source)
                    .map(|unit| unit.controller)
            })
            .or_else(|| {
                let aura = position.auras.iter();
                aura.clone()
                    .find(|aura| aura.card.instance_id == *source)
                    .map(|aura| aura.controller)
            })
            .or_else(|| {
                let sites = position.sites.iter().flatten();
                sites
                    .clone()
                    .find(|site| site.card.instance_id == *source)
                    .map(|site| site.controller)
            })
            .or_else(|| {
                seats.into_iter().find(|seat| {
                    position.players[seat_index(*seat)]
                        .cemetery
                        .iter()
                        .any(|card| card.instance_id == *source)
                })
            })
            .unwrap_or(position.active_seat)
    }

    /// Whether a projectile shot by this seat stops before it enters the square.
    pub(super) fn projectile_kept_out(&self, cell: Cell, region: Region, seat: Seat) -> bool {
        self.static_special(StaticSpecial::StopProjectiles)
            .iter()
            .any(|site| site.cells.contains(&cell))
            || self.projectile_denied(cell, region, seat)
    }

    /// Whether an enemy there stops every projectile of this seat, those that would leave from
    /// its square too.
    pub(super) fn projectile_denied(&self, cell: Cell, region: Region, seat: Seat) -> bool {
        self.static_special(StaticSpecial::StopEnemyProjectiles)
            .iter()
            .any(|minion| {
                minion.controller != seat && minion.region == region && minion.cells.contains(&cell)
            })
    }

    /// Whether an ally at this site lets none of its other allies in.
    pub(super) fn ally_kept_out(&self, cell: Cell, seat: Seat) -> bool {
        self.static_special(StaticSpecial::BarAllies)
            .iter()
            .any(|minion| minion.controller == seat && minion.cells.contains(&cell))
    }

    /// Whether no minion of this seat can be summoned to any of these squares.
    pub(super) fn summon_kept_out(&self, cells: &[Cell], seat: Seat) -> bool {
        if !self.rules.suppressors.specials {
            return false;
        }
        cells.iter().any(|cell| self.ally_kept_out(*cell, seat))
            || self
                .static_special(StaticSpecial::BarSummonsAhead)
                .iter()
                .any(|site| {
                    site.cells.iter().any(|at| {
                        let ahead = match site.controller {
                            Seat::North => at.rank_index().checked_sub(1),
                            Seat::South => Some(at.rank_index() + 1),
                        };
                        cells.iter().any(|cell| {
                            cell == at
                                || cell.file_index() == at.file_index()
                                    && Some(cell.rank_index()) == ahead
                        })
                    })
                })
    }

    /// Whether a minion in the void can't step onto this square's site.
    pub(super) fn void_exit_closed(&self, cell: Cell) -> bool {
        self.static_special(StaticSpecial::BarVoidExit)
            .iter()
            .any(|site| {
                site.cells
                    .iter()
                    .any(|at| at == &cell || self.connected_land(*at).contains(&cell))
            })
    }

    /// Whether an ally near the minion keeps it from being submerged.
    pub(super) fn minion_stays_dry(&self, unit: &UnitPosition) -> bool {
        self.static_special(StaticSpecial::KeepNearAlliesDry)
            .iter()
            .any(|ally| {
                ally.controller == unit.controller
                    && ally.region == unit.region
                    && Self::footprints_nearby(ally.cells, Self::unit_occupied_cells(unit))
            })
    }

    /// Notes where the attacker's walk began, when some card asks.
    pub(super) fn note_attack_start(&mut self, cell: Cell) {
        if self.rules.suppressors.specials {
            self.position.moments.attack_start = Some(cell);
        }
    }

    /// Whether the attack being declared is the first this turn from a site whose first attack
    /// can't be defended. From then on it has had its first.
    pub(super) fn claim_undefended_attack(&mut self) -> bool {
        let Some(start) = self.position.moments.attack_start.take() else {
            return false;
        };
        if self
            .static_special(StaticSpecial::UndefendedFirstAttack)
            .iter()
            .all(|site| !site.cells.contains(&start))
        {
            return false;
        }
        let Some(site) = &self.position.sites[start.index()] else {
            return false;
        };
        let site = site.card.instance_id.clone();
        let turn = self.position.turn_number;
        match &mut self.position.moments.attacked_from {
            Some((when, sites)) if *when == turn => {
                if sites.contains(&site) {
                    return false;
                }
                sites.push(site);
            }
            other => *other = Some((turn, vec![site])),
        }
        true
    }
}

/// What was printed on cards, and whom forced moves leave alone.
impl Game {
    /// Whether nothing but a Ward changes the minion: no mark, keyword, power, silence or disable.
    pub(super) fn minion_is_unchangeable(&self, unit: &UnitPosition) -> bool {
        unit.rings_realm || self.prints_special(unit, StaticSpecial::Unchangeable)
    }

    fn prints_special(&self, unit: &UnitPosition, wanted: StaticSpecial) -> bool {
        self.rules.suppressors.specials
            && self
                .minion_facts_of(unit)
                .static_program
                .as_deref()
                .is_some_and(|program| program.has_special(wanted))
    }

    /// The card's printed rarity; an Avatar has none.
    fn card_rarity(&self, card: CardId) -> Option<Rarity> {
        match &self.rules.cards[usize::from(card.0)].facts {
            CardFacts::Avatar(_) => None,
            CardFacts::Minion(facts) => facts.rarity,
            CardFacts::Magic(facts) => facts.rarity,
            CardFacts::Aura(facts) => facts.rarity,
            CardFacts::Artifact(facts) => facts.rarity,
            CardFacts::Site(facts) => facts.rarity,
        }
    }

    /// Whether this Ordinary card can't target or damage the minion.
    pub(super) fn minion_shuns(&self, card: CardId, instance_id: &IdentityHash) -> bool {
        self.rules.suppressors.specials
            && self.card_rarity(card) == Some(Rarity::Ordinary)
            && self.position.units.iter().any(|unit| {
                unit.card.instance_id == *instance_id
                    && self.prints_special(unit, StaticSpecial::ShunOrdinary)
                    && !self.minion_abilities_lost(unit)
            })
    }

    /// Whether the Spellcaster is one for other spells than this one only. On a tower, or beside
    /// a card that makes it a Spellcaster, it is one for every spell.
    pub(super) fn caster_refuses(
        &self,
        caster: &IdentityHash,
        thresholds: Thresholds,
        rarity: Option<Rarity>,
    ) -> bool {
        if !self.rules.suppressors.specials {
            return false;
        }
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *caster
                && (self.prints_special(unit, StaticSpecial::CastAllButFire)
                    && thresholds.get(Element::Fire) > 0
                    || self.prints_special(unit, StaticSpecial::CastAllButOrdinary)
                        && rarity == Some(Rarity::Ordinary))
                && !self.standing_card_makes_spellcaster(unit)
        })
    }

    /// Whether an effect of this player's card can't move the unit: an ally near it prevents that.
    pub(super) fn steadied_against(&self, target: &UnitTarget, by: Seat) -> bool {
        if target.seat() == by || !self.rules.suppressors.specials {
            return false;
        }
        let (Ok(place), Ok(cells)) = (
            self.unit_target_location(target),
            self.unit_target_occupied_cells(target),
        ) else {
            return false;
        };
        self.static_special(StaticSpecial::HoldNearAllies)
            .iter()
            .any(|ally| {
                ally.controller == target.seat()
                    && ally.region == place.region
                    && Self::footprints_nearby(ally.cells, &cells)
            })
    }

    /// Whether something keeps the unit from being moved there by an effect of `source`.
    pub(super) fn forced_move_barred(
        &self,
        target: &UnitTarget,
        to: Cell,
        source: &IdentityHash,
    ) -> bool {
        self.rules.suppressors.specials
            && (self.avatar_is_kept(target, to)
                || self.steadied_against(target, self.seat_behind(source)))
    }

    /// The same for sinking below its site.
    pub(super) fn minion_level_steadied(&self, unit: &UnitPosition, source: &IdentityHash) -> bool {
        self.rules.suppressors.specials
            && self.steadied_against(
                &UnitTarget::Minion {
                    instance_id: unit.card.instance_id.clone(),
                    seat: unit.controller,
                },
                self.seat_behind(source),
            )
    }

    /// Whether an Aura keeps the Avatar from going to this square.
    pub(super) fn avatar_is_kept(&self, target: &UnitTarget, to: Cell) -> bool {
        matches!(target, UnitTarget::Avatar { .. })
            && self
                .spheres_over(target.seat())
                .any(|sphere| !sphere.cells.contains(&to))
    }

    /// The same for a step of its own, which begins at `from`.
    pub(super) fn avatar_step_barred(&self, seat: Seat, from: Cell, to: Cell) -> bool {
        self.static_special(StaticSpecial::TrapAvatars)
            .iter()
            .any(|sphere| {
                sphere.cells.contains(&from)
                    && !sphere.cells.contains(&to)
                    && !self.shielded_from_all_but_units((Region::Surface, &[from], seat))
            })
    }

    /// Whether the Avatar is inside an Aura that lets it neither heal nor be defended.
    pub(super) fn avatar_is_trapped(&self, seat: Seat) -> bool {
        self.spheres_over(seat).next().is_some()
    }

    fn spheres_over(&self, seat: Seat) -> impl Iterator<Item = StaticSource<'_>> {
        let at = self.position.players[seat_index(seat)].avatar.location;
        self.static_special(StaticSpecial::TrapAvatars)
            .into_iter()
            .filter(move |sphere| {
                sphere.cells.contains(&at)
                    && !self.shielded_from_all_but_units((Region::Surface, &[at], seat))
            })
    }

    /// Whether nothing but a sacrifice makes the minion leave the realm.
    pub(super) fn prints_enduring(&self, unit: &UnitPosition) -> bool {
        self.prints_special(unit, StaticSpecial::Enduring)
    }

    pub(super) fn minion_endures(&self, instance_id: &IdentityHash) -> bool {
        self.rules.suppressors.specials
            && self
                .position
                .units
                .iter()
                .any(|unit| unit.card.instance_id == *instance_id && self.prints_enduring(unit))
    }

    /// Whether a minion with this card is Lethal to Evil. Of several copies all must agree.
    pub(super) fn slays_evil(&self, card: CardId) -> Result<bool, GameError> {
        let mut copies = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.card.card_id == card && self.prints_special(unit, StaticSpecial::LethalToEvil)
            })
            .map(|unit| !self.minion_abilities_lost(unit));
        let first = copies.next().unwrap_or(false);
        if copies.any(|other| other != first) {
            return Err(GameError::UnsupportedMechanic(
                "two copies of which only one is Lethal to Evil".to_owned(),
            ));
        }
        Ok(first)
    }

    /// What allies add to an attack on an undefended site.
    pub(super) fn site_attack_bonus(&self, attacker: &IdentityHash, seat: Seat) -> u16 {
        let allies = self.static_special(StaticSpecial::AlliesBreakSites);
        let allies = allies
            .iter()
            .filter(|ally| ally.controller == seat && ally.instance_id() != Some(attacker));
        u16::try_from(allies.count() * 3).unwrap_or(u16::MAX)
    }

    /// At the end of a player's turn, what their sites with an Evil minion on them cost.
    pub(super) fn charge_for_evil(&mut self, seat: Seat, outcomes: &mut OutcomeLog<'_>) {
        let spires: Vec<IdentityHash> = self
            .static_special(StaticSpecial::EvilCostsLife)
            .iter()
            .filter_map(|source| source.instance_id().cloned())
            .collect();
        if spires.is_empty() {
            return;
        }
        let stained = Cell::ALL.into_iter().filter(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| site.controller == seat)
                && self.position.units.iter().any(|unit| {
                    unit.region == Region::Surface
                        && Self::unit_occupied_cells(unit).contains(cell)
                        && self.minion_is_evil(unit)
                })
        });
        let stained = stained.count();
        for spire in spires {
            for _ in 0..stained {
                self.apply_avatar_life_loss(seat, 1, &spire, outcomes);
            }
        }
    }

    /// Takes those off the list whose bearer's armour goes in their place.
    pub(super) fn spare_bearers(
        &mut self,
        dying: &mut Vec<IdentityHash>,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if dying.is_empty() || !self.rules.suppressors.specials {
            return Ok(());
        }
        for dead in std::mem::take(dying) {
            let armour = self
                .static_special(StaticSpecial::DiesForBearer)
                .iter()
                .find(|source| source.bearer() == Some(&dead))
                .and_then(|source| source.instance_id().cloned());
            let Some(armour) = armour else {
                dying.push(dead);
                continue;
            };
            let artifact = self.take_targeted_artifact(&armour)?;
            outcomes.push("artifact-banished", || {
                json!({"cardId": self.rules.cards[usize::from(artifact.card.card_id.0)].id,
                    "instanceId": armour, "owner": artifact.card.owner})
            });
            if let Some(unit) = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == dead)
            {
                unit.damage = 0;
                outcomes.push(
                    "minion-spared",
                    || json!({"instanceId": dead, "sourceInstanceId": armour}),
                );
            }
        }
        Ok(())
    }

    /// Whether a Barricade takes this hit for the unit. One of three or more breaks it.
    pub(super) fn stopped_at_barricade(
        &mut self,
        (kind, seat, instance_id): (UnitKind, Seat, &IdentityHash),
        sources: &[(u16, UnitDamageSource)],
        outcomes: &mut OutcomeLog<'_>,
    ) -> bool {
        let amount = sources
            .iter()
            .fold(0_u16, |total, (amount, _)| total.saturating_add(*amount));
        if amount == 0 || !self.rules.suppressors.specials {
            return false;
        }
        let avatar = &self.position.players[seat_index(seat)].avatar.location;
        let (region, cells) = match kind {
            UnitKind::Avatar => (Region::Surface, std::slice::from_ref(avatar)),
            UnitKind::Minion => {
                let Some(unit) = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *instance_id)
                else {
                    return false;
                };
                (unit.region, Self::unit_occupied_cells(unit))
            }
        };
        let wall = self
            .static_special(StaticSpecial::Barricade)
            .iter()
            .find(|wall| {
                wall.controller == seat
                    && wall.region == region
                    && wall.cells.iter().any(|cell| cells.contains(cell))
            })
            .and_then(|wall| wall.instance_id().cloned());
        let Some(wall) = wall else {
            return false;
        };
        outcomes.push(
            "damage-stopped",
            || json!({"amount": amount, "instanceId": instance_id, "sourceInstanceId": wall}),
        );
        if amount >= 3 && !self.position.moments.breaking.contains(&wall) {
            self.position.moments.breaking.push(wall);
        }
        true
    }

    pub(super) fn break_barricades(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        for wall in std::mem::take(&mut self.position.moments.breaking) {
            if self
                .position
                .artifacts
                .iter()
                .any(|artifact| artifact.card.instance_id == wall)
            {
                self.destroy_artifact_without_settlement(&wall, &wall, outcomes)?;
            }
        }
        Ok(())
    }
}
