//! Floods that an ability puts on one site, each with its own start and end.
//!
//! A flood belongs to the exact site or Rubble it was put on: it moves with that site and is
//! gone once that site has left. It takes its place among the terrain Auras by age.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::ability::{ChoiceSiteArea, FloodDuration};
use effect::{EffectSource, RealmReference, SiteDestinationReference};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SiteFlood {
    site: SiteDestinationReference,
    source: RealmReference,
    duration: FloodDuration,
    /// The terrain Auras that were in the realm first; every other one is newer.
    older_auras: Vec<RealmReference>,
}

impl SiteFlood {
    pub(super) fn follow(&mut self, moved: &[(Cell, Cell)]) {
        self.site.follow(moved);
    }

    pub(super) fn value(&self) -> Value {
        json!({
            "duration": self.duration,
            "olderAuras": self.older_auras.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "site": self.site.value(),
            "source": self.source.value(),
        })
    }
}

/// A minion that floods the site it is at, with its age among the terrain Auras. Whether it
/// floods anything, and what, is read from the realm each time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FloodSource {
    unit: RealmReference,
    /// The terrain Auras that were in the realm when it entered.
    older_auras: Vec<RealmReference>,
}

impl FloodSource {
    pub(super) fn value(&self) -> Value {
        json!({
            "olderAuras": self.older_auras.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "unit": self.unit.value(),
        })
    }
}

/// One flooding minion as if it stood elsewhere, for the later steps of its own path.
#[derive(Clone, Copy)]
pub(super) struct MovedFlood<'a> {
    source: &'a RealmReference,
    at: Cell,
}

pub(super) fn floods_own_site(facts: &CardFacts) -> bool {
    matches!(facts, CardFacts::Minion(facts)
        if facts.static_program.as_deref().is_some_and(crate::ability::StaticProgram::floods_own_site))
}

impl MovedFlood<'_> {
    /// Where `unit` is taken to stand, when it is the one that moved.
    pub(super) fn cell_of(self, unit: &UnitPosition) -> Option<Cell> {
        self.source.matches(&unit.card).then_some(self.at)
    }
}

/// Whether a minion decides, by where it is, whether a site is water.
pub(super) fn changes_own_terrain(facts: &MinionFacts) -> bool {
    facts.site_provides_no_threshold
        || facts
            .static_program
            .as_deref()
            .is_some_and(crate::ability::StaticProgram::floods_own_site)
}

impl Game {
    /// Records the age of a flooding minion that has just entered or become another card.
    pub(super) fn record_flood_source(&mut self, instance_id: &IdentityHash) {
        if !self.rules.has_continuous_flood {
            return;
        }
        let units = &self.position.units;
        self.position.flood_sources.retain(|source| {
            source.unit.instance_id() != instance_id
                && units.iter().any(|unit| source.unit.matches(&unit.card))
        });
        let Some(unit) = units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .filter(|unit| {
                floods_own_site(&self.rules.cards[usize::from(unit.card.card_id.0)].facts)
            })
            .map(|unit| RealmReference::from_card(&unit.card))
        else {
            return;
        };
        let older_auras = self.terrain_aura_references();
        self.position
            .flood_sources
            .push(FloodSource { unit, older_auras });
    }

    fn terrain_aura_references(&self) -> Vec<RealmReference> {
        self.position
            .auras
            .iter()
            .filter(|aura| self.aura_changes_site_water(aura))
            .map(|aura| RealmReference::from_card(&aura.card))
            .collect()
    }

    /// Whether some minion in this game floods sites or switches their affinity off.
    pub(super) fn has_minion_terrain(&self) -> bool {
        self.rules.has_continuous_flood
            || self.rules.has_affinity_suppression
            || self.has_affinity_marks()
    }

    /// Brings the layers below every site up to date with the terrain minions carry. Nothing else
    /// has to happen when it starts, moves or ends, because terrain is read live.
    pub(super) fn settle_carried_flood_layers(&mut self) {
        if self.has_minion_terrain() {
            self.settle_overlay_layers(&Cell::ALL);
        }
    }

