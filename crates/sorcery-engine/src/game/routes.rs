//! Which routes a moving unit may take, and how a unit with very many of them picks one.
//!
//! A route may use each edge once in each direction, so free steps multiply routes quickly. Up to
//! [`ROUTE_LIMIT`] complete routes are listed at once. Past that the shorter ones are listed, and
//! the rest open one step at a time with `plan-route`. Planning only names the route: nothing
//! taps or moves until the finished one is taken as an ordinary move or defence.

use std::rc::Rc;

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

/// The most complete routes one unit is offered at once.
const ROUTE_LIMIT: usize = 256;

/// A route chosen so far. It is there only while its owner is picking the next step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PendingRoute {
    path: Vec<Location>,
    purpose: BasicMovementPurpose,
    unit_instance_id: IdentityHash,
}

impl PendingRoute {
    pub(super) fn value(&self) -> Value {
        json!({
            "path": self.path,
            "purpose": self.purpose.as_str(),
            "unitInstanceId": self.unit_instance_id,
        })
    }
}

/// Where a mover stands and whether it still walks the Void on a Planar Gate's leave.
type Footing = (Location, bool);

struct Step {
    to: Footing,
    cost: usize,
}

/// Everything one step can do from a footing, with the most it may have cost to get there.
struct Steps {
    maximum_cost: usize,
    next: Vec<Step>,
}

#[derive(Clone)]
struct Walk {
    path: Vec<Location>,
    cost: usize,
    borrowed_voidwalk: bool,
}

impl Walk {
    fn end(&self) -> Location {
        *self.path.last().expect("a route has a start")
    }

    fn used(&self, from: Location, to: Location) -> bool {
        self.path
            .windows(2)
            .any(|edge| edge[0] == from && edge[1] == to)
    }
}

/// The routes offered now: complete ones, and beginnings that lead on to more.
struct RouteOffers {
    complete: Vec<Vec<Location>>,
    beginnings: Vec<Vec<Location>>,
}

/// The steps open to one mover. Each is judged from where the mover then stands, and that does
/// not depend on how it got there, so every footing is worked out once.
struct RouteMap<'g> {
    game: &'g Game,
    start: Location,
    profile: MovementProfile,
    mover: Option<&'g UnitPosition>,
    flood: Option<RealmReference>,
    known: BTreeMap<Footing, Rc<Steps>>,
}

impl<'g> RouteMap<'g> {
    /// `None` when the mover has no footing at its start.
    fn new(
        game: &'g Game,
        mover_instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
    ) -> Option<Self> {
        if !game.footprint_location_exists(
            profile.occupied_cells,
            start.cell,
            start,
            profile.joined_edges,
        ) {
            return None;
        }
        let flood = profile
            .regions
            .changes_own_terrain
            .then(|| game.carried_terrain(mover_instance_id))
            .flatten();
        let mover = game
            .position
            .units
            .iter()
            .find(|unit| profile.moving_minion && unit.card.instance_id == *mover_instance_id);
        Some(Self {
            game,
            start,
            profile,
            mover,
            flood,
            known: BTreeMap::new(),
        })
    }

    fn standing(&self) -> Walk {
        Walk {
            path: vec![self.start],
            cost: 0,
            borrowed_voidwalk: self.profile.regions.planar_gate_voidwalk,
        }
    }

    fn steps(&mut self, footing: Footing) -> Rc<Steps> {
        if let Some(steps) = self.known.get(&footing) {
            return Rc::clone(steps);
        }
        let steps = Rc::new(self.find_steps(footing));
        self.known.insert(footing, Rc::clone(&steps));
        steps
    }

