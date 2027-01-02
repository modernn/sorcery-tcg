//! Affinity thresholds and where cards may be cast, summoned or played.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

/// Where an element stands in an affinity count.
const fn element_index(element: Element) -> usize {
    match element {
        Element::Earth => 0,
        Element::Fire => 1,
        Element::Water => 2,
        Element::Air => 3,
    }
}

impl Game {
    pub(super) fn elemental_affinities(&self, seat: Seat) -> [u64; 4] {
        let site_affinities = Cell::ALL.into_iter().filter_map(|cell| {
            let site = self.position.sites[cell.index()].as_ref()?;
            if site.controller != seat {
                return None;
            }
            let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
            else {
                return None;
            };
            if self.site_affinity_switched_off(cell, None) {
                return None;
            }
            Some(self.effective_site_affinity(cell, facts.affinity))
        });
        let provider_elements = self
            .position
            .units
            .iter()
            .filter(|unit| unit.controller == seat && !self.minion_abilities_lost(unit))
            .filter_map(|unit| {
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return None;
                };
                facts.provides
            });
        let mut affinities = [0_u64; 4];
        for counts in site_affinities {
            for (total, count) in affinities.iter_mut().zip(counts) {
                *total += u64::from(count);
            }
        }
        for element in provider_elements {
            affinities[element_index(element)] += 1;
        }
        for (_, elements, times) in self.provided_by(seat) {
            for element in elements {
                affinities[element_index(*element)] += u64::from(times);
            }
        }
        for grant in &self.position.affinity_grants {
            let provides = Cell::ALL.into_iter().any(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| {
                        site.controller == seat && site.card.instance_id == grant.site_instance_id
                    })
                    && !self.site_affinity_switched_off(cell, None)
            });
            if provides {
                for element in &grant.elements {
                    affinities[element_index(*element)] += 1;
                }
            }
        }
        // Last, so a site that evens out two elements sees everything else the player has.
        for cell in Cell::ALL {
            let Some(site) = self.position.sites[cell.index()].as_ref() else {
                continue;
            };
            if site.controller == seat
                && let CardFacts::Site(facts) =
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts
                && let Some((one, other)) = facts.evens_affinity
                && !self.site_abilities_lost(cell)
                && !self.site_affinity_switched_off(cell, None)
            {
                let (one, other) = (element_index(one), element_index(other));
                let higher = affinities[one].max(affinities[other]);
                affinities[one] = higher;
                affinities[other] = higher;
            }
        }
        affinities
    }

    /// What each working card with a `provide` effect gives this player now: how much mana, which
    /// thresholds, and how many times.
    fn provided_by(&self, seat: Seat) -> Vec<(u16, &[Element], u16)> {
        let units = self
            .position
            .units
            .iter()
            .filter(|unit| {
                self.minion_facts_of(unit).static_program.is_some()
                    && !self.minion_abilities_lost(unit)
            })
            .map(|unit| self.suppressing_source(unit));
        let mut provided = Vec::new();
        for source in self.standing_sources().into_iter().chain(units) {
            let Some(program) = source.program else {
                continue;
            };
            for effect in &program.effects {
                let crate::ability::StaticEffect::Provide {
                    mana,
                    elements,
                    opponent,
                    per,
                } = effect
                else {
                    continue;
                };
                // Nobody controls an artifact that lies loose.
                if self.is_loose_artifact(source) || (source.controller == seat) == *opponent {
                    continue;
                }
                let times = per.as_ref().map_or(Ok(1), |per| {
                    self.static_count(source, per, self.avatar_subject(seat))
                });
                provided.push((u16::from(*mana), &**elements, times.unwrap_or(0)));
            }
        }
        provided
    }

    /// Mana from cards other than sites follows who controls them during a turn: a source gained
    /// adds its mana, a source lost takes it away, spent or not.
    pub(super) fn settle_provided_mana(&mut self) -> Result<(), GameError> {
        let seat = self.position.active_seat;
        let now: u16 = self
            .provided_by(seat)
            .into_iter()
            .map(|(mana, _, times)| mana * times)
            .sum();
        let player = &mut self.position.players[seat_index(seat)];
        let before = std::mem::replace(&mut player.provided_mana, now);
        if now > before {
            player.gain_mana(now - before)?;
        } else if now < before {
            player.lose_mana(before - now)?;
        }
        Ok(())
    }

    pub(super) fn effective_site_affinity(&self, cell: Cell, printed: [u8; 4]) -> [u8; 4] {
        self.site_water_overlays(cell)
            .fold(printed, |mut current, overlay| match overlay {
                SiteWaterOverlay::Fate => [0, 0, current[2].max(1), 0],
                SiteWaterOverlay::Flooded => {
                    current[2] = current[2].max(1);
                    current
                }
                SiteWaterOverlay::Drought => {
                    current[2] = 0;
                    current
                }
                SiteWaterOverlay::Printed => current,
                SiteWaterOverlay::None => [0; 4],
            })
    }

    /// What a spell costs this player now: what makes it dearer first, then what makes it cheaper.
    pub(super) fn changed_cost(
        &self,
        seat: Seat,
        (minion, rarity): (Option<&MinionFacts>, Option<crate::deck::Rarity>),
        printed: u64,
        to: Option<Cell>,
    ) -> u64 {
        use crate::ability::{CostedKind, CostedSites, StaticEffect};

        if minion.is_some_and(|minion| self.dragon_is_free(seat, minion, to)) {
            return 0;
        }
        let mut more: u64 = self
            .position
            .dearer_turns
            .iter()
            .filter(|dearer| {
                dearer.seat == seat
                    && dearer.turn == self.position.turn_number
                    && self.position.active_seat == seat
            })
            .map(|dearer| u64::from(dearer.amount))
            .sum();
        let mut less = u64::from(minion.is_some_and(|minion| self.knight_is_cheaper(seat, minion)));
        if self.rules.suppressors.costs {
            let units = self
                .position
                .units
                .iter()
                .filter(|unit| {
                    self.minion_facts_of(unit).static_program.is_some()
                        && !self.minion_abilities_lost(unit)
                })
                .map(|unit| self.suppressing_source(unit));
            for source in self.standing_sources().into_iter().chain(units) {
                for effect in source.program.iter().flat_map(|program| &program.effects) {
                    let StaticEffect::ChangeCosts {
                        cards,
                        more: dearer,
                        less: cheaper,
                        to: sites,
                    } = effect
                    else {
                        continue;
                    };
                    let there = match (sites, to) {
                        (None, _) => true,
                        (Some(_), None) => false,
                        (Some(CostedSites::Source), Some(cell)) => source.cells.contains(&cell),
                        (Some(CostedSites::NearSource), Some(cell)) => {
                            Self::footprints_nearby(source.cells, &[cell])
                        }
                    };
                    if there
                        && (minion.is_some() || cards.kind == CostedKind::Spell)
                        && cards.rarity.is_none_or(|wanted| rarity == Some(wanted))
                    {
                        more += u64::from(*dearer);
                        less += u64::from(*cheaper);
                    }
                }
            }
        }
        (printed + more).saturating_sub(less)
    }

    pub(super) fn thresholds_met(&self, seat: Seat, thresholds: Thresholds) -> bool {
        self.elemental_affinities(seat)
            .into_iter()
            .zip(thresholds.canonical())
            .all(|(available, required)| available >= required)
    }

    /// Every Aura conjuring one seat can afford, across every legal covered area.
    pub(super) fn aura_cast_descriptors(&self, seat: Seat) -> Vec<ActionDescriptor> {
        let player = &self.position.players[seat_index(seat)];
        let spellcasters = self.spellcasters(seat);
        let mut descriptors = Vec::new();
        for card in &player.hand_spellbook {
            let definition = &self.rules.cards[usize::from(card.card_id.0)];
            let CardFacts::Aura(facts) = &definition.facts else {
                continue;
            };
            if self.spell_funds(seat)
                < self.changed_cost(seat, (None, facts.rarity), facts.mana_cost, None)
                || !self.thresholds_met(seat, facts.thresholds)
            {
                continue;
            }
            for (_, caster_instance_id, element) in &spellcasters {
                if !Self::caster_element_accepts(*element, facts.thresholds)
                    || self.caster_refuses(caster_instance_id, facts.thresholds, facts.rarity)
                {
                    continue;
                }
                match facts.effect {
                    AuraEffect::ShelterAffectedSitesUntilControllerTurn
 | AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf
                    | AuraEffect::SilenceMinionsAtAffectedSites
            | AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites
        | AuraEffect::SilenceAffectedSitesAndArtifactsThere
        | AuraEffect::AffectedSitesAreFlooded
        | AuraEffect::Continuous
                    | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
                    | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                    | AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns
                    | AuraEffect::AtEndOfEachTurnScorchThenMoveWest(_)
                    | AuraEffect::AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree => {
                        descriptors.extend(Cell::SQUARE_AREAS.into_iter().map(|cells| {
                            ActionDescriptor::CastAura {
                                card_id: definition.id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                caster_instance_id: caster_instance_id.clone(),
                                cells: cells.to_vec(),
                            }
                        }));
                    }
                    AuraEffect::AtStartOfControllerTurnErupt(_) => {
                        for cell in Cell::ALL {
                            if self.surface_location_exists(cell) {
                                descriptors.push(ActionDescriptor::CastAura {
                                    card_id: definition.id.clone(),
                                    card_instance_id: card.instance_id.clone(),
                                    caster_instance_id: caster_instance_id.clone(),
                                    cells: vec![cell],
                                });
                            }
                        }
                    }
                    AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf => {
                        for cell in Cell::ALL {
                            if !self.site_accepts_start_turn_destroy_aura(cell) {
                                continue;
                            }
                            descriptors.push(ActionDescriptor::CastAura {
                                card_id: definition.id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                caster_instance_id: caster_instance_id.clone(),
                                cells: vec![cell],
                            });
                        }
                    }
                    AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree => {
                        for cell in Cell::ALL {
                            if !self.surface_location_exists(cell)
                                || !self.cell_is_nearby_spellcaster(
                                    seat,
                                    caster_instance_id,
                                    cell,
                                )
                            {
                                continue;
                            }
                            descriptors.push(ActionDescriptor::CastAura {
                                card_id: definition.id.clone(),
                                card_instance_id: card.instance_id.clone(),
                                caster_instance_id: caster_instance_id.clone(),
                                cells: vec![cell],
                            });
                        }
                    }
                }
            }
        }
        descriptors
    }

    pub(super) fn site_accepts_start_turn_destroy_aura(&self, cell: Cell) -> bool {
        let Some(site) = self.position.sites[cell.index()].as_ref() else {
            // Rubble is an Ordinary site.
            return self.position.rubble[cell.index()].is_some();
        };
        let CardFacts::Site(facts) = &self.rules.cards[usize::from(site.card.card_id.0)].facts
        else {
            return false;
        };
        // Rarity is not an ability, so a site that lost its abilities keeps it.
        (!facts.unique_or_legendary || self.trap_is_face_down(site, facts))
            && !self.site_is_fixed(cell)
    }

    pub(super) fn cell_is_nearby_spellcaster(
        &self,
        seat: Seat,
        caster_instance_id: &IdentityHash,
        cell: Cell,
    ) -> bool {
        let Ok((_, occupied)) = self.spellcaster_occupied_cells(seat, caster_instance_id) else {
            return false;
        };
        occupied.iter().any(|origin| {
            *origin == cell
                || origin
                    .bordering(crate::board::JoinedEdges::default())
                    .any(|candidate| candidate == cell)
                || origin
                    .diagonals(crate::board::JoinedEdges::default())
                    .any(|candidate| candidate == cell)
        })
    }

    pub(super) fn aura_public_value(&self, aura: &AuraPosition) -> Value {
        let mut value = json!({
            "cardId": self.rules.cards[usize::from(aura.card.card_id.0)].id,
            "cells": aura.cells,
            "controller": aura.controller,
            "instanceId": aura.card.instance_id,
            "owner": aura.card.owner,
            "turnCounters": aura.turn_counters,
        });
        if !aura.visited_cells.is_empty() {
            value["visitedCells"] = json!(aura.visited_cells.iter().collect::<Vec<_>>());
        }
        value
    }

    /// Offers every nearby empty cell a controlled flying site may settle into this turn.
    ///
    /// Flight is an air-affinity ability, so it stays available only while the controller still
    /// meets the printed threshold, and only once per turn for each individual site.
    pub(super) fn push_site_flight_actions(
        &self,
        seat: Seat,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        if self.elemental_affinities(seat)[3] < SITE_FLIGHT_AIR_THRESHOLD {
            return Ok(());
        }
        for source_cell in Cell::ALL {
            let Some(source) = self.position.sites[source_cell.index()].as_ref() else {
                continue;
            };
            let CardFacts::Site(facts) =
                &self.rules.cards[usize::from(source.card.card_id.0)].facts
            else {
                return Err(invalid("realm site lacks Site facts"));
            };
            if source.controller != seat
                || !facts.fly_to_nearby_void_once_per_turn_at_air_threshold
                || facts.cannot_be_moved_destroyed_or_modified
                || self.site_is_kept(source_cell)
                || self.site_abilities_lost(source_cell)
                || source.last_flight_turn == Some(self.position.turn_number)
            {
                continue;
            }
            let targets = source_cell
                .bordering(crate::board::JoinedEdges::default())
                .chain(source_cell.diagonals(crate::board::JoinedEdges::default()))
                .filter(|cell| {
                    self.position.sites[cell.index()].is_none()
                        && self.position.rubble[cell.index()].is_none()
                })
                .collect::<BTreeSet<_>>();
            for target_cell in targets {
                let descriptor = ActionDescriptor::FlySite {
                    source_site_instance_id: source.card.instance_id.clone(),
                    target_cell,
                };
                let label = descriptor
                    .state_independent_label()
                    .ok_or_else(|| invalid("site flight action requires a label"))?;
                self.push_action(actions, descriptor, label);
            }
        }
        Ok(())
    }

    /// Whether the seat's avatar or one of its minions on the surface is near this square.
    fn has_surface_ally_nearby(&self, seat: Seat, cell: Cell) -> bool {
        let near = |cells: &[Cell]| Self::footprints_nearby(cells, std::slice::from_ref(&cell));
        near(std::slice::from_ref(
            &self.position.players[seat_index(seat)].avatar.location,
        )) || self.position.units.iter().any(|unit| {
            unit.controller == seat
                && unit.region == Region::Surface
                && near(Self::unit_occupied_cells(unit))
        })
    }

    /// Whether an enemy of the seat is on top of this square.
    fn has_surface_enemy_on(&self, seat: Seat, cell: Cell) -> bool {
        self.position.players[seat_index(other_seat(seat))]
            .avatar
            .location
            == cell
            || self.position.units.iter().any(|unit| {
                unit.controller != seat
                    && unit.region == Region::Surface
                    && Self::unit_occupied_cells(unit).contains(&cell)
            })
    }

    /// The sites a continuous effect lets the seat cast this minion to, and whether it needs no
    /// threshold there.
    fn opened_sites(&self, seat: Seat, minion: &MinionFacts) -> Vec<(Cell, bool)> {
        use crate::ability::StaticEffect;

        if !self.rules.suppressors.opens {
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
        let mut open = Vec::new();
        for source in self.standing_sources().into_iter().chain(units) {
            for effect in source.program.iter().flat_map(|program| &program.effects) {
                if let StaticEffect::OpenSites {
                    anyone,
                    cards,
                    no_threshold,
                    ..
                } = effect
                    && (*anyone || source.controller == seat)
                    && cards.as_ref().is_none_or(|cards| {
                        minion
                            .subtypes
                            .iter()
                            .flatten()
                            .any(|subtype| subtype.as_str() == cards.subtype.as_str())
                            || cards.or_name_words.iter().any(|word| {
                                minion
                                    .name_words
                                    .iter()
                                    .any(|own| own.as_str() == word.as_str())
                            })
                    })
                {
                    open.extend(source.cells.iter().map(|cell| (*cell, *no_threshold)));
                }
            }
        }
        open
    }

    /// Where the seat may cast the minion, and for how much. Without the threshold it needs,
    /// only the sites that ask for none are left.
    pub(super) fn summon_destinations(
        &self,
        seat: Seat,
        minion: &MinionFacts,
    ) -> Vec<SummonDestination> {
        let opened = self.opened_sites(seat, minion);
        let mut destinations = self.priced_summon_destinations(seat, minion, &opened);
        if !self.thresholds_met(seat, minion.thresholds) {
            destinations.retain(|destination| {
                let cells = destination
                    .cells
                    .as_ref()
                    .map_or(std::slice::from_ref(&destination.cell), |cells| &cells[..]);
                destination.region != Some(LowerRegion::Void)
                    && opened
                        .iter()
                        .any(|(cell, no_threshold)| *no_threshold && cells.contains(cell))
            });
        }
        self.drop_closed_destinations(seat, minion, &mut destinations);
        destinations
    }

    /// Leaves out the places no minion of the seat can be summoned to.
    fn drop_closed_destinations(
        &self,
        seat: Seat,
        minion: &MinionFacts,
        destinations: &mut Vec<SummonDestination>,
    ) {
        destinations.retain(|destination| {
            let cells = match &destination.cells {
                Some(cells) => &cells[..],
                None if minion.occupies_outer_squares => &Cell::OUTER_SQUARES[..],
                None => std::slice::from_ref(&destination.cell),
            };
            !self.summon_kept_out(cells, seat)
        });
    }

    fn priced_summon_destinations(
        &self,
        seat: Seat,
        minion: &MinionFacts,
        opened: &[(Cell, bool)],
    ) -> Vec<SummonDestination> {
        use crate::facts::CastPlace;

        let Some(printed_cost) = minion.mana_cost.filter(|_| !minion.token) else {
            return Vec::new();
        };
        let summon_cell = |cell: Cell, enforce_outer_column_on_cell: bool| {
            if enforce_outer_column_on_cell
                && minion.must_be_cast_to_outer_column
                && !cell.in_outer_file()
            {
                return None;
            }
            let site = self.position.sites[cell.index()].as_ref()?;
            if site.controller != seat
                && !minion.summon_to_any_site
                && !opened.iter().any(|(open, _)| *open == cell)
                && match minion.cast_place {
                    Some(CastPlace::UnderAnySite) => false,
                    Some(CastPlace::SiteWithoutEnemies) => self.has_surface_enemy_on(seat, cell),
                    Some(CastPlace::OwnSiteWithEnemy | CastPlace::Burrowed) | None => true,
                }
                && !(self.temporary_low_power_cast_permission_active(seat)
                    && minion_cast_power(minion) <= 2)
            {
                return None;
            }
            let CardFacts::Site(site_facts) =
                &self.rules.cards[usize::from(site.card.card_id.0)].facts
            else {
                return None;
            };
            if minion.must_be_cast_away_from_allies && self.has_surface_ally_nearby(seat, cell) {
                return None;
            }
            if minion.cast_place == Some(CastPlace::OwnSiteWithEnemy)
                && !(site.controller == seat && self.has_surface_enemy_on(seat, cell))
            {
                return None;
            }
            if minion.must_be_cast_to_water_site && !self.is_water_site(cell) {
                return None;
            }
            if self.site_prevents_power_entry(
                cell,
                self.prospective_minion_entry_power(
                    seat,
                    minion,
                    std::slice::from_ref(&cell),
                    None,
                ),
            ) {
                return None;
            }
            let discount = u64::from(
                minion.ordinary
                    && site_facts.ordinary_minion_mana_discount
                    && !self.site_abilities_lost(cell),
            );
            Some(self.changed_cost(
                seat,
                (Some(minion), minion.rarity),
                printed_cost.saturating_sub(discount),
                Some(cell),
            ))
        };
        if minion.occupies_outer_squares {
            self.outer_squares_destination(seat, minion, |cell| summon_cell(cell, false))
        } else if minion.occupies_square_area_two {
            Self::minion_square_areas(minion)
                .filter(|cells| {
                    (!minion.must_be_cast_to_outer_column || cells[0].in_outer_file())
                        && self.square_allows_power_entry(
                            *cells,
                            self.prospective_minion_entry_power(seat, minion, cells, None),
                        )
                })
                .flat_map(|cells| {
                    self.square_area_summon_destinations(
                        minion,
                        cells,
                        |cell| summon_cell(cell, false),
                        false,
                    )
                })
                .collect()
        } else {
            // Under a site the minion could not be cast onto, only the levels below are open.
            let only_below = |cell: Cell| {
                minion.cast_place == Some(CastPlace::UnderAnySite)
                    && !minion.summon_to_any_site
                    && !opened.iter().any(|(open, _)| *open == cell)
                    && !(self.temporary_low_power_cast_permission_active(seat)
                        && minion_cast_power(minion) <= 2)
                    && self.position.sites[cell.index()]
                        .as_ref()
                        .is_some_and(|site| site.controller != seat)
            };
            let mut destinations = Cell::ALL
                .into_iter()
                .flat_map(|cell| {
                    summon_cell(cell, true)
                        .map(|mana_cost| self.summon_regions(minion, cell, mana_cost, false))
                        .unwrap_or_default()
                })
                .filter(|destination| destination.region.is_some() || !only_below(destination.cell))
                .filter(|destination| {
                    minion.cast_place != Some(CastPlace::Burrowed)
                        || destination.region == Some(LowerRegion::Underground)
                })
                .collect::<Vec<_>>();
            destinations.extend(self.void_summon_destinations(minion, printed_cost, false));
            destinations
        }
    }

    /// The one place for a minion that covers the whole edge: it needs one square there where the
    /// minion could go, and every site there must let it in.
    fn outer_squares_destination(
        &self,
        seat: Seat,
        minion: &MinionFacts,
        summon_cell: impl Fn(Cell) -> Option<u64>,
    ) -> Vec<SummonDestination> {
        let cells = Cell::OUTER_SQUARES;
        let power = self.prospective_minion_entry_power(seat, minion, &cells, None);
        if cells
            .iter()
            .any(|cell| self.site_prevents_power_entry(*cell, power))
        {
            return Vec::new();
        }
        cells
            .into_iter()
            .filter_map(|cell| summon_cell(cell).map(|mana_cost| (mana_cost, cell)))
            .min()
            .map(|(mana_cost, cell)| SummonDestination {
                cell,
                cells: None,
                mana_cost,
                region: None,
            })
            .into_iter()
            .collect()
    }

    /// Surface plus every lower layer the whole 2x2 can occupy.
    ///
    /// Underground needs land under every cell; underwater needs Water under every cell. A mixed
    /// square stays surface-only. Paid casts keep only the required layer; a free placement
    /// ignores that printed restriction the same way a 1x1 does.
    pub(super) fn square_area_summon_destinations(
        &self,
        minion: &MinionFacts,
        cells: SquareArea,
        summon_cell: impl Fn(Cell) -> Option<u64>,
        anywhere: bool,
    ) -> Vec<SummonDestination> {
        if cells
            .into_iter()
            .all(|cell| !self.surface_location_exists(cell))
        {
            return Self::square_area_void_destination(minion, cells, anywhere);
        }
        let Some(mana_cost) = (if minion.must_be_cast_to_water_site {
            cells
                .into_iter()
                .map(&summon_cell)
                .collect::<Option<Vec<_>>>()
                .and_then(|costs| costs.into_iter().min())
        } else {
            cells.into_iter().filter_map(summon_cell).min()
        }) else {
            return Vec::new();
        };
        if !cells
            .into_iter()
            .all(|cell| self.surface_location_exists(cell))
        {
            return Vec::new();
        }
        let destination = |region| SummonDestination {
            cell: cells[0],
            cells: Some(cells),
            mana_cost,
            region,
        };
        let mut destinations = Vec::new();
        let required = (!anywhere).then_some(minion.required_cast_region).flatten();
        if required.is_none() {
            destinations.push(destination(None));
        }
        if (minion.burrowing || self.summoned_with_burrowing(minion, &cells))
            && required != Some(RequiredCastRegion::Underwater)
            && cells
                .into_iter()
                .all(|cell| self.underground_location_exists(cell))
        {
            destinations.push(destination(Some(LowerRegion::Underground)));
        }
        if minion.submerge
            && required != Some(RequiredCastRegion::Underground)
            && cells.into_iter().all(|cell| self.is_water_site(cell))
        {
            destinations.push(destination(Some(LowerRegion::Underwater)));
        }
        destinations
    }

    /// One all-void 2x2, offered only to a Voidwalk minion.
    ///
    /// The whole footprint must be uncovered, the same way underground and underwater 2x2
    /// summons require every cell to exist in that layer. Mixed surface/void squares stay
    /// illegal. The void belongs to no site, so it charges the printed cost and ignores site
    /// control. A free placement ignores printed casting restrictions, so `anywhere` keeps
    /// every all-void square.
    pub(super) fn square_area_void_destination(
        minion: &MinionFacts,
        cells: SquareArea,
        anywhere: bool,
    ) -> Vec<SummonDestination> {
        let restricted_elsewhere =
            minion.required_cast_region.is_some() || minion.must_be_cast_to_water_site;
        if !minion.voidwalk || (!anywhere && restricted_elsewhere) {
            return Vec::new();
        }
        let mana_cost = if anywhere {
            0
        } else if let Some(cost) = minion.mana_cost.filter(|_| !minion.token) {
            cost
        } else {
            return Vec::new();
        };
        vec![SummonDestination {
            cell: cells[0],
            cells: Some(cells),
            mana_cost,
            region: Some(LowerRegion::Void),
        }]
    }

    /// The void beside every cell no site or rubble covers, offered only to a Voidwalk minion.
    ///
    /// The void belongs to no site, so it charges the printed cost and ignores site control. A
    /// free placement ignores the printed casting restrictions, so `anywhere` keeps every void.
    pub(super) fn void_summon_destinations(
        &self,
        minion: &MinionFacts,
        mana_cost: u64,
        anywhere: bool,
    ) -> Vec<SummonDestination> {
        let restricted_elsewhere =
            minion.required_cast_region.is_some() || minion.must_be_cast_to_water_site;
        if !minion.voidwalk || (!anywhere && restricted_elsewhere) {
            return Vec::new();
        }
        Cell::ALL
            .into_iter()
            .filter(|cell| !self.surface_location_exists(*cell))
            .filter(|cell| anywhere || !minion.must_be_cast_to_outer_column || cell.in_outer_file())
            .map(|cell| SummonDestination {
                cell,
                cells: None,
                mana_cost,
                region: Some(LowerRegion::Void),
            })
            .collect()
    }

    /// Names a summon destination, qualifying the cell only when it leaves the surface.
    pub(super) fn summon_destination_label(destination: &SummonDestination) -> String {
        match destination.region {
            None => destination.cell.to_string(),
            Some(region) => location_label(Location {
                cell: destination.cell,
                region: region.into(),
            }),
        }
    }

    /// The surface placement plus every lower layer the minion's own region abilities reach.
    ///
    /// A free placement ignores the printed cast-region restriction, so `anywhere` keeps every
    /// layer the minion could survive in rather than only the one it must be cast into.
    pub(super) fn summon_regions(
        &self,
        minion: &MinionFacts,
        cell: Cell,
        mana_cost: u64,
        anywhere: bool,
    ) -> Vec<SummonDestination> {
        let required = (!anywhere).then_some(minion.required_cast_region).flatten();
        let mut destinations = Vec::new();
        let mut offer = |region: Option<LowerRegion>| {
            destinations.push(SummonDestination {
                cell,
                cells: None,
                mana_cost,
                region,
            });
        };
        if required.is_none() {
            offer(None);
        }
        if (minion.burrowing || self.summoned_with_burrowing(minion, &[cell]))
            && required != Some(RequiredCastRegion::Underwater)
            && self.underground_location_exists(cell)
        {
            offer(Some(LowerRegion::Underground));
        }
        if minion.submerge
            && required != Some(RequiredCastRegion::Underground)
            && self.is_water_site(cell)
        {
            offer(Some(LowerRegion::Underwater));
        }
        destinations
    }

    pub(super) fn temporary_low_power_cast_permission_active(&self, seat: Seat) -> bool {
        self.position.players[seat_index(seat)].cast_minions_up_to_power_two_to_any_site_turn
            == Some(self.position.turn_number)
    }

    /// Enumerates the placements a free summon grants: any existing surface location, ignoring
    /// site control, mana, affinity thresholds, and the printed casting restrictions.
    /// Power-threshold site entry still uses the minion's prospective power on that cell
    /// or 2x2 footprint.
    pub(super) fn free_summon_destinations(
        &self,
        seat: Seat,
        minion: &MinionFacts,
    ) -> Vec<SummonDestination> {
        let mut destinations = self.free_summon_places(seat, minion);
        self.drop_closed_destinations(seat, minion, &mut destinations);
        destinations
    }

    fn free_summon_places(&self, seat: Seat, minion: &MinionFacts) -> Vec<SummonDestination> {
        if minion.occupies_outer_squares {
            self.outer_squares_destination(seat, minion, |cell| {
                self.surface_location_exists(cell).then_some(0)
            })
        } else if minion.occupies_square_area_two {
            Self::minion_square_areas(minion)
                .filter(|cells| {
                    self.square_allows_power_entry(
                        *cells,
                        self.prospective_minion_entry_power(seat, minion, cells, None),
                    )
                })
                .flat_map(|cells| {
                    let summon_cell = |cell: Cell| self.surface_location_exists(cell).then_some(0);
                    self.square_area_summon_destinations(minion, cells, summon_cell, true)
                })
                .collect()
        } else {
            let may_enter = |cell: Cell| {
                self.surface_location_exists(cell)
                    && self.teleport_entry_allowed(
                        Location {
                            cell,
                            region: Region::Surface,
                        },
                        seat,
                        self.prospective_minion_entry_power(
                            seat,
                            minion,
                            std::slice::from_ref(&cell),
                            None,
                        ),
                    )
            };
            let mut destinations = Cell::ALL
                .into_iter()
                .filter(|cell| may_enter(*cell))
                .flat_map(|cell| self.summon_regions(minion, cell, 0, true))
                .collect::<Vec<_>>();
            destinations.extend(self.void_summon_destinations(minion, 0, true));
            destinations
        }
    }

    pub(super) fn magic_token_summon_cells(
        &self,
        seat: Seat,
        token_card_id: &str,
    ) -> Result<Vec<Cell>, GameError> {
        let enemy = other_seat(seat);
        let mut cells = Vec::new();
        for cell in self.controlled_site_cells(seat) {
            let borders_enemy =
                cell.bordering(crate::board::JoinedEdges::default())
                    .any(|bordering| {
                        self.position.sites[bordering.index()]
                            .as_ref()
                            .is_some_and(|site| site.controller == enemy)
                    });
            if borders_enemy && self.token_may_enter_cell(seat, token_card_id, cell)? {
                cells.push(cell);
            }
        }
        Ok(cells)
    }

    pub(super) fn push_action(
        &self,
        actions: &mut Vec<IssuedAction>,
        descriptor: ActionDescriptor,
        label: String,
    ) {
        let seat = self.acting_controller();
        actions.push(IssuedAction {
            descriptor,
            label,
            seat,
            state_version: self.position.state_version,
        });
    }

    /// Cells where `seat` may play the site card `site`: the ordinary rule, plus the empty
    /// corners of the realm when that card allows them, once its Avatar stands on a site or Rubble.
    pub(super) fn legal_site_cells(&self, seat: Seat, site: &SiteFacts) -> Vec<Cell> {
        self.with_allowed_corners(seat, self.ordinary_site_cells(seat), site)
    }

    /// Adds to the ordinary cells of a seat those that the site card `site` allows besides.
    pub(super) fn with_allowed_corners(
        &self,
        seat: Seat,
        ordinary: Vec<Cell>,
        site: &SiteFacts,
    ) -> Vec<Cell> {
        let mut cells = ordinary;
        // An Avatar in the void must first get a site under it (Codex af65379e).
        let avatar = self.position.players[seat_index(seat)].avatar.location;
        if site.playable_at_realm_corner && self.surface_location_exists(avatar) {
            cells.extend(Cell::ALL.into_iter().filter(|cell| {
                cell.is_realm_corner() && self.position.sites[cell.index()].is_none()
            }));
            cells.sort_unstable();
            cells.dedup();
        }
        cells
    }

    pub(super) fn ordinary_site_cells(&self, seat: Seat) -> Vec<Cell> {
        let player = &self.position.players[seat_index(seat)];
        let controlled_cells: Vec<_> = self.controlled_site_cells(seat).collect();
        if controlled_cells.is_empty() {
            let minimum_distance = Cell::ALL
                .into_iter()
                .filter(|cell| self.position.sites[cell.index()].is_none())
                .map(|cell| player.avatar.location.manhattan_distance(cell))
                .min();
            return Cell::ALL
                .into_iter()
                .filter(|cell| self.position.sites[cell.index()].is_none())
                .filter(|cell| {
                    Some(player.avatar.location.manhattan_distance(*cell)) == minimum_distance
                })
                .collect();
        }
        // A site goes onto the void or Rubble, never onto a site, whatever Aura covers it.
        let mut cells: BTreeSet<Cell> = controlled_cells
            .iter()
            .flat_map(|cell| cell.bordering(crate::board::JoinedEdges::default()))
            .filter(|cell| self.position.sites[cell.index()].is_none())
            .collect();
        // An Avatar in the void must first get a site under it, however far from the player's
        // other sites (Codex af65379e).
        if !self.surface_location_exists(player.avatar.location) {
            cells.insert(player.avatar.location);
        }
        cells.into_iter().collect()
    }
}
