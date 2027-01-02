//! Pulls: one forced step for each unit, all at once, without leaving its layer.

use std::collections::BTreeSet;

use super::super::{
    BindingState, EffectFrame, EffectSettlement, Game, GameError, OutcomeLog, RealmReference,
    UnitKind, UnitSet, UnitTarget, Value, json,
};
use crate::ability::{PullToward, UnitArea};
use crate::board::Cell;
use crate::game::{IdentityHash, Location, Region};

/// The units one pull moves, and where each ends up once that is decided.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::game) struct PullPlan {
    toward: Cell,
    /// The water the units are pulled through, or nothing when their whole layer is open.
    water: Option<BTreeSet<Cell>>,
    /// The square a unit's own location moves to, in the order the choices are asked.
    units: Vec<(RealmReference, Option<Cell>)>,
}

impl PullPlan {
    /// The unit whose landing square is being chosen.
    fn undecided(&self) -> Option<&RealmReference> {
        self.units
            .iter()
            .find(|(_, landing)| landing.is_none())
            .map(|(reference, _)| reference)
    }

    pub(in crate::game) fn value(&self) -> Value {
        json!({
            "toward": self.toward,
            "water": self.water,
            "units": self.units.iter().map(|(reference, landing)| json!({
                "object": reference.value(), "landing": landing,
            })).collect::<Vec<_>>(),
        })
    }
}

impl Game {
    /// Pulls every recipient one step, or says that a landing square must be chosen first.
    /// Every choice is made before anything moves.
    pub(in crate::game) fn op_pull(
        &mut self,
        frame: &mut EffectFrame,
        recipients: UnitSet,
        toward: PullToward,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        if frame.pull.is_none() {
            let Some(toward) = self.pull_destination(frame, toward)? else {
                return Ok(false);
            };
            let water = match recipients {
                UnitSet::Query(query) if query.area == UnitArea::SourceBodyOfWater => {
                    let (_, cells) = self.effect_anchor(&frame.source)?;
                    Some(self.body_of_water_under(&cells)?)
                }
                _ => None,
            };
            let units = self
                .effect_recipients(frame, recipients)?
                .into_iter()
                .map(|(instance_id, kind, seat)| {
                    self.unit_reference(&unit_target(instance_id, kind, seat))
                        .map(|reference| (reference, None))
                })
                .collect::<Result<_, _>>()?;
            frame.pull = Some(PullPlan {
                toward,
                water,
                units,
            });
        }
        loop {
            let plan = frame.pull.as_ref().expect("pull in progress");
            if plan.undecided().is_none() {
                break;
            }
            match self.pull_landings(plan, &frame.source.instance_id)?[..] {
                [only] => Self::decide_pull(frame, only)?,
                _ => return Ok(true),
            }
        }
        let plan = frame.pull.take().expect("decided pull");
        if self.move_pulled_units(frame, &plan, outcomes)? {
            frame.pending_settlement = Some(EffectSettlement::Consequences);
        }
        Ok(false)
    }

    /// Records where the unit being asked about ends up.
    pub(in crate::game) fn decide_pull(
        frame: &mut EffectFrame,
        landing: Cell,
    ) -> Result<(), GameError> {
        let slot = frame
            .pull
            .as_mut()
            .and_then(|plan| plan.units.iter_mut().find(|(_, landing)| landing.is_none()))
            .ok_or(GameError::IllegalAction)?;
        slot.1 = Some(landing);
        Ok(())
    }