    /// The mover, when it takes water, or the lack of it, along.
    pub(super) fn carried_terrain(&self, mover: &IdentityHash) -> Option<RealmReference> {
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *mover)
            .filter(|unit| {
                matches!(&self.rules.cards[usize::from(unit.card.card_id.0)].facts,
                    CardFacts::Minion(facts) if changes_own_terrain(facts))
            })
            .map(|unit| RealmReference::from_card(&unit.card))
    }

    /// Whether `location` exists for a minion that has already walked to `at` with its terrain.
    pub(super) fn location_exists_along_flood(
        &self,
        source: Option<&RealmReference>,
        at: Cell,
        location: Location,
    ) -> bool {
        let moved = source.map(|source| MovedFlood { source, at });
        match (moved, location.region) {
            (Some(_), Region::Underwater) => self.is_water_site_with(location.cell, moved),
            (Some(_), Region::Underground) => {
                self.surface_location_exists(location.cell)
                    && !self.is_water_site_with(location.cell, moved)
            }
            _ => self.location_exists_in_region(location.cell, location.region),
        }
    }

    /// The ages of the floods that minions on or under `cell` give it.
    fn carried_flood_ages(&self, cell: Cell, moved: Option<MovedFlood<'_>>) -> Vec<usize> {
        self.position
            .flood_sources
            .iter()
            .filter(|source| {
                self.position
                    .units
                    .iter()
                    .find(|unit| source.unit.matches(&unit.card))
                    .is_some_and(|unit| {
                        let at = moved
                            .filter(|moved| *moved.source == source.unit)
                            .map_or(unit.location, |moved| moved.at);
                        at == cell
                            && unit.region != Region::Void
                            && !self.minion_abilities_lost(unit)
                    })
            })
            .map(|source| self.age_after(&source.older_auras))
            .collect()
    }

    /// How many of the current Auras come before something that is newer than `older` only.
    fn age_after(&self, older: &[RealmReference]) -> usize {
        self.position
            .auras
            .iter()
            .rposition(|aura| older.iter().any(|older| older.matches(&aura.card)))
            .map_or(0, |index| index + 1)
    }

    /// How many of the current Auras are older than each flood on `cell`.
    pub(super) fn site_flood_ages(&self, cell: Cell, moved: Option<MovedFlood<'_>>) -> Vec<usize> {
        let mut ages = self.carried_flood_ages(cell, moved);
        let attached = self
            .position
            .site_floods
            .iter()
            .filter(|flood| self.site_destination_cell(&flood.site) == Some(cell))
            .map(|flood| self.age_after(&flood.older_auras));
        ages.extend(attached);
        ages
    }

    /// Whether a square has no unit, artifact or Aura at any level (Codex, "Empty Site").
    fn nothing_at(&self, cell: Cell) -> bool {
        !self
            .position
            .units
            .iter()
            .any(|unit| Self::unit_occupied_cells(unit).contains(&cell))
            && self
                .position
                .players
                .iter()
                .all(|player| player.avatar.location != cell)
            && !self
                .position
                .auras
                .iter()
                .any(|aura| aura.cells.contains(&cell))
            && !self.position.artifacts.iter().any(|artifact| {
                self.artifact_location(artifact)
                    .is_ok_and(|place| place.cell == cell)
            })
    }

    /// The sites an ability may choose as it resolves, Rubble included.
    pub(super) fn choice_sites(
        &self,
        source: &EffectSource,
        area: ChoiceSiteArea,
    ) -> Result<Vec<Cell>, GameError> {
        // A site is adjacent to every layer beside it, the void included.
        let (_, anchor) = self.effect_anchor(source)?;
        let mut cells = BTreeSet::new();
        match area {
            ChoiceSiteArea::Allied => cells.extend(Cell::ALL.into_iter().filter(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| site.controller == source.controller)
            })),
            ChoiceSiteArea::OtherThanTarget => cells.extend(Cell::ALL),
            ChoiceSiteArea::EmptyInOwnBackRow => {
                cells.extend(Cell::ALL.into_iter().filter(|cell| {
                    cell.rank_index()
                        == match source.controller {
                            super::Seat::North => 3,
                            super::Seat::South => 0,
                        }
                }))
            }
            ChoiceSiteArea::NearSource
            | ChoiceSiteArea::EmptyNearSource
            | ChoiceSiteArea::RiverNearSource
            | ChoiceSiteArea::DesertNearSource => cells.extend(self.sites_near(&anchor)),
            ChoiceSiteArea::BorderingSource => cells.extend(
                anchor
                    .iter()
                    .flat_map(|cell| cell.bordering(crate::board::JoinedEdges::default()))
                    .filter(|cell| !anchor.contains(cell)),
            ),
            ChoiceSiteArea::AdjacentToSource
            | ChoiceSiteArea::AdjacentRubble
            | ChoiceSiteArea::AdjacentWithoutAvatar => {
                for cell in anchor {
                    cells.insert(cell);
                    cells.extend(cell.bordering(crate::board::JoinedEdges::default()));
                }
            }
            ChoiceSiteArea::NearSourceBodyOfWater => {
                for cell in anchor
                    .into_iter()
                    .flat_map(|cell| self.body_of_water(cell))
                    .collect::<BTreeSet<_>>()
                {
                    cells.insert(cell);
                    cells.extend(cell.bordering(crate::board::JoinedEdges::default()));
                    cells.extend(cell.diagonals(crate::board::JoinedEdges::default()));
                }
            }
        }
        cells.retain(|cell| self.surface_location_exists(*cell));
        if matches!(
            area,
            ChoiceSiteArea::EmptyInOwnBackRow | ChoiceSiteArea::EmptyNearSource
        ) {
            cells.retain(|cell| {
                self.position.sites[cell.index()].is_some() && self.nothing_at(*cell)
            });
        }
        let named = match area {
            ChoiceSiteArea::RiverNearSource => Some("River"),
            ChoiceSiteArea::DesertNearSource => Some("Desert"),
            _ => None,
        };
        if let Some(named) = named {
            cells.retain(|cell| self.site_genesis_named(*cell, named).is_some());
        }
        if area == ChoiceSiteArea::AdjacentWithoutAvatar {
            cells.retain(|cell| {
                self.position.sites[cell.index()].is_some()
                    && self
                        .position
                        .players
                        .iter()
                        .all(|player| player.avatar.location != *cell)
            });
        }
        if area == ChoiceSiteArea::AdjacentRubble {
            cells.retain(|cell| self.position.rubble[cell.index()].is_some());
        }
        Ok(cells.into_iter().collect())
    }

    /// Floods the chosen site, ending the older flood of the same ability in the same moment.
    /// Returns whether the realm has to settle.
    pub(super) fn flood_site(
        &mut self,
        site: Option<&SiteDestinationReference>,
        source: &RealmReference,
        duration: FloodDuration,
        outcomes: &mut OutcomeLog<'_>,
    ) -> bool {
        self.flood_sites(
            site.into_iter().cloned().collect(),
            source,
            duration,
            outcomes,
        )
    }

    /// Floods the sites all at once, ending the older floods of the same ability in the same
    /// moment. Sites that have left or cannot be modified stay as they are. Returns whether the
    /// realm has to settle.
    pub(super) fn flood_sites(
        &mut self,
        sites: Vec<SiteDestinationReference>,
        source: &RealmReference,
        duration: FloodDuration,
        outcomes: &mut OutcomeLog<'_>,
    ) -> bool {
        let sites: Vec<_> = sites
            .into_iter()
            .filter_map(|site| {
                let cell = self.site_destination_cell(&site)?;
                (!self.site_cannot_be_modified(cell)).then_some((site, cell))
            })
            .collect();
        if sites.is_empty() {
            return false;
        }
        let ended = match duration {
            FloodDuration::UntilUsedAgain => self.remove_site_floods(|flood| {
                flood.duration == FloodDuration::UntilUsedAgain && flood.source == *source
            }),
            FloodDuration::ThisTurn | FloodDuration::Lasting => Vec::new(),
        };
        let older_auras = self.terrain_aura_references();
        let mut changed = ended.clone();
        for (site, cell) in sites {
            outcomes.push("site-flooded", || {
                json!({
                    "cell": cell,
                    "duration": duration,
                    "endedFloodCells": ended,
                    "instanceId": site.instance_id(),
                    "sourceInstanceId": source.instance_id(),
                })
            });
            self.position.site_floods.push(SiteFlood {
                site,
                source: source.clone(),
                duration,
                older_auras: older_auras.clone(),
            });
            changed.push(cell);
        }
        self.settle_overlay_layers(&changed);
        true
    }

    pub(super) fn site_cannot_be_modified(&self, cell: Cell) -> bool {
        self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
                )
            })
            || self.site_is_kept(cell)
    }

    /// Ends every flood that lasts for the turn. Returns whether the caller has to settle.
    pub(super) fn end_this_turn_floods(&mut self, outcomes: &mut OutcomeLog<'_>) -> bool {
        let ended = self.remove_site_floods(|flood| flood.duration == FloodDuration::ThisTurn);
        for cell in &ended {
            outcomes.push("site-flood-ended", || json!({ "cell": cell }));
        }
        self.settle_overlay_layers(&ended);
        !ended.is_empty()
    }

    /// Forgets the floods of a site or Rubble that is no longer in the realm.
    pub(super) fn drop_departed_site_floods(&mut self) {
        if self.position.site_floods.is_empty() {
            return;
        }
        let mut floods = std::mem::take(&mut self.position.site_floods);
        floods.retain(|flood| self.site_destination_cell(&flood.site).is_some());
        self.position.site_floods = floods;
    }

    /// Ends the floods on Rubble that was destroyed again. The new Rubble keeps the identity of
    /// the old, but nothing that was put on the old. The caller settles the realm.
    pub(super) fn end_floods_on_destroyed_rubble(&mut self, cell: Cell) {
        let ended = self.remove_site_floods(|flood| {
            matches!(&flood.site, SiteDestinationReference::Rubble { cell: on, .. } if *on == cell)
        });
        self.settle_overlay_layers(&ended);
    }

    /// The floods on `cell` as every player sees them.
    pub(super) fn site_floods_public_value(&self, cell: Cell) -> Option<Value> {
        let floods: Vec<_> = self
            .position
            .site_floods
            .iter()
            .filter(|flood| self.site_destination_cell(&flood.site) == Some(cell))
            .map(|flood| {
                json!({
                    "duration": flood.duration,
                    "sourceInstanceId": flood.source.instance_id(),
                })
            })
            .collect();
        (!floods.is_empty()).then(|| json!(floods))
    }

    /// Removes the matching floods and returns the squares they were on.
    fn remove_site_floods(&mut self, ends: impl Fn(&SiteFlood) -> bool) -> Vec<Cell> {
        let (ended, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.position.site_floods)
            .into_iter()
            .partition(ends);
        self.position.site_floods = kept;
        ended
            .iter()
            .filter_map(|flood| self.site_destination_cell(&flood.site))
            .collect()
    }
}
