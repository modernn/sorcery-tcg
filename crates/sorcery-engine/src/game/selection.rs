//! Shared spatial selection for ability declarations and resolution checks.

use crate::ability::SiteTerrain;

use super::ability::{SelectionSpec, SpatialRelation};
use crate::ability::TargetPower;

use super::{
    Cell, Game, GameError, IdentityHash, Location, MagicChoice, Region, Seat, UnitKind, UnitQuery,
    UnitTarget,
};
use crate::ability::UnitFilter;

impl Game {
    pub(super) fn selection_cells(
        &self,
        region: Region,
        anchor: &[Cell],
        relation: SpatialRelation,
    ) -> Option<Vec<Cell>> {
        match relation {
            SpatialRelation::Anywhere => None,
            SpatialRelation::Nearby | SpatialRelation::Adjacent => Some(
                Cell::ALL
                    .into_iter()
                    .filter(|cell| {
                        let target = std::slice::from_ref(cell);
                        match relation {
                            SpatialRelation::Nearby => Self::footprints_nearby(anchor, target),
                            SpatialRelation::Adjacent => {
                                Self::footprints_here_or_bordering(anchor, target)
                            }
                            _ => unreachable!("geometric relation"),
                        }
                    })
                    .collect(),
            ),
            SpatialRelation::Here => Some(anchor.to_vec()),
            SpatialRelation::AdjacentSites | SpatialRelation::BorderingSites => Some(
                Cell::ALL
                    .into_iter()
                    .filter(|cell| {
                        Self::footprints_here_or_bordering(anchor, std::slice::from_ref(cell))
                            && self.surface_location_exists(*cell)
                            && !(relation == SpatialRelation::BorderingSites
                                && anchor.contains(cell))
                    })
                    .collect(),
            ),
            SpatialRelation::SourceSite => Some(anchor.to_vec()),
            SpatialRelation::SourceRivers => Some(self.joined_rivers(anchor)),
            SpatialRelation::Measured(steps) => Some(
                self.locations_within_measured_steps_from_cells(anchor, region, steps)
                    .into_iter()
                    .map(|location| location.cell)
                    .collect(),
            ),
            SpatialRelation::SourceBodyOfWater => Some(
                anchor
                    .iter()
                    .flat_map(|cell| self.body_of_water(*cell))
                    .collect(),
            ),
        }
    }

    /// The Rivers joined edge to edge with the one on `anchor`; nothing when that is none.
    fn joined_rivers(&self, anchor: &[Cell]) -> Vec<Cell> {
        let river = |cell: Cell| {
            self.position.sites[cell.index()].as_ref().is_some_and(|site| {
                matches!(&self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    super::CardFacts::Site(facts) if facts.is_river && !self.trap_is_face_down(site, facts))
            })
        };
        let mut rivers: Vec<_> = anchor.iter().copied().filter(|cell| river(*cell)).collect();
        let mut index = 0;
        while let Some(&cell) = rivers.get(index) {
            index += 1;
            for next in cell.bordering(crate::board::JoinedEdges::default()) {
                if river(next) && !rivers.contains(&next) {
                    rivers.push(next);
                }
            }
        }
        rivers.sort_unstable();
        rivers
    }

    pub(super) fn selected_locations(
        &self,
        region: Region,
        anchor: &[Cell],
        relation: SpatialRelation,
    ) -> Vec<Location> {
        let cells = self
            .selection_cells(region, anchor, relation)
            .unwrap_or_else(|| Cell::ALL.to_vec());
        if relation.reaches_every_level() {
            return cells
                .into_iter()
                .flat_map(|cell| {
                    [Region::Surface, Region::Underground, Region::Underwater]
                        .map(|region| Location { cell, region })
                })
                .filter(|location| self.location_exists_in_region(location.cell, location.region))
                .collect();
        }
        cells
            .into_iter()
            .filter(|cell| self.location_exists_in_region(*cell, region))
            .map(|cell| Location { cell, region })
            .collect()
    }

