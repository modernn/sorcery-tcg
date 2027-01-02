//! Sites of a two-by-two area that change places, and what stands on them going underground.

use super::super::{EffectFrame, EffectSettlement, Game, GameError, IdentityHash, OutcomeLog};
use crate::board::Cell;
use crate::game::{ArtifactPlacement, BurrowOutcome, Location, Region, UnitTarget, json};

/// The area being rearranged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::game) struct Rearrangement {
    pub(in crate::game) area: Vec<Cell>,
    /// Squares whose sites can move, in board order.
    squares: Vec<Cell>,
    /// Where the site comes from that goes to each of those squares, as far as it is decided.
    from: Vec<Cell>,
}

impl Rearrangement {
    pub(in crate::game) fn value(&self) -> crate::game::Value {
        json!({"area": self.area, "squares": self.squares, "from": self.from})
    }
}

impl Game {
    /// First the corners of the areas that hold a site, then, for each square in board order, the
    /// sites that can still go there.
    pub(in crate::game) fn rearrangement_choices(&self, frame: &EffectFrame) -> Vec<Location> {
        let cells: Vec<Cell> = match &frame.rearrangement {
            None => Cell::SQUARE_AREAS
                .iter()
                .filter(|area| area.iter().any(|cell| self.surface_location_exists(*cell)))
                .map(|area| area[0])
                .collect(),
            Some(plan) => plan
                .squares
                .iter()
                .filter(|cell| !plan.from.contains(cell))
                .copied()
                .collect(),
        };
        let at = |cell| Location {
            cell,
            region: Region::Surface,
        };
        cells.into_iter().map(at).collect()
    }

    pub(in crate::game) fn answer_rearrangement(
        &self,
        frame: &mut EffectFrame,
        cell: Cell,
    ) -> Result<(), GameError> {
        if let Some(plan) = &mut frame.rearrangement {
            plan.from.push(cell);
            return Ok(());
        }
        let area = Cell::SQUARE_AREAS
            .iter()
            .find(|area| area[0] == cell)
            .ok_or(GameError::IllegalAction)?
            .to_vec();
        let mut squares: Vec<_> = area
            .iter()
            .copied()
            .filter(|cell| self.surface_location_exists(*cell) && !self.site_stays_put(*cell))
            .collect();
        squares.sort_unstable();
        frame.rearrangement = Some(Rearrangement {
            area,
            squares,
            from: Vec::new(),
        });
        Ok(())
    }

    /// Whether the controller still has to choose; otherwise the sites have moved.
    pub(in crate::game) fn op_rearrange_area(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let open = self.rearrangement_choices(frame);
        let Some(plan) = &mut frame.rearrangement else {
            return Ok(!open.is_empty());
        };
        if let [last] = open[..] {
            plan.from.push(last.cell);
        } else if !open.is_empty() {
            return Ok(true);
        }
        let moved: Vec<_> = std::iter::zip(plan.from.iter().copied(), plan.squares.iter().copied())
            .filter(|(from, to)| from != to)
            .collect();
        if !moved.is_empty() {
            self.move_sites(frame, &moved);
            let source = &frame.source.instance_id;
            outcomes.push(
                "sites-rearranged",
                || json!({"moves": moved, "sourceInstanceId": source}),
            );
            frame.pending_settlement = Some(EffectSettlement::Consequences);
        }
        Ok(false)
    }

    /// Burrows everything atop these squares as one move.
    pub(in crate::game) fn burrow_everything_at(
        &mut self,
        cells: &[Cell],
        (card, source): (crate::game::CardId, &IdentityHash),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        // Every surface occupant that fits underground is burrowed. A 2x2 that also
        // covers Water does not fit, so it stays where it is.
        let mut minions = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == Region::Surface
                    && !self.minion_holds_fast(&unit.card.instance_id)
                    && !self.minion_level_steadied(unit, source)
                    && !self.shielded_from(card, Self::minion_standing(unit))
                    && Self::unit_occupied_cells(unit)
                        .iter()
                        .any(|cell| cells.contains(cell))
                    && Self::unit_occupied_cells(unit).iter().all(|occupied| {
                        self.location_exists_in_region(*occupied, Region::Underground)
                    })
            })
            .filter_map(|unit| {
                let mut own = Self::unit_occupied_cells(unit).iter();
                let cell = own.find(|cell| cells.contains(cell))?;
                Some((unit.card.instance_id.clone(), unit.controller, *cell))
            })
            .collect::<Vec<_>>();
        minions.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let burrowing_minion_ids: std::collections::HashSet<_> = minions
            .iter()
            .map(|(instance_id, ..)| instance_id.clone())
            .collect();
        let mut artifacts = self
            .position
            .artifacts
            .iter()
            .filter_map(|artifact| {
                let location = self.artifact_location(artifact).ok()?;
                (cells.contains(&location.cell) && location.region == Region::Surface).then_some((
                    artifact.card.instance_id.clone(),
                    artifact.card.owner,
                    artifact.bearer().cloned(),
                    location.cell,
                ))
            })
            .collect::<Vec<_>>();
        artifacts.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        for (instance_id, ..) in &minions {
            let index = self
                .position
                .units
                .iter()
                .position(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            self.sink_minion(index, Region::Underground);
        }
        for (instance_id, _, bearer, cell) in &artifacts {
            let stays_carried = bearer.as_ref().is_some_and(|bearer| {
                matches!(
                    bearer,
                    UnitTarget::Minion { instance_id: bearer_id, .. }
                        if burrowing_minion_ids.contains(bearer_id)
                )
            });
            if stays_carried {
                continue;
            }
            let artifact_index = self
                .position
                .artifacts
                .iter()
                .position(|artifact| artifact.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            self.position.artifacts[artifact_index].placement = ArtifactPlacement::Loose {
                location: *cell,
                region: Region::Underground,
            };
        }
        let mut burrow_outcomes: Vec<(IdentityHash, (Cell, BurrowOutcome))> = minions
            .into_iter()
            .map(|(instance_id, seat, cell)| {
                (
                    instance_id.clone(),
                    (cell, BurrowOutcome::Minion { instance_id, seat }),
                )
            })
            .chain(artifacts.into_iter().map(|(instance_id, owner, _, cell)| {
                (
                    instance_id.clone(),
                    (cell, BurrowOutcome::Artifact { instance_id, owner }),
                )
            }))
            .collect();
        burrow_outcomes.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        for (_, (cell, outcome)) in burrow_outcomes {
            match outcome {
                BurrowOutcome::Minion {
                    instance_id,
                    seat: target_seat,
                } => outcomes.push("minion-burrowed", || {
                    json!({
                        "cell": cell,
                        "instanceId": instance_id,
                        "seat": target_seat,
                        "sourceInstanceId": source,
                    })
                }),
                BurrowOutcome::Artifact { instance_id, owner } => {
                    outcomes.push("artifact-burrowed", || {
                        json!({
                            "cell": cell,
                            "instanceId": instance_id,
                            "owner": owner,
                            "sourceInstanceId": source,
                        })
                    });
                }
            }
        }
        Ok(())
    }
}
