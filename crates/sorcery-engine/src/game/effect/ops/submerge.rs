//! Sending minions and artifacts under water.

use super::super::{BindingState, EffectFrame, Game, GameError, OutcomeLog};
use crate::ability::{CardArea, CardKind, CardSet, TargetWord, UnitSet};
use crate::game::UnitKind;
use crate::game::{ArtifactPlacement, Cell, IdentityHash, Region, UnitTarget};
use std::collections::BTreeSet;

impl Game {
    /// Submerges every recipient that can go under, as one move, and says whether any did.
    /// The caller settles the deaths afterwards.
    pub(in crate::game) fn op_submerge(
        &mut self,
        frame: &EffectFrame,
        recipients: CardSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let (minions, artifacts) = self.submerge_recipients(frame, recipients)?;
        let mut submerged = self.submerge_fate_minions(minions, &frame.source.instance_id);
        let moved: BTreeSet<_> = submerged.iter().map(|(id, _)| id.clone()).collect();
        let mut sinking = BTreeSet::new();
        for index in 0..self.position.artifacts.len() {
            let artifact = &self.position.artifacts[index];
            if !artifacts.contains(&artifact.card.instance_id) {
                continue;
            }
            if let Some(bearer) = artifact.bearer() {
                // What a submerged minion carries went under with it.
                if matches!(bearer, UnitTarget::Minion { instance_id, .. } if moved.contains(instance_id))
                {
                    continue;
                }
                let location = self.artifact_location(artifact)?;
                if location.region != Region::Surface
                    || !self.location_exists_in_region(location.cell, Region::Underwater)
                {
                    continue;
                }
                self.position.artifacts[index].placement = ArtifactPlacement::Loose {
                    location: location.cell,
                    region: Region::Surface,
                };
            }
            sinking.insert(self.position.artifacts[index].card.instance_id.clone());
        }
        submerged.extend(self.submerge_fate_artifacts(sinking));
        let any = !submerged.is_empty();
        Self::emit_fate_submerge_events(submerged, &frame.source.instance_id, outcomes);
        Ok(any)
    }

    /// The declared minion or artifact, while it is still a legal target.
    pub(in crate::game) fn target_cards(
        &self,
        frame: &EffectFrame,
    ) -> Result<(BTreeSet<IdentityHash>, BTreeSet<IdentityHash>), GameError> {
        let binding = frame.target.as_ref().ok_or(GameError::IllegalAction)?;
        let mut minions = BTreeSet::new();
        let mut artifacts = BTreeSet::new();
        if binding.state == BindingState::Active {
            let units = self.position.units.iter().map(|unit| &unit.card);
            minions.extend(
                units
                    .filter(|card| {
                        binding.reference.matches(card)
                            && !self.unit_shielded_from(
                                frame.card_id,
                                UnitKind::Minion,
                                card.owner,
                                &card.instance_id,
                            )
                    })
                    .map(|card| card.instance_id.clone()),
            );
            let cards = self
                .position
                .artifacts
                .iter()
                .map(|artifact| &artifact.card);
            artifacts.extend(
                cards
                    .filter(|card| binding.reference.matches(card))
                    .map(|card| card.instance_id.clone()),
            );
        }
        Ok((minions, artifacts))
    }

    fn submerge_recipients(
        &self,
        frame: &EffectFrame,
        recipients: CardSet,
    ) -> Result<(BTreeSet<IdentityHash>, BTreeSet<IdentityHash>), GameError> {
        let (area, kind) = match recipients {
            CardSet::Target(TargetWord::Entered) => {
                let entered = self
                    .effect_recipients(frame, UnitSet::Chosen)?
                    .into_iter()
                    .map(|(instance_id, _, _)| instance_id);
                return Ok((entered.collect(), BTreeSet::new()));
            }
            CardSet::Target(TargetWord::Target) => return self.target_cards(frame),
            CardSet::Query { query } => (query.area, query.kind),
        };
        let cells: Vec<Cell> = match area {
            CardArea::Realm => Cell::ALL.to_vec(),
            CardArea::NearSource => return Err(GameError::IllegalAction),
            CardArea::SourceSite => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                // A minion below has nobody beside it to send under.
                let below = region != Region::Surface
                    && frame
                        .source
                        .realm
                        .as_ref()
                        .is_some_and(|source| self.referenced_unit(source).is_some());
                if below { Vec::new() } else { cells }
            }
            CardArea::Location => {
                let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
                if binding.state != BindingState::Active
                    || binding.location.region != Region::Surface
                {
                    return Ok(Default::default());
                }
                vec![binding.location.cell]
            }
        };
        let minions = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == Region::Surface
                    && Self::unit_occupied_cells(unit)
                        .iter()
                        .any(|cell| cells.contains(cell))
            })
            .map(|unit| unit.card.instance_id.clone())
            .collect();
        let artifacts = self
            .position
            .artifacts
            .iter()
            .filter(|artifact| {
                kind != CardKind::Minion
                    && self.artifact_location(artifact).is_ok_and(|location| {
                        location.region == Region::Surface && cells.contains(&location.cell)
                    })
            })
            .map(|artifact| artifact.card.instance_id.clone())
            .collect();
        Ok((minions, artifacts))
    }
}