    /// The sites and Rubble a source in `region` can target, each as its surface. A source below
    /// the surface reaches only sites with its own layer, and one in the void reaches none.
    pub(super) fn selected_sites(
        &self,
        region: Region,
        anchor: &[Cell],
        relation: SpatialRelation,
        terrain: Option<SiteTerrain>,
    ) -> Vec<Location> {
        if region == Region::Void {
            return Vec::new();
        }
        // Distance is counted through the source's own layer.
        self.selected_locations(region, anchor, relation)
            .into_iter()
            .map(|location| Location {
                region: Region::Surface,
                ..location
            })
            .filter(|site| match terrain {
                None => true,
                Some(SiteTerrain::Water) => self.is_water_site(site.cell),
            })
            .collect()
    }

    /// Shared declaration/resolution reach, in square order with no anchor in the action.
    pub(super) fn anchored_locations(
        &self,
        controller: Seat,
        region: Region,
        caster_cells: &[Cell],
        relation: SpatialRelation,
        or_near: Option<UnitFilter>,
    ) -> Result<Vec<Location>, GameError> {
        let mut cells = caster_cells.to_vec();
        if let Some(filter) = or_near {
            for unit in &self.position.units {
                if unit.controller == controller
                    && unit.region == region
                    && self.minion_subtype_membership(unit, filter.subtype.as_str(), false)?
                {
                    cells.extend_from_slice(Self::unit_occupied_cells(unit));
                }
            }
        }
        Ok(self.selected_locations(region, &cells, relation))
    }

    pub(super) fn selected_units(
        &self,
        query: UnitQuery<'_>,
        relation: SpatialRelation,
        targeted_by: Option<Seat>,
    ) -> Vec<UnitTarget> {
        // A body of water is one whole: its surface and everything underwater.
        let through_levels =
            relation == SpatialRelation::SourceBodyOfWater || relation.reaches_every_level();
        let region = query.region.filter(|_| !through_levels);
        let cells = match query.region {
            Some(region) => self.selection_cells(region, query.cells.unwrap_or(&[]), relation),
            None if relation == SpatialRelation::Anywhere => None,
            None => return Vec::new(),
        };
        let query = UnitQuery {
            region,
            cells: cells.as_deref(),
            ..query
        };
        self.query_units_for(query, targeted_by)
            .into_iter()
            .map(|(instance_id, kind, seat)| match kind {
                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
            })
            .collect()
    }

    /// Artifacts in the anchor's region, carried ones included, in play order. A bearer's
    /// Stealth or Ward does not cover what it carries.
    pub(super) fn selected_artifacts(
        &self,
        region: Region,
        anchor: &[Cell],
        relation: SpatialRelation,
    ) -> Vec<IdentityHash> {
        let cells = self.selection_cells(region, anchor, relation);
        self.position
            .artifacts
            .iter()
            .filter(|artifact| {
                self.artifact_location(artifact).is_ok_and(|location| {
                    location.region == region
                        && cells
                            .as_ref()
                            .is_none_or(|cells| cells.contains(&location.cell))
                })
            })
            .map(|artifact| artifact.card.instance_id.clone())
            .collect()
    }

    /// Whether a target's power allows it now. Attack and defense count by their average, and a
    /// source that is no unit has no power to be under.
    pub(super) fn target_power_matches(
        &self,
        target: &UnitTarget,
        power: Option<TargetPower>,
        source: Option<&IdentityHash>,
    ) -> bool {
        let Some(TargetPower::LessThanSource) = power else {
            return true;
        };
        let current = |instance_id: &IdentityHash| {
            let unit = self
                .position
                .units
                .iter()
                .find(|unit| unit.card.instance_id == *instance_id)?;
            Some(self.minion_damage_stats(unit).ok()?.1.current_power)
        };
        source
            .and_then(current)
            .zip(current(target.instance_id()))
            .is_some_and(|(source, target)| target < source)
    }