    fn find_steps(&self, (current, borrowed_voidwalk): Footing) -> Steps {
        let (game, start, profile) = (self.game, self.start, self.profile);
        let held = Steps {
            maximum_cost: 0,
            next: Vec::new(),
        };
        if profile.maximum_cost.is_none()
            || !self
                .mover
                .is_some_and(|mover| game.cannot_be_immobilized(mover))
                && game.footprint_is_immobilized(
                    profile.occupied_cells,
                    start.cell,
                    current,
                    profile.moving_minion,
                    profile.joined_edges,
                )
        {
            return held;
        }
        let mut avatar_step = profile;
        if !profile.moving_minion && current != start {
            let here = super::statics::StaticSubject {
                cells: std::slice::from_ref(&current.cell),
                ..game.avatar_subject(profile.seat)
            };
            avatar_step.joined_edges = game.static_joined_edges(here);
        }
        let step = self.mover.map_or(Some(avatar_step), |mover| {
            game.step_profile(mover, start, current, profile)
        });
        let Some((step, maximum_cost)) = step.and_then(|step| Some((step, step.maximum_cost?)))
        else {
            return held;
        };
        let occupied = Game::translated_footprint(
            profile.occupied_cells,
            start.cell,
            current.cell,
            profile.joined_edges,
        );
        let can_voidwalk = step.regions.voidwalk
            || borrowed_voidwalk
            || profile.moving_minion && game.cells_at_planar_gate(&occupied, current.region);
        let tunnel_hops = game.burrowed_connection_locations(step, current.cell, &occupied);
        let flood = self.flood.as_ref();
        let next = game
            .movement_step_candidates(current, step, can_voidwalk, &occupied, flood)
            .into_iter()
            .filter(|candidate| {
                let tunnel_hop =
                    current.region == Region::Underground && tunnel_hops.contains(candidate);
                self.footprint_may_enter(current, *candidate, step)
                    && (profile.moving_minion
                        || !game.avatar_step_barred(profile.seat, current.cell, candidate.cell))
                    && self.mover.is_none_or(|mover| {
                        let entered = Game::translated_footprint(
                            profile.occupied_cells,
                            start.cell,
                            candidate.cell,
                            profile.joined_edges,
                        );
                        // Manifest validation rules out an unanswerable recipient query.
                        !game
                            .own_step_forbidden(
                                mover,
                                (current.region, &occupied),
                                (candidate.region, &entered),
                            )
                            .unwrap_or(false)
                    })
                    && (tunnel_hop || Game::movement_restriction_allows(step, current, *candidate))
            })
            .map(|candidate| Step {
                cost: if self.step_is_free(current, candidate, step) {
                    0
                } else {
                    game.movement_step_cost(current, candidate, step, &occupied)
                },
                to: (
                    candidate,
                    !step.regions.voidwalk && candidate.region == Region::Void && can_voidwalk,
                ),
            })
            .collect();
        Steps { maximum_cost, next }
    }

    fn step_is_free(&self, current: Location, candidate: Location, step: MovementProfile) -> bool {
        let at = |cell| {
            Game::translated_footprint(
                self.profile.occupied_cells,
                self.start.cell,
                cell,
                self.profile.joined_edges,
            )
        };
        step.cause == MovementCause::BasicMovement
            && self.mover.is_some_and(|mover| {
                // Manifest validation rules out an unanswerable recipient query.
                self.game
                    .step_is_free(
                        mover,
                        (current.region, &at(current.cell)),
                        (candidate.region, &at(candidate.cell)),
                    )
                    .unwrap_or(false)
            })
    }

    fn footprint_may_enter(
        &self,
        current: Location,
        candidate: Location,
        step: MovementProfile,
    ) -> bool {
        let game = self.game;
        let Some(area) = self.profile.occupied_cells else {
            return game.location_exists_along_flood(self.flood.as_ref(), current.cell, candidate)
                && game.unit_entry_allowed(current, candidate, step);
        };
        let at = |cell: Cell| {
            Game::translate_footprint(area, self.start.cell, cell, self.profile.joined_edges)
        };
        let (Some(current_area), Some(candidate_area)) = (at(current.cell), at(candidate.cell))
        else {
            return false;
        };
        candidate_area.into_iter().all(|cell| {
            let entered = Location {
                cell,
                region: candidate.region,
            };
            game.location_exists_in_region(cell, candidate.region)
                && (current_area.contains(&cell) || game.unit_entry_allowed(current, entered, step))
        })
    }

    /// The walk along `path`, when each of its steps is allowed.
    fn follow(&mut self, path: &[Location]) -> Option<Walk> {
        let mut walk = self.standing();
        if path.first() != Some(&self.start) {
            return None;
        }
        for to in &path[1..] {
            walk = self
                .extensions(&walk)
                .into_iter()
                .find(|longer| longer.end() == *to)?;
        }
        Some(walk)
    }

    fn extensions(&mut self, walk: &Walk) -> Vec<Walk> {
        let end = walk.end();
        let steps = self.steps((end, walk.borrowed_voidwalk));
        let open = steps.next.iter().filter(|step| {
            walk.cost + step.cost <= steps.maximum_cost && !walk.used(end, step.to.0)
        });
        open.map(|step| {
            let mut path = walk.path.clone();
            path.push(step.to.0);
            Walk {
                path,
                cost: walk.cost + step.cost,
                borrowed_voidwalk: step.to.1,
            }
        })
        .collect()
    }

