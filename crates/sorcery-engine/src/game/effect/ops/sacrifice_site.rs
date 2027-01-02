//! Sacrificing a site chosen while a program resolves.

use super::super::{EffectFrame, Game, GameError, OutcomeLog};
use crate::board::Cell;
use crate::game::json;

impl Game {
    /// Where the site chosen by the last `choose-site` is now, if it is still there.
    pub(in crate::game) fn chosen_site_cell(&self, frame: &EffectFrame) -> Option<Cell> {
        frame
            .chosen_site
            .as_ref()
            .and_then(|site| self.site_destination_cell(site))
    }

    /// Sacrifices the site at `cell` when the source's controller still controls it.
    pub(in crate::game) fn op_sacrifice_site(
        &mut self,
        frame: &EffectFrame,
        cell: Cell,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(site) = self.position.sites[cell.index()]
            .as_ref()
            .filter(|site| site.controller == frame.source.controller)
        else {
            return Ok(false);
        };
        let source = &frame.source.instance_id;
        outcomes.push("site-sacrificed", || {
            json!({
                "cell": cell,
                "instanceId": site.card.instance_id,
                "owner": site.card.owner,
                "sourceInstanceId": source,
            })
        });
        self.bury_site(cell, source, outcomes)?;
        Ok(true)
    }
}
