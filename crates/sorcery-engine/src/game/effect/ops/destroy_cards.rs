//! Destroying minions and artifacts together.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::ability::{CardSet, ControllerRelation, SpatialRelation, UnitArea, UnitCohort, UnitSet};
use crate::game::{IdentityHash, UnitKind};

impl Game {
    /// Destroys every recipient at once and returns the minions that die, for the caller to put
    /// into one death event. Everything is found before anything leaves, so an artifact goes
    /// even when its bearer's Ward holds.
    pub(in crate::game) fn op_destroy_cards(
        &mut self,
        frame: &EffectFrame,
        recipients: CardSet,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let (minions, mut artifacts) = match recipients {
            CardSet::Target(_) => self.target_cards(frame)?,
            CardSet::Query { .. } => {
                let (region, cells) = self.effect_anchor(&frame.source)?;
                let minions = self.effect_recipients(
                    frame,
                    UnitSet::Query(UnitCohort {
                        untapped: false,
                        area: UnitArea::Source,
                        kind: Some(UnitKind::Minion),
                        relation: Some(SpatialRelation::Nearby),
                        controller: ControllerRelation::Any,
                        exclude_source: false,
                        exclude_caster: false,
                        subtype: None,
                        or_subtype: None,
                        legacy_subtype_flags: false,
                        without_keyword: None,
                        disabled: false,
                    }),
                )?;
                (
                    minions
                        .into_iter()
                        .map(|(id, _, _)| id)
                        .filter(|id| self.is_disabled_minion(id) || self.is_artifact_minion(id))
                        .collect(),
                    self.selected_artifacts(region, &cells, SpatialRelation::Nearby)
                        .into_iter()
                        .collect(),
                )
            }
        };
        let source = &frame.source.instance_id;
        let mut dead = self.destroy_minions(minions.into_iter().collect(), source, outcomes)?;
        // A dying minion can take artifacts that leave with it.
        artifacts.retain(|id| {
            self.position
                .artifacts
                .iter()
                .any(|artifact| artifact.card.instance_id == *id)
        });
        for instance_id in &artifacts {
            self.destroy_artifact_without_settlement(instance_id, source, outcomes)?;
        }
        dead.extend(self.static_power_death_ids()?);
        dead.sort_unstable();
        dead.dedup();
        Ok(dead)
    }
}