    /// Whether some route that begins with `walk` ends where `ends` allows. The cheapest way to
    /// each footing decides it: that way never needs one edge twice.
    fn can_end(&mut self, walk: &Walk, ends: &dyn Fn(Location) -> bool) -> bool {
        let mut open = BTreeSet::from([(walk.cost, (walk.end(), walk.borrowed_voidwalk))]);
        let mut seen = BTreeSet::new();
        while let Some((cost, footing)) = open.pop_first() {
            if ends(footing.0) {
                return true;
            }
            if !seen.insert(footing) {
                continue;
            }
            let steps = self.steps(footing);
            for step in &steps.next {
                let cost = cost + step.cost;
                if cost <= steps.maximum_cost && !walk.used(footing.0, step.to.0) {
                    open.insert((cost, step.to));
                }
            }
        }
        false
    }

    fn offers(
        &mut self,
        planned: &Walk,
        ends: &dyn Fn(Location) -> bool,
        limit: usize,
    ) -> RouteOffers {
        let mut complete = Vec::new();
        if ends(planned.end()) {
            complete.push(planned.path.clone());
        }
        let mut frontier = vec![planned.clone()];
        while !frontier.is_empty() {
            let mut longer = Vec::new();
            for walk in &frontier {
                for next in self.extensions(walk) {
                    if self.can_end(&next, ends) {
                        longer.push(next);
                    }
                }
            }
            // Every one of these begins at least one route of its own.
            if complete.len() + longer.len() > limit {
                let length = planned.path.len() + 1;
                let mut beginnings: Vec<Vec<Location>> = Vec::new();
                for walk in longer {
                    let beginning = &walk.path[..length];
                    if !beginnings.iter().any(|known| known == beginning) {
                        beginnings.push(beginning.to_vec());
                    }
                }
                return RouteOffers {
                    complete,
                    beginnings,
                };
            }
            complete.extend(
                longer
                    .iter()
                    .filter(|walk| ends(walk.end()))
                    .map(|walk| walk.path.clone()),
            );
            frontier = longer;
        }
        RouteOffers {
            complete,
            beginnings: Vec::new(),
        }
    }
}

impl Game {
    /// Every path the mover can walk. Only for card effects, where every step costs one
    /// and the limit keeps their number small.
    pub(super) fn movement_paths(
        &self,
        mover_instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
    ) -> Vec<Vec<Location>> {
        let Some(mut map) = RouteMap::new(self, mover_instance_id, start, profile) else {
            return Vec::new();
        };
        let mut frontier = vec![map.standing()];
        let mut paths = Vec::new();
        while !frontier.is_empty() {
            let longer = frontier
                .iter()
                .flat_map(|walk| map.extensions(walk))
                .collect();
            paths.extend(frontier.into_iter().map(|walk| walk.path));
            frontier = longer;
        }
        paths
    }

    /// The places a single step leads to.
    pub(super) fn single_steps(
        &self,
        mover_instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
    ) -> Vec<Vec<Location>> {
        RouteMap::new(self, mover_instance_id, start, profile).map_or_else(Vec::new, |mut map| {
            let standing = map.standing();
            let steps = map.extensions(&standing).into_iter();
            steps.map(|walk| walk.path).collect()
        })
    }

    pub(super) fn route_is_allowed(
        &self,
        mover_instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
        path: &[Location],
    ) -> bool {
        RouteMap::new(self, mover_instance_id, start, profile)
            .is_some_and(|mut map| map.follow(path).is_some())
    }

    /// Whether the minion's own move could end on a square that `ends` allows.
    pub(super) fn minion_route_can_end(
        &self,
        unit: &UnitPosition,
        ends: &dyn Fn(Location) -> bool,
    ) -> bool {
        let Ok((start, profile)) = self.basic_mover(unit.controller, &unit.card.instance_id) else {
            return false;
        };
        RouteMap::new(self, &unit.card.instance_id, start, profile).is_some_and(|mut map| {
            let standing = map.standing();
            map.can_end(&standing, ends)
        })
    }