    /// The locations the unit being asked about can end up at.
    pub(in crate::game) fn pull_landing_choices(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Location>, GameError> {
        let plan = frame.pull.as_ref().ok_or(GameError::IllegalAction)?;
        let Some(reference) = plan.undecided() else {
            return Ok(Vec::new());
        };
        let (region, _) = self.referenced_geometry(reference)?;
        Ok(self
            .pull_landings(plan, &frame.source.instance_id)?
            .into_iter()
            .map(|cell| Location { cell, region })
            .collect())
    }

    /// The square the units are pulled toward, or nothing when a Ward stopped the pull.
    fn pull_destination(
        &self,
        frame: &EffectFrame,
        toward: PullToward,
    ) -> Result<Option<Cell>, GameError> {
        match toward {
            PullToward::Source => {
                let (_, cells) = self.effect_anchor(&frame.source)?;
                match cells[..] {
                    [cell] => Ok(Some(cell)),
                    _ => Err(GameError::UnsupportedMechanic(
                        "a pull toward a source on several squares is unresolved".to_owned(),
                    )),
                }
            }
            PullToward::Target => {
                let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
                let cell = binding.location.cell;
                let stands = match &binding.site {
                    Some(site) => self.referenced_site_cell(site) == Some(cell),
                    None => self.position.sites[cell.index()].is_none(),
                };
                match binding.state {
                    BindingState::Protected => Ok(None),
                    BindingState::Active if stands => Ok(Some(cell)),
                    _ => Err(GameError::UnsupportedMechanic(
                        "a pull toward a target that is no longer legal is unresolved".to_owned(),
                    )),
                }
            }
        }
    }

    /// Where the undecided unit can end up, named by its own location. A large unit is pulled
    /// by one of its squares, which its puller picks; each pick that leads to the same place is
    /// one answer. A square that is already there, or that cannot get closer, leaves the unit
    /// where it is.
    fn pull_landings(
        &self,
        plan: &PullPlan,
        source: &IdentityHash,
    ) -> Result<Vec<Cell>, GameError> {
        let reference = plan.undecided().ok_or(GameError::IllegalAction)?;
        let (kind, seat) = self
            .referenced_unit(reference)
            .ok_or(GameError::IllegalAction)?;
        let target = unit_target(reference.instance_id().clone(), kind, seat);
        let from = self.unit_target_location(&target)?;
        let open = |cell: Cell| match &plan.water {
            Some(water) => {
                water.contains(&cell) && self.location_exists_in_region(cell, from.region)
            }
            None => self.location_exists_in_region(cell, from.region),
        };
        let connects = self.haul_movement_profile(&target)?.joined_edges;
        let distances = open(plan.toward).then(|| {
            distances_from(plan.toward, |cell| {
                cell.bordering(connects)
                    .filter(|next| open(*next))
                    .collect()
            })
        });
        let straight = distances_from(plan.toward, |cell| {
            cell.bordering(crate::board::JoinedEdges::default())
                .collect()
        });
        let mut landings = Vec::new();
        for square in self.unit_target_occupied_cells(&target)? {
            if !open(*square) {
                // Only the squares in the water can be pulled through it.
                continue;
            }
            let Some(distances) = &distances else {
                break;
            };
            let closer = |distances: &[Option<u8>]| {
                let here = distances[square.index()];
                square
                    .bordering(connects)
                    .filter(|next| {
                        matches!((distances[next.index()], here),
                            (Some(next), Some(here)) if next + 1 == here)
                    })
                    .collect::<BTreeSet<_>>()
            };
            let routes = closer(distances);
            let direct = closer(&straight);
            // A pull never leads through the void, so with a whole layer open a straight way that
            // has no site is no way at all. Any other difference is a detour, which is not settled.
            let only_void_differs = plan.water.is_none()
                && distances[square.index()] == straight[square.index()]
                && routes.is_subset(&direct)
                && direct
                    .difference(&routes)
                    .all(|cell| !self.surface_location_exists(*cell));
            if routes != direct && !only_void_differs {
                return Err(GameError::UnsupportedMechanic(
                    "a pull whose straight and connected routes differ is unresolved".to_owned(),
                ));
            }
            let mut stays = true;
            for next in routes {
                let Some(cell) = from.cell.translated(*square, next) else {
                    continue;
                };
                if self.forced_step_allowed(&target, from, cell, source)? {
                    stays = false;
                    if !landings.contains(&cell) {
                        landings.push(cell);
                    }
                }
            }
            if stays && !landings.contains(&from.cell) {
                landings.push(from.cell);
            }
        }
        if landings.is_empty() {
            landings.push(from.cell);
        }
        landings.sort_unstable();
        Ok(landings)
    }

    /// Whether the whole unit fits one step away in its own layer, and nothing keeps it out of
    /// the squares it does not cover yet.
    pub(in crate::game) fn forced_step_allowed(
        &self,
        target: &UnitTarget,
        from: Location,
        cell: Cell,
        source: &IdentityHash,
    ) -> Result<bool, GameError> {
        if self.minion_holds_fast(target.instance_id())
            || self.forced_move_barred(target, cell, source)
        {
            return Ok(false);
        }
        let profile = self.haul_movement_profile(target)?;
        let occupied = self.unit_target_occupied_cells(target)?;
        let mut arrival = Vec::with_capacity(occupied.len());
        for square in occupied {
            match square.translated(from.cell, cell) {
                Some(square) => arrival.push(square),
                None => return Ok(false),
            }
        }
        Ok(arrival.into_iter().all(|cell| {
            let next = Location {
                cell,
                region: from.region,
            };
            self.location_exists_in_region(cell, from.region)
                && (occupied.contains(&cell)
                    || from.region == Region::Void
                    || self.unit_entry_allowed(from, next, profile))
        }))
    }

    /// Moves everyone together, then lets every arrival at a site do its work as one group.
    fn move_pulled_units(
        &mut self,
        frame: &EffectFrame,
        plan: &PullPlan,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let mut entrants = Vec::new();
        let mut moved = false;
        for (reference, landing) in &plan.units {
            let landing = landing.ok_or(GameError::IllegalAction)?;
            let (kind, seat) = self
                .referenced_unit(reference)
                .ok_or(GameError::IllegalAction)?;
            let instance_id = reference.instance_id().clone();
            let target = unit_target(instance_id.clone(), kind, seat);
            let from = self.unit_target_location(&target)?;
            if from.cell == landing {
                continue;
            }
            let to = Location {
                cell: landing,
                region: from.region,
            };
            match kind {
                UnitKind::Avatar => {
                    self.move_unit_target_to(&target, to, outcomes)?;
                }
                UnitKind::Minion => {
                    let left = self.minion_occupied_site_incarnations(&instance_id)?;
                    self.relocate_minion(&instance_id, to, None)?;
                    entrants.push((instance_id.clone(), left));
                }
            }
            moved = true;
            let source = &frame.source.instance_id;
            outcomes.push("unit-pulled", || {
                json!({"from": from, "seat": seat, "sourceInstanceId": source,
                    "targetInstanceId": instance_id, "to": to})
            });
        }
        self.apply_minion_site_entry_effect_group(
            entrants.iter().map(|(id, left)| (id, left.as_slice())),
            outcomes,
        )?;
        Ok(moved)
    }
}

pub(in crate::game) fn unit_target(
    instance_id: super::super::IdentityHash,
    kind: UnitKind,
    seat: super::super::Seat,
) -> UnitTarget {
    match kind {
        UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
        UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
    }
}

/// Steps from `start` to every square `next` connects it with.
fn distances_from(start: Cell, next: impl Fn(Cell) -> Vec<Cell>) -> Vec<Option<u8>> {
    let mut distances = vec![None; Cell::ALL.len()];
    distances[start.index()] = Some(0);
    let mut reached = vec![start];
    let mut index = 0;
    while let Some(&cell) = reached.get(index) {
        index += 1;
        let steps = distances[cell.index()].expect("reached square") + 1;
        for cell in next(cell) {
            if distances[cell.index()].is_none() {
                distances[cell.index()] = Some(steps);
                reached.push(cell);
            }
        }
    }
    distances
}
