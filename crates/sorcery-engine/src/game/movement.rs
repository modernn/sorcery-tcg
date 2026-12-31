//! Movement paths, entry permission, and water, site and region queries.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl Game {
    pub(super) fn card_effect_step_destinations(
        &self,
        ally: &UnitTarget,
        from: Location,
    ) -> Result<Vec<Location>, GameError> {
        self.card_effect_destinations_within(ally, from, 1)
    }

    pub(super) fn card_effect_destinations_within(
        &self,
        ally: &UnitTarget,
        from: Location,
        max_cost: usize,
    ) -> Result<Vec<Location>, GameError> {
        let (disabled, immobile, profile) = match ally {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                (
                    false,
                    false,
                    MovementProfile {
                        airborne: false,
                        cause: MovementCause::CardEffect,
                        connects_top_bottom: false,
                        maximum_cost: Some(max_cost),
                        moving_minion: false,
                        occupied_cells: None,
                        power: self.avatar_entry_power(*seat),
                        regions: RegionAbilities::default(),
                        restriction: None,
                        seat: *seat,
                    },
                )
            }
            UnitTarget::Minion { instance_id, seat } => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                    .ok_or(GameError::IllegalAction)?;
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return Err(GameError::IllegalAction);
                };
                let disabled = self.minion_is_disabled(unit);
                (
                    disabled,
                    facts.immobile,
                    MovementProfile {
                        airborne: self.minion_has_airborne(unit, facts),
                        cause: MovementCause::CardEffect,
                        connects_top_bottom: facts.connects_top_bottom,
                        maximum_cost: Some(max_cost),
                        moving_minion: true,
                        occupied_cells: unit.occupied_cells,
                        power: self.minion_entry_power(unit)?,
                        regions: RegionAbilities::of_unit(facts, unit.planar_gate_voidwalk),
                        restriction: facts.movement_restriction,
                        seat: *seat,
                    },
                )
            }
        };
        if disabled || immobile {
            return Ok(vec![from]);
        }
        let mut destinations = Vec::new();
        let mut seen = BTreeSet::new();
        for path in self.movement_paths(from, profile) {
            let Some(&destination) = path.last() else {
                continue;
            };
            if seen.insert((destination.cell, destination.region)) {
                destinations.push(destination);
            }
        }
        if destinations.is_empty() {
            destinations.push(from);
        }
        Ok(destinations)
    }

    pub(super) fn unit_target_location(&self, target: &UnitTarget) -> Result<Location, GameError> {
        match target {
            UnitTarget::Avatar { instance_id, seat } => {
                let avatar = &self.position.players[seat_index(*seat)].avatar;
                if avatar.card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                Ok(Location {
                    cell: avatar.location,
                    region: Region::Surface,
                })
            }
            UnitTarget::Minion { instance_id, seat } => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == *seat && unit.card.instance_id == *instance_id)
                .map(|unit| Location {
                    cell: unit.location,
                    region: unit.region,
                })
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn append_unit_move_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
    ) -> Result<(), GameError> {
        for path in self.movement_paths(start, profile) {
            let from = path[0];
            let to = *path
                .last()
                .ok_or_else(|| invalid("movement path is empty"))?;
            let descriptor = ActionDescriptor::MoveAndAttack {
                from,
                path,
                to,
                unit_instance_id: instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("move-and-attack action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "movement path search keeps wrap footprint translation inline"
    )]
    pub(super) fn movement_paths(
        &self,
        start: Location,
        profile: MovementProfile,
    ) -> Vec<Vec<Location>> {
        if !self.footprint_location_exists(
            profile.occupied_cells,
            start.cell,
            start,
            profile.connects_top_bottom,
        ) {
            return Vec::new();
        }
        let flood = profile
            .regions
            .changes_own_terrain
            .then(|| self.carried_terrain(start, profile.seat))
            .flatten();
        let flood = flood.as_ref();
        let mut paths = vec![vec![start]];
        let Some(maximum_cost) = profile.maximum_cost else {
            return paths;
        };
        let mut frontier = vec![(0_usize, vec![start], profile.regions.planar_gate_voidwalk)];
        while !frontier.is_empty() {
            let mut next_frontier = Vec::new();
            for (cost, path, borrowed_voidwalk) in frontier {
                let current = *path.last().expect("movement path starts nonempty");
                if self.footprint_is_immobilized(
                    profile.occupied_cells,
                    start.cell,
                    current,
                    profile.moving_minion,
                    profile.connects_top_bottom,
                ) {
                    continue;
                }
                let can_voidwalk = profile.regions.voidwalk
                    || borrowed_voidwalk
                    || profile.moving_minion
                        && self.cells_at_planar_gate(
                            &Self::translated_footprint(
                                profile.occupied_cells,
                                start.cell,
                                current.cell,
                                profile.connects_top_bottom,
                            ),
                            current.region,
                        );
                let occupied = Self::translated_footprint(
                    profile.occupied_cells,
                    start.cell,
                    current.cell,
                    profile.connects_top_bottom,
                );
                let tunnel_hops =
                    self.burrowed_connection_locations(profile, current.cell, &occupied);
                for candidate in
                    self.movement_step_candidates(current, profile, can_voidwalk, &occupied, flood)
                {
                    let tunnel_hop =
                        current.region == Region::Underground && tunnel_hops.contains(&candidate);
                    let footprint_allowed = profile.occupied_cells.map_or_else(
                        || {
                            self.location_exists_along_flood(flood, current.cell, candidate)
                                && self.unit_entry_allowed(current, candidate, profile)
                        },
                        |area| {
                            let Some(current_area) = Self::translate_footprint(
                                area,
                                start.cell,
                                current.cell,
                                profile.connects_top_bottom,
                            ) else {
                                return false;
                            };
                            let Some(candidate_area) = Self::translate_footprint(
                                area,
                                start.cell,
                                candidate.cell,
                                profile.connects_top_bottom,
                            ) else {
                                return false;
                            };
                            candidate_area.into_iter().all(|entered| {
                                self.location_exists_in_region(entered, candidate.region)
                                    && (current_area.contains(&entered)
                                        || self.unit_entry_allowed(
                                            current,
                                            Location {
                                                cell: entered,
                                                region: candidate.region,
                                            },
                                            profile,
                                        ))
                            })
                        },
                    );
                    if !footprint_allowed
                        || !(tunnel_hop
                            || Self::movement_restriction_allows(profile, current, candidate))
                        || path
                            .windows(2)
                            .any(|edge| edge[0] == current && edge[1] == candidate)
                    {
                        continue;
                    }
                    let next_cost =
                        cost + self.movement_step_cost(current, candidate, profile, &occupied);
                    if next_cost > maximum_cost {
                        continue;
                    }
                    let mut next = path.clone();
                    next.push(candidate);
                    next_frontier.push((
                        next_cost,
                        next,
                        !profile.regions.voidwalk
                            && candidate.region == Region::Void
                            && can_voidwalk,
                    ));
                }
            }
            frontier = next_frontier;
            paths.extend(frontier.iter().map(|(_, path, _)| path.clone()));
        }
        paths
    }

    /// The cells a footprint anchored at `start` covers once it stands on `current`.
    pub(super) fn translated_footprint(
        occupied_cells: Option<SquareArea>,
        start: Cell,
        current: Cell,
        connects_top_bottom: bool,
    ) -> Vec<Cell> {
        occupied_cells.map_or_else(
            || vec![current],
            |area| {
                Self::translate_footprint(area, start, current, connects_top_bottom)
                    .map(Vec::from)
                    .unwrap_or_default()
            },
        )
    }

    /// Every location one step reaches from `current`, honoring the mover's region abilities.
    pub(super) fn movement_step_candidates(
        &self,
        current: Location,
        profile: MovementProfile,
        can_voidwalk: bool,
        occupied: &[Cell],
        flood: Option<&RealmReference>,
    ) -> Vec<Location> {
        let bordering = |region: Region| {
            current
                .cell
                .bordering(profile.connects_top_bottom)
                .map(move |cell| Location { cell, region })
        };
        let mut candidates = Vec::new();
        match current.region {
            Region::Surface => {
                candidates.extend(bordering(Region::Surface));
                if profile.airborne {
                    candidates.extend(current.cell.diagonals(profile.connects_top_bottom).map(
                        |cell| Location {
                            cell,
                            region: Region::Surface,
                        },
                    ));
                }
                let underground = Location {
                    cell: current.cell,
                    region: Region::Underground,
                };
                if profile.regions.burrowing
                    && self.location_exists_along_flood(flood, current.cell, underground)
                {
                    candidates.push(underground);
                }
                let below = Location {
                    cell: current.cell,
                    region: Region::Underwater,
                };
                if profile.regions.submerge
                    && self.location_exists_along_flood(flood, current.cell, below)
                {
                    candidates.push(below);
                }
                if can_voidwalk {
                    candidates.extend(bordering(Region::Void));
                    if profile.airborne {
                        candidates.extend(current.cell.diagonals(profile.connects_top_bottom).map(
                            |cell| Location {
                                cell,
                                region: Region::Void,
                            },
                        ));
                    }
                }
            }
            Region::Underground if profile.regions.burrowing => {
                candidates.push(Location {
                    cell: current.cell,
                    region: Region::Surface,
                });
                candidates.extend(bordering(Region::Underground));
                candidates.extend(self.burrowed_connection_locations(
                    profile,
                    current.cell,
                    occupied,
                ));
                if profile.regions.submerge {
                    candidates.extend(bordering(Region::Underwater));
                }
                if can_voidwalk {
                    candidates.extend(bordering(Region::Void));
                }
            }
            Region::Underwater if profile.regions.submerge => {
                candidates.push(Location {
                    cell: current.cell,
                    region: Region::Surface,
                });
                candidates.extend(bordering(Region::Underwater));
                if profile.regions.burrowing {
                    candidates.extend(bordering(Region::Underground));
                }
                if can_voidwalk {
                    candidates.extend(bordering(Region::Void));
                }
            }
            Region::Void if can_voidwalk => {
                candidates.extend(bordering(Region::Void));
                candidates.extend(bordering(Region::Surface));
                if profile.regions.burrowing {
                    candidates.extend(bordering(Region::Underground));
                }
                if profile.regions.submerge {
                    candidates.extend(bordering(Region::Underwater));
                }
            }
            Region::Underground | Region::Underwater | Region::Void => {}
        }
        candidates
    }

    /// Whether the whole footprint translated onto `location` exists in that region.
    pub(super) fn footprint_location_exists(
        &self,
        occupied_cells: Option<SquareArea>,
        start: Cell,
        location: Location,
        connects_top_bottom: bool,
    ) -> bool {
        occupied_cells.map_or_else(
            || self.location_exists_in_region(location.cell, location.region),
            |area| {
                Self::translate_footprint(area, start, location.cell, connects_top_bottom)
                    .is_some_and(|translated| {
                        translated
                            .into_iter()
                            .all(|cell| self.location_exists_in_region(cell, location.region))
                    })
            },
        )
    }

    /// Whether one immobile area holds a mover standing at `location`.
    ///
    /// An area that grips only site minions lets Avatars, void occupants, and everything standing
    /// on a bare cell walk straight through it.
    pub(super) fn immobile_area_applies(
        &self,
        area: &ImmobileArea,
        location: Location,
        minion: bool,
    ) -> bool {
        area.cells.contains(&location.cell)
            && (!area.minions_at_sites_only
                || minion
                    && location.region != Region::Void
                    && self.position.sites[location.cell.index()].is_some())
    }

    pub(super) fn location_is_immobilized(&self, location: Location, minion: bool) -> bool {
        self.position
            .immobile_areas
            .iter()
            .any(|area| self.immobile_area_applies(area, location, minion))
    }

    /// Whether an Airborne minion standing at `location` is grounded by a conjured area.
    pub(super) fn location_suppresses_airborne(&self, location: Location) -> bool {
        self.position.immobile_areas.iter().any(|area| {
            area.suppresses_airborne && self.immobile_area_applies(area, location, true)
        })
    }

    pub(super) fn footprint_is_immobilized(
        &self,
        occupied_cells: Option<SquareArea>,
        start: Cell,
        current: Location,
        minion: bool,
        connects_top_bottom: bool,
    ) -> bool {
        occupied_cells.map_or_else(
            || self.location_is_immobilized(current, minion),
            |area| {
                Self::translate_footprint(area, start, current.cell, connects_top_bottom)
                    .is_some_and(|translated| {
                        translated.into_iter().any(|cell| {
                            self.location_is_immobilized(
                                Location {
                                    cell,
                                    region: current.region,
                                },
                                minion,
                            )
                        })
                    })
            },
        )
    }

    /// Whether an Airborne minion occupying any of these cells leaves a Ridge for free.
    ///
    /// Occupancy, not the path anchor, decides "atop". A B3-anchored square covering a Ridge at
    /// C4 still departs that Ridge at cost zero.
    pub(super) fn airborne_occupies_free_departure(&self, cells: &[Cell]) -> bool {
        cells.iter().any(|cell| {
            self.position.sites[cell.index()]
                .as_ref()
                .is_some_and(|site| {
                    matches!(
                        &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                        CardFacts::Site(facts) if facts.airborne_minions_atop_move_freely_away
                    ) && !self.site_abilities_lost(*cell)
                })
        })
    }

    pub(super) fn movement_step_cost(
        &self,
        current: Location,
        candidate: Location,
        profile: MovementProfile,
        occupied: &[Cell],
    ) -> usize {
        if profile.cause == MovementCause::CardEffect
            || !profile.airborne
            || !profile.moving_minion
            || current.region != Region::Surface
            || current.cell == candidate.cell
        {
            return 1;
        }
        usize::from(!self.airborne_occupies_free_departure(occupied))
    }

    pub(super) fn avatar_entry_power(&self, seat: Seat) -> u8 {
        match self.avatar_current_stats(seat) {
            Ok((attack, _)) => u8::try_from(attack).unwrap_or(u8::MAX),
            Err(_) => u8::MAX,
        }
    }

    pub(super) fn prospective_minion_entry_power(
        &self,
        seat: Seat,
        facts: &MinionFacts,
        cells: &[Cell],
        incoming_site: Option<(Cell, &SiteFacts)>,
    ) -> u8 {
        u8::try_from(
            u16::from(facts.attack).saturating_add(self.prospective_minion_entry_bonus(
                seat,
                facts,
                cells,
                Region::Surface,
                incoming_site,
            )),
        )
        .unwrap_or(u8::MAX)
    }

    pub(super) fn prospective_minion_entry_bonus(
        &self,
        seat: Seat,
        facts: &MinionFacts,
        cells: &[Cell],
        region: Region,
        incoming_site: Option<(Cell, &SiteFacts)>,
    ) -> u16 {
        // An unanswerable continuous effect bars the entry rather than understating power.
        let mut bonus = self
            .static_power_bonus(super::statics::StaticSubject {
                instance_id: None,
                kind: super::UnitKind::Minion,
                controller: seat,
                region,
                cells,
                minion: Some(facts),
                incoming_site: incoming_site.map(|(cell, _)| cell),
            })
            .unwrap_or(u16::MAX);
        if region == Region::Surface
            && facts.gains_power_ranged_and_spellcaster_atop_tower
            && !continuous::EffectiveView::new(self).silenced_cells(
                cells, incoming_site.map(|(cell, _)| cell))
            && cells.iter().any(|cell| {
                if let Some((incoming_cell, site)) = incoming_site
                    && *cell == incoming_cell
                {
                    return Self::site_qualifies_as_tower(
                        site,
                        self.site_facts_abilities_lost(*cell, site),
                    );
                }
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| {
                        matches!(
                            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                            CardFacts::Site(site_facts)
                                if Self::site_qualifies_as_tower(site_facts, self.site_abilities_lost(*cell))
                        )
                    })
            })
        {
            bonus = bonus.saturating_add(2);
        }
        bonus
    }

    pub(super) fn token_entry_power_for_location(
        &self,
        seat: Seat,
        facts: &MinionFacts,
        cells: &[Cell],
        region: Region,
        incoming_site: Option<(Cell, &SiteFacts)>,
    ) -> Result<u8, GameError> {
        let has_bar = cells.iter().any(|cell| {
            if let Some((incoming_cell, site)) = incoming_site
                && *cell == incoming_cell
            {
                return !self.site_facts_abilities_lost(*cell, site)
                    && site
                        .prevents_units_with_power_at_least_from_entering
                        .is_some();
            }
            self.site_prevents_power_entry(*cell, u8::MAX)
        });
        if has_bar
            && self.prospective_minion_entry_bonus(seat, facts, cells, region, incoming_site) != 0
        {
            return Err(GameError::UnsupportedMechanic(
                "token entry power timing with ongoing bonuses is unresolved".to_owned(),
            ));
        }
        Ok(facts.attack)
    }

    pub(super) fn token_minion_facts(
        &self,
        token_card_id: &str,
    ) -> Result<&MinionFacts, GameError> {
        let index = self
            .rules
            .cards
            .binary_search_by(|definition| definition.id.as_str().cmp(token_card_id))
            .map_err(|_| invalid("token effect lacks its referenced token minion definition"))?;
        let definition = &self.rules.cards[index];
        match &definition.facts {
            CardFacts::Minion(facts) if facts.token => Ok(facts),
            _ => Err(invalid(
                "token effect lacks its referenced token minion definition",
            )),
        }
    }

    pub(super) fn token_anchor_footprint(facts: &MinionFacts, anchor: Cell) -> Option<SquareArea> {
        facts
            .occupies_square_area_two
            .then(|| {
                Cell::SQUARE_AREAS
                    .into_iter()
                    .find(|area| area[0] == anchor)
            })
            .flatten()
    }

    pub(super) fn token_may_enter_cell(
        &self,
        seat: Seat,
        token_card_id: &str,
        cell: Cell,
    ) -> Result<bool, GameError> {
        let facts = self.token_minion_facts(token_card_id)?;
        if let Some(area) = Self::token_anchor_footprint(facts, cell) {
            if !area
                .iter()
                .all(|candidate| self.surface_location_exists(*candidate))
            {
                return Ok(false);
            }
            let power =
                self.token_entry_power_for_location(seat, facts, &area, Region::Surface, None)?;
            return Ok(self.square_allows_power_entry(area, power));
        }
        if facts.occupies_square_area_two {
            return Ok(false);
        }
        Ok(!self.site_prevents_power_entry(
            cell,
            self.token_entry_power_for_location(
                seat,
                facts,
                std::slice::from_ref(&cell),
                Region::Surface,
                None,
            )?,
        ))
    }

    pub(super) fn token_may_enter_location(
        &self,
        seat: Seat,
        token_card_id: &str,
        location: Location,
    ) -> Result<bool, GameError> {
        let facts = self.token_minion_facts(token_card_id)?;
        let area = Self::token_anchor_footprint(facts, location.cell);
        if facts.occupies_square_area_two && area.is_none() {
            return Ok(false);
        }
        let cells = area
            .as_ref()
            .map_or(std::slice::from_ref(&location.cell), |cells| {
                cells.as_slice()
            });
        if !cells
            .iter()
            .all(|cell| self.location_exists_in_region(*cell, location.region))
        {
            return Ok(false);
        }
        // A direct summon is not casting. Survival in the destination region is
        // settled after entry, rather than filtering out tokens without the keyword.
        let power =
            self.token_entry_power_for_location(seat, facts, cells, location.region, None)?;
        Ok(location.region == Region::Void
            || cells
                .iter()
                .all(|cell| !self.site_prevents_power_entry(*cell, power)))
    }

    pub(super) fn token_may_enter_played_site(
        &self,
        seat: Seat,
        token_card_id: &str,
        cell: Cell,
        site: &SiteFacts,
    ) -> Result<bool, GameError> {
        let facts = self.token_minion_facts(token_card_id)?;
        let area = Self::token_anchor_footprint(facts, cell);
        if facts.occupies_square_area_two && area.is_none() {
            return Ok(false);
        }
        let cells = area
            .as_ref()
            .map_or(std::slice::from_ref(&cell), |area| area.as_slice());
        if !cells
            .iter()
            .all(|candidate| *candidate == cell || self.surface_location_exists(*candidate))
        {
            return Ok(false);
        }
        let power = self.token_entry_power_for_location(
            seat,
            facts,
            cells,
            Region::Surface,
            Some((cell, site)),
        )?;
        let abilities_lost = self.site_facts_abilities_lost(cell, site);
        Ok(cells.iter().all(|candidate| {
            if *candidate == cell {
                abilities_lost
                    || site
                        .prevents_units_with_power_at_least_from_entering
                        .is_none_or(|threshold| power < threshold)
            } else {
                !self.site_prevents_power_entry(*candidate, power)
            }
        }))
    }

    pub(super) fn site_prevents_power_entry(&self, cell: Cell, entry_power: u8) -> bool {
        if self.site_abilities_lost(cell) {
            return false;
        }
        let Some(site) = &self.position.sites[cell.index()] else {
            return false;
        };
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
        else {
            return false;
        };
        facts
            .prevents_units_with_power_at_least_from_entering
            .is_some_and(|threshold| entry_power >= threshold)
    }

    pub(super) fn square_allows_power_entry(&self, cells: SquareArea, entry_power: u8) -> bool {
        !cells
            .iter()
            .any(|cell| self.site_prevents_power_entry(*cell, entry_power))
    }

    pub(super) fn minion_entry_power(&self, unit: &UnitPosition) -> Result<u8, GameError> {
        let (attack, _, _) = self.minion_current_stats(unit)?;
        u8::try_from(attack).map_err(|_| GameError::IllegalAction)
    }

    pub(super) fn unit_entry_allowed(
        &self,
        current: Location,
        candidate: Location,
        profile: MovementProfile,
    ) -> bool {
        if candidate.region == Region::Surface
            && self.site_prevents_power_entry(candidate.cell, profile.power)
        {
            return false;
        }
        if !profile.moving_minion
            || profile.airborne
            || current.region != Region::Surface
            || candidate.region != Region::Surface
            || current.cell == candidate.cell
        {
            return true;
        }
        let Some(site) = &self.position.sites[candidate.cell.index()] else {
            return true;
        };
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
        else {
            return true;
        };
        !facts.blocks_ground_minion_entry_while_minion_atop
            || self.site_abilities_lost(candidate.cell)
            || !self.position.units.iter().any(|unit| {
                unit.region == Region::Surface && Self::unit_occupies_cell(unit, candidate.cell)
            })
    }

    pub(super) fn movement_restriction_allows(
        profile: MovementProfile,
        from: Location,
        to: Location,
    ) -> bool {
        if profile.restriction.is_some() && from.region != to.region {
            return false;
        }
        let (from, to) = (from.cell, to.cell);
        match profile.restriction {
            None => true,
            Some(BasicMovementRestriction::SidewaysOnly) => from.rank_index() == to.rank_index(),
            Some(BasicMovementRestriction::ForwardOnly) => {
                let forward_rank = match profile.seat {
                    Seat::North => from.rank_index() - 1,
                    Seat::South => from.rank_index() + 1,
                };
                from.file_index() == to.file_index()
                    && (to.rank_index() == forward_rank
                        || profile.connects_top_bottom
                            && match profile.seat {
                                Seat::North => from.rank_index() == 0 && to.rank_index() == 3,
                                Seat::South => from.rank_index() == 3 && to.rank_index() == 0,
                            })
            }
        }
    }

    pub(super) fn controlled_site_cells(&self, seat: Seat) -> impl Iterator<Item = Cell> + '_ {
        self.position
            .sites
            .iter()
            .enumerate()
            .filter_map(move |(index, site)| {
                site.as_ref()
                    .is_some_and(|site| site.controller == seat)
                    .then_some(Cell::ALL[index])
            })
    }

    pub(super) fn surface_location_exists(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()].is_some() || self.position.rubble[cell.index()].is_some()
    }

    /// Whether a played site connects the burrowed allies of its controller.
    pub(super) fn is_tunnel_site(&self, seat: Seat, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                site.controller == seat
                    && matches!(
                        &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                        CardFacts::Site(facts) if facts.connects_burrowed_allies
                    )
                    && !self.site_abilities_lost(cell)
            })
    }

    /// Every lower location a burrowed ally reaches in one tunnel hop from `current`.
    ///
    /// A 2×2 occupies a tunnel when any current cell is the controller's tunnel, not only when
    /// the anchor stands there. A tunnel reaches every other controlled site; any other
    /// controlled site reaches only the tunnels themselves. Cells the footprint already occupies
    /// and cells bordering the current anchor are excluded because they are here or an ordinary
    /// step already covers them.
    pub(super) fn burrowed_connection_locations(
        &self,
        profile: MovementProfile,
        current: Cell,
        occupied: &[Cell],
    ) -> Vec<Location> {
        if !profile.regions.burrowing
            || !occupied.iter().any(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| site.controller == profile.seat)
            })
        {
            return Vec::new();
        }
        let at_tunnel = occupied
            .iter()
            .any(|cell| self.is_tunnel_site(profile.seat, *cell));
        let adjacent: Vec<Cell> = current.bordering(profile.connects_top_bottom).collect();
        self.controlled_site_cells(profile.seat)
            .filter(|candidate| !occupied.contains(candidate) && !adjacent.contains(candidate))
            .filter(|candidate| at_tunnel || self.is_tunnel_site(profile.seat, *candidate))
            .filter_map(|candidate| {
                let region = if self.is_water_site(candidate) {
                    profile.regions.submerge.then_some(Region::Underwater)?
                } else {
                    Region::Underground
                };
                Some(Location {
                    cell: candidate,
                    region,
                })
            })
            .collect()
    }

    /// Whether a played Water site currently stands at one cell.
    pub(super) fn cells_at_planar_gate(&self, cells: &[Cell], region: Region) -> bool {
        region != Region::Void
            && cells.iter().any(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| {
                        matches!(
                            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                            CardFacts::Site(facts)
                                if facts.minions_here_gain_voidwalk_until_leaving_void
                                    && !self.site_abilities_lost(*cell)
                        )
                    })
            })
    }

    /// Whether a minion stands on a site that lends its occupants Voidwalk.
    ///
    /// A Planar Gate only reaches the layers of its own cell, so a minion already in the void is
    /// beyond it and keeps the ability through the flag it carried in with instead.
    pub(super) fn minion_at_planar_gate(&self, unit: &UnitPosition) -> bool {
        self.cells_at_planar_gate(Self::unit_occupied_cells(unit), unit.region)
    }

    pub(super) fn minion_has_printed_voidwalk(&self, unit: &UnitPosition) -> bool {
        matches!(
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts) if facts.voidwalk
        )
    }

    /// Whether a minion may currently walk the void, printed or borrowed from a Planar Gate.
    pub(super) fn minion_can_voidwalk(&self, unit: &UnitPosition) -> bool {
        !self.minion_is_disabled(unit)
            && (self.minion_has_printed_voidwalk(unit)
                || unit.planar_gate_voidwalk
                || self.minion_at_planar_gate(unit))
    }

    /// Whether a mover keeps its borrowed Voidwalk after landing on `location`.
    ///
    /// Borrowed Voidwalk lasts exactly as long as the void does: a minion carries it in from the
    /// gate, keeps it for every void step after, and loses it the moment it leaves.
    pub(super) fn retains_planar_gate_voidwalk(
        &self,
        instance_id: &IdentityHash,
        location: Location,
    ) -> bool {
        location.region == Region::Void
            && self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)
                .is_some_and(|unit| {
                    !self.minion_has_printed_voidwalk(unit)
                        && !self.minion_is_disabled(unit)
                        && (unit.planar_gate_voidwalk || self.minion_at_planar_gate(unit))
                })
    }

    /// Whether a played site is currently a Water site, after Flooded/Drought/Fate overlays.
    ///
    /// Official Flooded gives a site a minimum of one Water affinity. Official Drought says
    /// affected sites are not Water sites and provide no Water threshold. Official Atlantean Fate
    /// floods only non-Ordinary sites. Later-entered Auras win when both cover the same cell.
    pub(super) fn is_water_site(&self, cell: Cell) -> bool {
        self.is_water_site_with(cell, None)
    }

    /// [`Self::is_water_site`] with one flooding minion standing somewhere else.
    pub(super) fn is_water_site_with(
        &self,
        cell: Cell,
        moved: Option<super::floods::MovedFlood<'_>>,
    ) -> bool {
        // A site that has lost its affinity has no water affinity either.
        if self.site_affinity_switched_off(cell, moved) {
            return false;
        }
        match self
            .site_water_overlays_with(cell, moved)
            .last()
            .unwrap_or(SiteWaterOverlay::None)
        {
            SiteWaterOverlay::Printed => self
                .position
                .sites
                .get(cell.index())
                .and_then(Option::as_ref)
                .is_some_and(|site| {
                    matches!(
                        &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                        CardFacts::Site(facts) if facts.elements.contains(Element::Water)
                    )
                }),
            SiteWaterOverlay::Flooded | SiteWaterOverlay::Fate => true,
            SiteWaterOverlay::Drought | SiteWaterOverlay::None => false,
        }
    }

    /// Whether a minion on or under `cell` takes the site's affinity away.
    pub(super) fn site_affinity_switched_off(
        &self,
        cell: Cell,
        moved: Option<super::floods::MovedFlood<'_>>,
    ) -> bool {
        if !self.rules.has_affinity_suppression {
            return false;
        }
        let (_, _, protected) = self.terrain_traits(cell);
        !protected
            && self.position.units.iter().any(|unit| {
                unit.region != Region::Void
                    && matches!(
                        &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                        CardFacts::Minion(minion) if minion.site_provides_no_threshold
                    )
                    && moved.and_then(|moved| moved.cell_of(unit)).map_or_else(
                        || Self::unit_occupied_cells(unit).contains(&cell),
                        |at| at == cell,
                    )
                    && !self.minion_abilities_lost(unit)
            })
    }

    /// Site or Rubble locations with no current Water affinity are Land; Void is not a location.
    pub(super) fn is_land_site(&self, cell: Cell) -> bool {
        self.surface_location_exists(cell) && !self.is_water_site(cell)
    }

    /// Eligible terrain overlays in passive realm-entry order, starting at printed values.
    pub(super) fn site_water_overlays(
        &self,
        cell: Cell,
    ) -> impl Iterator<Item = SiteWaterOverlay> + '_ {
        self.site_water_overlays_with(cell, None)
    }

    fn site_water_overlays_with(
        &self,
        cell: Cell,
        moved: Option<super::floods::MovedFlood<'_>>,
    ) -> impl Iterator<Item = SiteWaterOverlay> + use<'_> {
        let (initial, ordinary, protected) = self.terrain_traits(cell);
        // Floods put on this very site sit among the Auras by age.
        let floods = if protected {
            Vec::new()
        } else {
            self.site_flood_ages(cell, moved)
        };
        let auras = self.position.auras.iter().map(Some).chain([None]);
        let floods_and_auras = auras.enumerate().flat_map(move |(index, aura)| {
            let flooded = floods.iter().filter(|age| **age == index).count();
            std::iter::repeat_n(SiteWaterOverlay::Flooded, flooded).chain(
                aura.and_then(|aura| self.aura_water_overlay(aura, cell, ordinary, protected)),
            )
        });
        std::iter::once(initial).chain(floods_and_auras)
    }

    /// The printed state of a square, whether it is Ordinary, and whether nothing may change it.
    fn terrain_traits(&self, cell: Cell) -> (SiteWaterOverlay, bool, bool) {
        match self.position.sites[cell.index()].as_ref() {
            Some(site) => match &self.rules.cards[usize::from(site.card.card_id.0)].facts {
                CardFacts::Site(facts) => (
                    SiteWaterOverlay::Printed,
                    facts.ordinary,
                    facts.cannot_be_moved_destroyed_or_modified,
                ),
                _ => (SiteWaterOverlay::None, false, true),
            },
            None if self.position.rubble[cell.index()].is_some() => {
                (SiteWaterOverlay::Printed, true, false)
            }
            None => (SiteWaterOverlay::None, false, true),
        }
    }

    /// The newest terrain Aura over a square, leaving out floods put on that very site.
    pub(super) fn newest_terrain_aura(&self, cell: Cell) -> Option<SiteWaterOverlay> {
        let (_, ordinary, protected) = self.terrain_traits(cell);
        self.position
            .auras
            .iter()
            .filter_map(|aura| self.aura_water_overlay(aura, cell, ordinary, protected))
            .last()
    }

    fn aura_water_overlay(
        &self,
        aura: &AuraPosition,
        cell: Cell,
        ordinary: bool,
        protected: bool,
    ) -> Option<SiteWaterOverlay> {
        if protected || !aura.cells.contains(&cell) {
            return None;
        }
        let CardFacts::Aura(facts) = &self.rules.cards[usize::from(aura.card.card_id.0)].facts
        else {
            return None;
        };
        match facts.effect {
                AuraEffect::AffectedSitesAreFlooded => Some(SiteWaterOverlay::Flooded),
                AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold => Some(SiteWaterOverlay::Drought),
                AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                    if !ordinary => Some(SiteWaterOverlay::Fate),
                AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                | AuraEffect::AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree
                | AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
                | AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf
                | AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns
                | AuraEffect::SilenceMinionsAtAffectedSites
                | AuraEffect::SilenceAffectedSitesAndArtifactsThere => None,
            }
    }

    /// Official Fate is a Lose effect: a covered non-Ordinary site has no printed abilities.
    pub(super) fn site_abilities_lost(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(&self.rules.cards[usize::from(site.card.card_id.0)].facts,
                CardFacts::Site(facts) if self.site_facts_abilities_lost(cell, facts))
            })
    }

    // Prospective site entry uses the incoming definition, before its placement exists.
    pub(super) fn site_facts_abilities_lost(&self, cell: Cell, facts: &SiteFacts) -> bool {
        !facts.cannot_be_moved_destroyed_or_modified
            && ((!facts.ordinary && self.fate_covers_cell(cell))
                || continuous::EffectiveView::new(self)
                    .aura_covers_cell(cell, AuraEffect::SilenceAffectedSitesAndArtifactsThere))
    }

    pub(super) fn fate_covers_cell(&self, cell: Cell) -> bool {
        self.position.auras.iter().any(|aura| {
            aura.cells.contains(&cell)
                && matches!(
                    &self.rules.cards[usize::from(aura.card.card_id.0)].facts,
                    CardFacts::Aura(aura_facts)
                        if aura_facts.effect
                            == AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                )
        })
    }

    pub(super) fn underground_location_exists(&self, cell: Cell) -> bool {
        self.surface_location_exists(cell) && !self.is_water_site(cell)
    }

    /// Select each physical unit once, even when several occupied cells overlap the query.
    /// Stealth and Ward do not remove members from an untargeted area effect.
    pub(super) fn query_units(&self, query: UnitQuery<'_>) -> Vec<(IdentityHash, UnitKind, Seat)> {
        self.query_units_for(query, None)
    }

    pub(super) fn query_units_for(
        &self,
        query: UnitQuery<'_>,
        targeted_by: Option<Seat>,
    ) -> Vec<(IdentityHash, UnitKind, Seat)> {
        let avatars = [Seat::North, Seat::South].into_iter().map(|seat| {
            let avatar = &self.position.players[seat_index(seat)].avatar;
            (
                &avatar.card.instance_id,
                UnitKind::Avatar,
                seat,
                Region::Surface,
                std::slice::from_ref(&avatar.location),
                false,
            )
        });
        let minions = self.position.units.iter().map(|unit| {
            (
                &unit.card.instance_id,
                UnitKind::Minion,
                unit.controller,
                unit.region,
                Self::unit_occupied_cells(unit),
                targeted_by.is_some_and(|seat| {
                    seat != unit.controller && self.minion_has_active_stealth(unit)
                }),
            )
        });
        let mut candidates: Vec<_> = avatars
            .chain(minions)
            .filter(|(id, kind, controller, region, occupied, hidden)| {
                !hidden
                    && query.region.is_none_or(|required| *region == required)
                    && query.kind.is_none_or(|required| *kind == required)
                    && query
                        .controller
                        .is_none_or(|required| *controller == required)
                    && query.exclude != Some(*id)
                    && query
                        .cells
                        .is_none_or(|cells| cells.iter().any(|cell| occupied.contains(cell)))
            })
            .map(|(id, kind, controller, _, _, _)| (id.clone(), kind, controller))
            .collect();
        candidates.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        candidates
    }

    /// Every unit standing at one location in canonical identity order, for random selection.
    pub(super) fn units_at_location(
        &self,
        location: Location,
    ) -> Vec<(IdentityHash, UnitKind, Seat)> {
        self.query_units(UnitQuery {
            region: Some(location.region),
            cells: Some(std::slice::from_ref(&location.cell)),
            kind: None,
            controller: None,
            exclude: None,
        })
    }

    /// Every unit the printed grid reaches above and below one cell, in canonical target order.
    pub(super) fn site_grid_damage_targets(
        &self,
        cell: Cell,
        grid: [u8; 5],
    ) -> Vec<(IdentityHash, UnitKind, Seat, u16)> {
        let mut targets = Vec::new();
        for seat in [Seat::North, Seat::South] {
            let avatar = &self.position.players[seat_index(seat)].avatar;
            let amount = Self::grid_damage(grid, cell, std::slice::from_ref(&avatar.location));
            if amount > 0 {
                targets.push((
                    avatar.card.instance_id.clone(),
                    UnitKind::Avatar,
                    seat,
                    amount,
                ));
            }
        }
        for unit in &self.position.units {
            // The Void sits beside the realm rather than above or below any cell.
            if unit.region == Region::Void {
                continue;
            }
            let amount = Self::grid_damage(grid, cell, Self::unit_occupied_cells(unit));
            if amount > 0 {
                targets.push((
                    unit.card.instance_id.clone(),
                    UnitKind::Minion,
                    unit.controller,
                    amount,
                ));
            }
        }
        targets.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        targets
    }

    /// Sums the grid entry for every occupied cell within two files and two ranks of the centre.
    pub(super) fn grid_damage(grid: [u8; 5], center: Cell, occupied: &[Cell]) -> u16 {
        occupied.iter().fold(0_u16, |total, cell| {
            let files = center.file_index().abs_diff(cell.file_index());
            let ranks = center.rank_index().abs_diff(cell.rank_index());
            if files <= 2 && ranks <= 2 {
                total.saturating_add(u16::from(grid[usize::from(files + ranks)]))
            } else {
                total
            }
        })
    }

    pub(super) fn location_exists_in_region(&self, cell: Cell, region: Region) -> bool {
        match region {
            Region::Surface => self.surface_location_exists(cell),
            Region::Underground => self.underground_location_exists(cell),
            Region::Underwater => self.is_water_site(cell),
            Region::Void => !self.surface_location_exists(cell),
        }
    }

    /// Every location a measured walk of at most `steps` cardinal steps reaches from any of `cells`
    /// without leaving `region`.
    ///
    /// A 2×2 Spellcaster occupies four cells. Range is measured from every occupied cell, not only
    /// the anchor, the same way Ranged origin and nearby Magic already use the whole footprint.
    pub(super) fn locations_within_measured_steps_from_cells(
        &self,
        cells: &[Cell],
        region: Region,
        steps: u8,
    ) -> Vec<Location> {
        let mut reachable = [false; Cell::ALL.len()];
        for cell in cells {
            for location in self.locations_within_measured_steps(
                Location {
                    cell: *cell,
                    region,
                },
                steps,
            ) {
                reachable[location.cell.index()] = true;
            }
        }
        Cell::ALL
            .into_iter()
            .filter(|cell| reachable[cell.index()])
            .map(|cell| Location { cell, region })
            .collect()
    }

    /// Every location a measured walk of at most `steps` cardinal steps reaches without leaving the
    /// starting region.
    pub(super) fn locations_within_measured_steps(
        &self,
        start: Location,
        steps: u8,
    ) -> Vec<Location> {
        if !self.location_exists_in_region(start.cell, start.region) {
            return Vec::new();
        }
        let mut distances = [u8::MAX; Cell::ALL.len()];
        distances[start.cell.index()] = 0;
        for distance in 0..steps {
            for cell in Cell::ALL {
                if distances[cell.index()] != distance {
                    continue;
                }
                for bordering in cell.bordering(false) {
                    if distances[bordering.index()] == u8::MAX
                        && self.location_exists_in_region(bordering, start.region)
                    {
                        distances[bordering.index()] = distance + 1;
                    }
                }
            }
        }
        Cell::ALL
            .into_iter()
            .filter(|cell| distances[cell.index()] != u8::MAX)
            .map(|cell| Location {
                cell,
                region: start.region,
            })
            .collect()
    }

    /// Relayers whatever a freshly played site or newly created rubble now covers at its own cell.
    ///
    /// The new surface fills the void, so its occupants and the Artifacts lying loose there surface
    /// instead of being stranded. Replacing rubble with water floods the layer beneath it.
    pub(super) fn settle_covered_layers(&mut self, cell: Cell, floods_underground: bool) {
        let relayer = |region: &mut Region| match *region {
            Region::Void => *region = Region::Surface,
            Region::Underground if floods_underground => *region = Region::Underwater,
            _ => {}
        };
        for unit in &mut self.position.units {
            if unit.location == cell {
                relayer(&mut unit.region);
                unit.planar_gate_voidwalk &= unit.region == Region::Void;
            }
        }
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, region } = &mut artifact.placement
                && *location == cell
            {
                relayer(region);
            }
        }
    }

    /// Relayers lower-layer occupants when Flood, Drought, or Fate changes whether a site is Water.
    ///
    /// Playing Water onto rubble already floods the underground layer. Destroying a current Water
    /// site already returns underwater occupants underground. Overlay Auras use the same conversion
    /// so a Burrowing and Submerge unit is not stranded when the site's water-ness flips.
    pub(super) fn settle_overlay_layers(&mut self, cells: &[Cell]) {
        let water = cells
            .iter()
            .copied()
            .filter(|cell| self.is_water_site(*cell))
            .collect::<BTreeSet<_>>();
        let land = cells
            .iter()
            .copied()
            .filter(|cell| self.is_land_site(*cell))
            .collect::<BTreeSet<_>>();
        for unit in &mut self.position.units {
            let occupied = Self::unit_occupied_cells(unit);
            match unit.region {
                Region::Underground if occupied.iter().any(|cell| water.contains(cell)) => {
                    unit.region = Region::Underwater;
                }
                Region::Underwater if occupied.iter().any(|cell| land.contains(cell)) => {
                    unit.region = Region::Underground;
                }
                _ => {}
            }
        }
        for artifact in &mut self.position.artifacts {
            if let ArtifactPlacement::Loose { location, region } = &mut artifact.placement {
                match *region {
                    Region::Underground if water.contains(location) => {
                        *region = Region::Underwater;
                    }
                    Region::Underwater if land.contains(location) => {
                        *region = Region::Underground;
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn minion_can_move_and_attack(&self, unit: &UnitPosition, seat: Seat) -> bool {
        unit.controller == seat
            && !self.minion_is_disabled(unit)
            && !unit.tapped
            && (!unit.summoning_sickness || self.minion_has_active_charge(unit))
    }

    pub(super) fn minion_has_active_charge(&self, unit: &UnitPosition) -> bool {
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return false;
        };
        self.minion_has_keyword(
            unit,
            facts.charge,
            unit.temporary_modifiers.has(TemporaryModifierKind::Charge)
                // Manifest validation rules out an unanswerable recipient query.
                || self
                    .static_grants_keyword(unit, crate::ability::StaticKeyword::Charge)
                    .unwrap_or(false),
        )
    }

    /// The realm layer one combatant currently occupies.
    pub(super) fn combatant_region(
        &self,
        kind: UnitKind,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<Region, GameError> {
        match kind {
            UnitKind::Avatar => Ok(Region::Surface),
            UnitKind::Minion => self
                .position
                .units
                .iter()
                .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
                .map(|unit| unit.region)
                .ok_or(GameError::IllegalAction),
        }
    }

    pub(super) fn attacker_can_target_sites(
        &self,
        pending: &PendingCombat,
    ) -> Result<bool, GameError> {
        if pending.attacker_kind == UnitKind::Avatar {
            return Ok(true);
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| {
                unit.card.instance_id == pending.attacker_instance_id
                    && unit.controller == pending.attacking_seat
            })
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        Ok(!facts.cannot_attack_sites)
    }
}