    /// Where a unit starts its own move and what it may do on the way.
    fn basic_mover(
        &self,
        seat: Seat,
        instance_id: &IdentityHash,
    ) -> Result<(Location, MovementProfile), GameError> {
        let avatar = &self.position.players[seat_index(seat)].avatar;
        if avatar.card.instance_id == *instance_id {
            return Ok((
                Location {
                    cell: avatar.location,
                    region: Region::Surface,
                },
                MovementProfile {
                    airborne: false,
                    cause: MovementCause::BasicMovement,
                    joined_edges: self.static_joined_edges(self.avatar_subject(seat)),
                    maximum_cost: Some(self.avatar_basic_movement_steps(seat, avatar)?),
                    moving_minion: false,
                    occupied_cells: None,
                    power: self.avatar_entry_power(seat),
                    regions: RegionAbilities::default(),
                    restriction: None,
                    seat,
                },
            ));
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.controller == seat && unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(unit.card.card_id.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        Ok((
            Location {
                cell: unit.location,
                region: unit.region,
            },
            self.minion_movement_profile(
                unit,
                facts,
                MovementCause::BasicMovement,
                self.minion_basic_movement_steps(unit, facts)?,
            )?,
        ))
    }

    /// Offers the moves of one unit that begin with `planned`, which is empty before any plan.
    pub(super) fn append_unit_move_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        seat: Seat,
        instance_id: &IdentityHash,
        planned: &[Location],
        ends: &dyn Fn(Location) -> bool,
    ) -> Result<(), GameError> {
        let (start, profile) = self.basic_mover(seat, instance_id)?;
        let Some(mut map) = RouteMap::new(self, instance_id, start, profile) else {
            return Ok(());
        };
        let planned = if planned.is_empty() {
            map.standing()
        } else {
            map.follow(planned).ok_or(GameError::IllegalAction)?
        };
        let offers = map.offers(&planned, ends, ROUTE_LIMIT);
        for path in offers.complete {
            let to = *path
                .last()
                .ok_or_else(|| invalid("movement path is empty"))?;
            let descriptor = ActionDescriptor::MoveAndAttack {
                from: start,
                path,
                to,
                unit_instance_id: instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("move-and-attack action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        self.append_route_beginnings(actions, instance_id, offers.beginnings)
    }

    /// Offers the ways one defender may reach the fight that begin with `planned`.
    fn append_defender_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        instance_id: &IdentityHash,
        start: Location,
        profile: MovementProfile,
        planned: &[Location],
    ) -> Result<(), GameError> {
        let pending = self
            .position
            .pending_combat
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let to = Location {
            cell: pending.cell,
            region: pending.region,
        };
        let covers = self.minion_rings_realm(instance_id) && Cell::OUTER_SQUARES.contains(&to.cell);
        let ends = |end: Location| {
            covers
                || profile.occupied_cells.map_or(end == to, |area| {
                    Self::translate_footprint(area, start.cell, end.cell, profile.joined_edges)
                        .is_some_and(|cells| cells.contains(&to.cell))
                })
        };
        let Some(mut map) = RouteMap::new(self, instance_id, start, profile) else {
            return Ok(());
        };
        let planned = if planned.is_empty() {
            map.standing()
        } else {
            map.follow(planned).ok_or(GameError::IllegalAction)?
        };
        let offers = map.offers(&planned, &ends, ROUTE_LIMIT);
        for path in offers.complete {
            let descriptor = ActionDescriptor::Defend {
                from: start,
                path,
                to,
                unit_instance_id: instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("defend action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        self.append_route_beginnings(actions, instance_id, offers.beginnings)
    }

    fn append_route_beginnings(
        &self,
        actions: &mut Vec<IssuedAction>,
        instance_id: &IdentityHash,
        beginnings: Vec<Vec<Location>>,
    ) -> Result<(), GameError> {
        for path in beginnings {
            let descriptor = ActionDescriptor::PlanRoute {
                path,
                unit_instance_id: instance_id.clone(),
            };
            let label = descriptor
                .state_independent_label()
                .ok_or_else(|| invalid("plan-route action requires a label"))?;
            self.push_action(actions, descriptor, label);
        }
        Ok(())
    }

    /// Offers every defender's routes, or only those of the one that is planning.
    pub(super) fn append_all_defender_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
        planning: Option<&PendingRoute>,
    ) -> Result<(), GameError> {
        for (_, instance_id, cell, profile) in self.defender_candidates()? {
            let start = Location {
                cell,
                region: Region::Surface,
            };
            let planned = match planning {
                None => &[][..],
                Some(route) if route.unit_instance_id == instance_id => &route.path,
                Some(_) => continue,
            };
            self.append_defender_actions(actions, &instance_id, start, profile, planned)?;
        }
        Ok(())
    }

    pub(super) fn append_route_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let route = self
            .position
            .pending_route
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        match route.purpose {
            BasicMovementPurpose::Defend => self.append_all_defender_actions(actions, Some(route)),
            BasicMovementPurpose::MoveAndAttack => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == route.unit_instance_id);
                // Nothing changed since the plan began, so the same duty still applies.
                let duty = unit.and_then(|unit| Some((unit, self.required_attack(unit)?)));
                let ends = |end: Location| {
                    duty.is_none_or(|(unit, required)| self.attack_is_required(unit, required, end))
                };
                self.append_unit_move_actions(
                    actions,
                    self.position.decision_seat,
                    &route.unit_instance_id,
                    &route.path,
                    &ends,
                )
            }
        }
    }

    /// Keeps the chosen beginning. The plan costs nothing and shows nothing in the realm.
    pub(super) fn apply_plan_route(
        &mut self,
        path: &[Location],
        unit_instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        let purpose = match (self.position.phase, &self.position.pending_route) {
            (Phase::Main, None) => BasicMovementPurpose::MoveAndAttack,
            (Phase::Defend, None) => BasicMovementPurpose::Defend,
            (Phase::Route, Some(route)) => route.purpose,
            _ => return Err(GameError::IllegalAction),
        };
        self.position.pending_route = Some(PendingRoute {
            path: path.to_vec(),
            purpose,
            unit_instance_id: unit_instance_id.clone(),
        });
        self.position.phase = Phase::Route;
        self.position.state_version += 1;
        Ok(())
    }

    /// Ends the plan when its finished route is taken, which then goes as if it were listed.
    pub(super) fn close_route(
        &mut self,
        path: &[Location],
        unit_instance_id: &IdentityHash,
    ) -> bool {
        let Some(route) = self.position.pending_route.take() else {
            return true;
        };
        self.position.phase = match route.purpose {
            BasicMovementPurpose::Defend => Phase::Defend,
            BasicMovementPurpose::MoveAndAttack => Phase::Main,
        };
        route.unit_instance_id == *unit_instance_id && path.starts_with(&route.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::selfplay_manifest_with;

    /// Follows every plan and gathers each complete route it leads to.
    fn planned(
        map: &mut RouteMap<'_>,
        walk: &Walk,
        ends: &dyn Fn(Location) -> bool,
        limit: usize,
        found: &mut BTreeSet<Vec<Location>>,
    ) {
        let offers = map.offers(walk, ends, limit);
        assert!(offers.complete.len() <= limit.max(1));
        assert!(!offers.complete.is_empty() || !offers.beginnings.is_empty());
        found.extend(offers.complete);
        for beginning in offers.beginnings {
            let walk = map.follow(&beginning).expect("an offered beginning");
            planned(map, &walk, ends, limit, found);
        }
    }

    #[test]
    fn planning_step_by_step_reaches_exactly_the_routes_there_are() {
        let manifest = selfplay_manifest_with(9201, |_| {});
        let mut game = Game::from_manifest_json(&manifest).expect("route fixture");
        let card = game.position.players[0]
            .atlas
            .first()
            .expect("a site")
            .clone();
        for cell in Cell::ALL {
            game.position.sites[cell.index()] = Some(SitePosition {
                card: card.clone(),
                controller: Seat::North,
                last_flight_turn: None,
                warded: false,
            });
        }
        let avatar = game.position.players[0].avatar.card.instance_id.clone();
        let (start, mut profile) = game.basic_mover(Seat::North, &avatar).expect("a mover");
        profile.maximum_cost = Some(4);
        let every = game.movement_paths(&avatar, start, profile);
        assert!(every.len() > ROUTE_LIMIT / 2, "{}", every.len());
        let target = every[every.len() / 2].last().copied().expect("an end");
        let anywhere = |_: Location| true;
        let there = |end: Location| end == target;
        let choices: [&dyn Fn(Location) -> bool; 2] = [&anywhere, &there];
        for ends in choices {
            let expected: BTreeSet<_> = every
                .iter()
                .filter(|path| path.last().is_some_and(|end| ends(*end)))
                .cloned()
                .collect();
            for limit in [1, 7, 40, usize::MAX] {
                let mut map = RouteMap::new(&game, &avatar, start, profile).expect("a map");
                let standing = map.standing();
                let mut found = BTreeSet::new();
                planned(&mut map, &standing, ends, limit, &mut found);
                assert_eq!(found, expected, "limit {limit}");
            }
        }
    }
}
