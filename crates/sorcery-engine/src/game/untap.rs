//! Untapping, and untaps that an effect makes a minion skip.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;

impl UnitPosition {
    /// Whether it covers more than one square.
    pub(super) const fn is_large(&self) -> bool {
        self.rings_realm || self.occupied_cells.is_some()
    }

    /// Untaps the minion, unless it owes a skipped untap, which this uses up instead.
    pub(super) fn untap(&mut self) -> bool {
        if !self.tapped || std::mem::take(&mut self.skips_next_untap) {
            return false;
        }
        self.tapped = false;
        true
    }
}

impl Game {
    /// Whether a continuous effect keeps the minion from untapping.
    pub(super) fn untap_forbidden(&self, instance_id: &IdentityHash) -> bool {
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *instance_id
                && unit.tapped
                // Manifest validation rules out an unanswerable recipient query.
                && self
                    .static_forbids(unit, crate::ability::StaticAct::Untap)
                    .unwrap_or(false)
        })
    }

    /// The minion skips its next untap. The rules do not say what two such effects do together;
    /// assumed here: both speak of the same next untap, so it skips one.
    pub(super) fn skip_next_untap(
        &mut self,
        instance_id: &IdentityHash,
        seat: Seat,
        source_instance_id: &IdentityHash,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter_mut()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        if !std::mem::replace(&mut unit.skips_next_untap, true) {
            outcomes.push("minion-skips-next-untap", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": source_instance_id,
                })
            });
        }
        Ok(())
    }
}
