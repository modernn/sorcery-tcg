//! Sites that count as adjacent for movement until the turn ends.

use super::super::super::other_seat;
use super::super::{EffectFrame, Game, OutcomeLog};
use crate::ability::{ControllerRelation, LinkedSites};
use crate::board::Cell;
use serde_json::json;

impl Game {
    /// Which squares belong together is settled now, whatever floods or dries later this turn.
    pub(in crate::game) fn op_link_sites(
        &mut self,
        frame: &EffectFrame,
        sites: LinkedSites,
        controller: ControllerRelation,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        let Some(target) = frame.location.as_ref().map(|binding| binding.location.cell) else {
            return;
        };
        let cells: Vec<Cell> = match sites {
            LinkedSites::Land => self.connected_land(target).into_iter().collect(),
            LinkedSites::Water => self.body_of_water(target).into_iter().collect(),
            LinkedSites::TargetAndChosen => {
                let chosen = frame
                    .chosen_site
                    .as_ref()
                    .and_then(|site| self.site_destination_cell(site));
                chosen.into_iter().chain([target]).collect()
            }
        };
        if cells.len() < 2 {
            return;
        }
        let source = frame.source.controller;
        let seat = match controller {
            ControllerRelation::Any => None,
            ControllerRelation::Allied => Some(source),
            ControllerRelation::Enemy => Some(other_seat(source)),
        };
        outcomes.push(
            "sites-linked",
            || json!({"cells": cells, "seat": seat, "sourceInstanceId": frame.source.instance_id}),
        );
        self.position
            .site_links
            .push(super::super::super::SiteLink {
                cells,
                seat,
                source_instance_id: frame.source.instance_id.clone(),
            });
    }
}
