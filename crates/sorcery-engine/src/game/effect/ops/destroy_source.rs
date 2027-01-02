//! An Aura that destroys itself, alone or with everything at its site.

use super::super::{EffectFrame, Game, GameError, IdentityHash, OutcomeLog, UnitQuery};
use crate::ability::UnitKind;
use crate::board::Cell;
use crate::game::{CardFacts, json};
use std::collections::BTreeSet;

impl Game {
    /// Gives up the source, an artifact someone carries. Returns whether there was one to give.
    pub(in crate::game) fn op_sacrifice_source(
        &mut self,
        frame: &EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let source = frame
            .source
            .realm
            .as_ref()
            .ok_or(GameError::IllegalAction)?;
        let Some(artifact) = self
            .position
            .artifacts
            .iter()
            .find(|artifact| source.matches(&artifact.card))
        else {
            return Ok(false);
        };
        if artifact
            .bearer()
            .is_none_or(|bearer| bearer.seat() != frame.source.controller)
        {
            return Err(GameError::UnsupportedMechanic(
                "an artifact that changed hands before its ability resolved is unresolved"
                    .to_owned(),
            ));
        }
        let instance_id = frame.source.instance_id.clone();
        let artifact = self.take_targeted_artifact(&instance_id)?;
        let card_id = self.rules.cards[usize::from(artifact.card.card_id.0)]
            .id
            .clone();
        let owner = artifact.card.owner;
        outcomes.push("artifact-sacrificed", || {
            json!({
                "cardId": card_id,
                "instanceId": instance_id,
                "owner": owner,
                "seat": frame.source.controller,
                "sourceInstanceId": instance_id,
            })
        });
        if artifact.card.source != crate::game::CardSource::Token {
            self.position.players[crate::game::seat_index(owner)]
                .cemetery
                .push(artifact.card);
        }
        Ok(true)
    }

    /// Returns the minions that are destroyed, for the caller to bury.
    pub(in crate::game) fn op_destroy_source(
        &mut self,
        frame: &EffectFrame,
        here: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let source = &frame.source.instance_id;
        // An Aura moves only whole squares at a time, so its position now is the one that counts.
        let cell = self
            .position
            .auras
            .iter()
            .find(|aura| aura.card.instance_id == *source)
            .map_or_else(|| frame.source.cells.clone(), |aura| aura.cells.clone());
        let mut auras: Vec<_> = self
            .position
            .auras
            .iter()
            .filter(|aura| {
                aura.card.instance_id == *source || here && aura.cells.contains(&cell[0])
            })
            .map(|aura| aura.card.instance_id.clone())
            .collect();
        auras.sort_unstable();
        let (mut minions, mut artifacts) = (Vec::new(), Vec::new());
        if here {
            let everyone = self.query_units(UnitQuery {
                region: None,
                cells: Some(&cell),
                kind: Some(UnitKind::Minion),
                controller: None,
                exclude: None,
            });
            minions.extend(everyone.into_iter().map(|(id, _, _)| id));
            self.keep_reachable(frame.card_id, &mut minions);
            for artifact in &self.position.artifacts {
                if self.artifact_location(artifact)?.cell == cell[0] {
                    artifacts.push(artifact.card.instance_id.clone());
                }
            }
            artifacts.sort_unstable();
        }
        let sites = if here { vec![cell[0]] } else { Vec::new() };
        self.raze(source, (minions, artifacts, auras, sites), outcomes)
    }

    /// Destroys all of these together. Returns the minions that die, for the caller to bury.
    pub(in crate::game) fn raze(
        &mut self,
        source: &IdentityHash,
        (minions, artifacts, auras, sites): (
            Vec<IdentityHash>,
            Vec<IdentityHash>,
            Vec<IdentityHash>,
            Vec<Cell>,
        ),
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<Vec<IdentityHash>, GameError> {
        let mut dead = self.destroy_minions(minions, source, outcomes)?;
        let mut drained: BTreeSet<Cell> = BTreeSet::new();
        for instance_id in &auras {
            drained.extend(self.destroy_aura_without_settlement(instance_id, source, outcomes)?);
        }
        for instance_id in &artifacts {
            // A dying minion can take artifacts that leave with it.
            if self
                .position
                .artifacts
                .iter()
                .any(|artifact| artifact.card.instance_id == *instance_id)
            {
                self.destroy_artifact_without_settlement(instance_id, source, outcomes)?;
            }
        }
        for cell in sites {
            self.destroy_site_here(cell, source, outcomes)?;
        }
        if !drained.is_empty() {
            self.settle_overlay_layers(&drained.into_iter().collect::<Vec<_>>());
        }
        dead.extend(self.static_power_death_ids()?);
        dead.sort_unstable();
        dead.dedup();
        Ok(dead)
    }

    /// Ward saves the site once, and one that can't be destroyed stays.
    fn destroy_site_here(
        &mut self,
        cell: Cell,
        source: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let Some(site) = self.position.sites[cell.index()].clone() else {
            return Ok(());
        };
        let site_id = &site.card.instance_id;
        if self.consume_site_ward(cell, site_id, outcomes)? {
            return Ok(());
        }
        let protected = matches!(
            &self.rules.cards[usize::from(site.card.card_id.0)].facts,
            CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
        ) && !self.site_abilities_lost(cell);
        outcomes.push(
            if protected {
                "site-destruction-prevented"
            } else {
                "site-destroyed"
            },
            || {
                json!({"cell": cell, "instanceId": site_id, "owner": site.card.owner,
                    "sourceInstanceId": source})
            },
        );
        if !protected {
            self.bury_site(cell, source, outcomes)?;
        }
        Ok(())
    }
}