    /// The power of a minion in the realm, its bonuses included.
    pub(super) fn minion_power_now(&self, instance_id: &IdentityHash) -> Result<u16, GameError> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        Ok(self.minion_damage_stats(unit)?.1.current_power)
    }

    /// Whether this is a minion in the realm that is an artifact too.
    pub(super) fn is_artifact_minion(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| self.minion_facts_of(unit).also_artifact)
    }

    /// Whether this is a minion in the realm that is disabled now, for any reason.
    pub(super) fn is_disabled_minion(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .any(|unit| unit.card.instance_id == *instance_id && self.minion_is_disabled(unit))
    }

    /// Whether a declared target fits a selection for disabled, or disabled or Immobile, minions.
    pub(super) fn target_condition_matches(
        &self,
        instance_id: &IdentityHash,
        disabled: bool,
        or_immobile: bool,
    ) -> bool {
        !disabled
            || self.is_disabled_minion(instance_id)
            || (or_immobile && self.is_immobile_minion(instance_id))
    }

    /// Whether a unit has the subtype a selection asks for. Only a minion has any.
    pub(super) fn target_subtype_matches(
        &self,
        instance_id: &IdentityHash,
        subtype: Option<crate::ability::SubtypeName>,
    ) -> bool {
        let Some(subtype) = subtype else {
            return true;
        };
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| {
                self.minion_has_subtype(unit, subtype.as_str())
                    .unwrap_or(false)
            })
    }

    /// Whether this is a minion that cannot move now, by its own Immobile or by an area's.
    fn is_immobile_minion(&self, instance_id: &IdentityHash) -> bool {
        self.position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .is_some_and(|unit| {
                self.minion_has_keyword(unit, self.minion_facts_of(unit).immobile, false)
                    || !self.cannot_be_immobilized(unit)
                        && Self::unit_occupied_cells(unit).iter().any(|cell| {
                            self.location_is_immobilized(
                                Location {
                                    cell: *cell,
                                    region: unit.region,
                                },
                                true,
                            )
                        })
            })
    }

    /// Every choice a selection offers, without the units its source card can't affect.
    pub(super) fn selection_choices(
        &self,
        seat: Seat,
        source: Option<&IdentityHash>,
        anchor: (Region, &[Cell]),
        selection: Option<SelectionSpec>,
    ) -> Vec<MagicChoice> {
        let mut choices = self.unshielded_selection_choices(seat, source, anchor, selection);
        let sites = self.position.sites.iter().flatten().map(|site| &site.card);
        let artifacts = self.position.artifacts.iter().map(|item| &item.card);
        if let Some(card) = sites
            .chain(artifacts)
            .find(|card| source == Some(&card.instance_id))
        {
            self.retain_targetable(card.card_id, &mut choices);
        }
        choices
    }

    /// Every way to declare the selection for an ability whose source stands on `anchor`.
    fn unshielded_selection_choices(
        &self,
        seat: Seat,
        source: Option<&IdentityHash>,
        (region, anchor): (Region, &[Cell]),
        selection: Option<SelectionSpec>,
    ) -> Vec<MagicChoice> {
        match selection {
            None => vec![MagicChoice::default()],
            Some(SelectionSpec::Unit {
                kind,
                relation,
                power,
                controller,
                exclude_source,
                disabled,
                or_immobile,
                subtype,
            }) => self
                .selected_units(
                    UnitQuery {
                        region: Some(region),
                        cells: Some(anchor),
                        kind,
                        controller: controller.map(|who| who.seat(seat)),
                        exclude: source.filter(|_| exclude_source),
                    },
                    relation,
                    Some(seat),
                )
                .into_iter()
                .filter(|target| {
                    self.target_power_matches(target, power, source)
                        && self.target_condition_matches(
                            target.instance_id(),
                            disabled,
                            or_immobile,
                        )
                        && self.target_subtype_matches(target.instance_id(), subtype)
                })
                .map(|target| MagicChoice {
                    target: Some(target),
                    ..MagicChoice::default()
                })
                .collect(),
            Some(SelectionSpec::MinionOrArtifact { relation, disabled }) => {
                let mut choices = self.selection_choices(
                    seat,
                    source,
                    (region, anchor),
                    Some(SelectionSpec::Unit {
                        controller: None,
                        kind: Some(UnitKind::Minion),
                        relation,
                        power: None,
                        exclude_source: false,
                        disabled: false,
                        or_immobile: false,
                        subtype: None,
                    }),
                );
                // A minion that is an artifact too needs no disabling.
                choices.retain(|choice| {
                    !disabled
                        || choice.target.as_ref().is_some_and(|target| {
                            self.is_disabled_minion(target.instance_id())
                                || self.is_artifact_minion(target.instance_id())
                        })
                });
                choices.extend(
                    self.selected_artifacts(region, anchor, relation)
                        .into_iter()
                        .filter(|instance_id| !self.artifact_hidden_from(seat, instance_id))
                        .map(|instance_id| MagicChoice {
                            target_artifact_instance_id: Some(instance_id),
                            ..MagicChoice::default()
                        }),
                );
                choices
            }
            Some(SelectionSpec::Location {
                or_near: Some(_), ..
            }) => Vec::new(),
            Some(SelectionSpec::Location {
                relation,
                or_near: None,
            }) => self
                .selected_locations(region, anchor, relation)
                .into_iter()
                .map(|target_location| MagicChoice {
                    target_location: Some(target_location),
                    ..MagicChoice::default()
                })
                .collect(),
            Some(SelectionSpec::Site { relation, terrain }) => self
                .selected_sites(region, anchor, relation, terrain)
                .into_iter()
                .map(|target_location| MagicChoice {
                    target_location: Some(target_location),
                    ..MagicChoice::default()
                })
                .collect(),
        }
    }

    /// Where the spell wants an ally stronger than its target, only a target that has one counts.
    pub(super) fn drop_unbeaten_targets(
        &self,
        seat: Seat,
        program: &crate::ability::AbilityProgram,
        choices: &mut Vec<MagicChoice>,
    ) {
        use crate::ability::{Effect, UnitTrait};
        let Some(Effect::ChooseUnit(spec)) = program.effects.first() else {
            return;
        };
        if spec.only != Some(UnitTrait::StrongerThanTarget)
            || spec.optional
            || spec.relation != SpatialRelation::Anywhere
            || !spec.allied_only
        {
            return;
        }
        let power = |unit: &UnitTarget| match unit {
            UnitTarget::Avatar { seat, .. } => Some(u16::from(self.avatar_entry_power(*seat))),
            UnitTarget::Minion { instance_id, .. } => self.minion_power_now(instance_id).ok(),
        };
        let strongest = self
            .controlled_allies(seat)
            .iter()
            .filter(|ally| {
                spec.kind
                    .is_none_or(|kind| kind == super::unit_target_kind(ally))
            })
            .filter_map(power)
            .max();
        choices.retain(|choice| {
            choice
                .target
                .as_ref()
                .is_none_or(|target| power(target) < strongest)
        });
    }

    pub(super) fn compiled_magic_choices(
        &self,
        seat: Seat,
        caster: &IdentityHash,
        selection: Option<SelectionSpec>,
    ) -> Result<Vec<MagicChoice>, GameError> {
        let (origin, cells) = self.spellcaster_occupied_cells(seat, caster)?;
        if let Some(SelectionSpec::Location { relation, or_near }) = selection {
            return Ok(self
                .anchored_locations(seat, origin.region, cells, relation, or_near)?
                .into_iter()
                .map(|target_location| MagicChoice {
                    target_location: Some(target_location),
                    ..MagicChoice::default()
                })
                .collect());
        }
        Ok(self.selection_choices(seat, None, (origin.region, cells), selection))
    }
}

#[cfg(test)]
mod tests;

impl crate::ability::TargetController {
    /// The player whose units a target must be, for a source `controller` controls.
    pub(super) const fn seat(self, controller: Seat) -> Seat {
        match self {
            Self::Enemy => crate::game::other_seat(controller),
            Self::Allied => controller,
        }
    }
}
