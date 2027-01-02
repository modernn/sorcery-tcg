//! Continuous rules that only a card or two have: what a site is safe from, where projectiles
//! stop, and who can't come in.

use super::{CardFacts, Cell, Game, IdentityHash, Region, Seat, UnitPosition, seat_index};
use crate::ability::StaticSpecial;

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
