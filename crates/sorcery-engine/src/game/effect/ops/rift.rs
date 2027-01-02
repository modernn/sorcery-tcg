//! A row or column pulled apart: some sites next to each other move one square out into the void,
//! and Rubble fills the gap they leave.

use super::super::{
    EffectFrame, EffectSettlement, Game, GameError, Location, OutcomeLog, Region, Value,
};
use crate::board::Cell;
use crate::canonical::identity_hash;
use crate::game::{
    ArtifactPlacement, DamageCasualties, DamageOrigin, UnitDamageSource, UnitKind, json,
};

/// The square that will become the gap, then the one its site moves to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::game) struct Rift {
    gap: Option<Cell>,
    toward: Option<Cell>,
}

impl Rift {
    pub(in crate::game) fn value(self) -> Value {
        json!({"gap": self.gap, "toward": self.toward})
    }
}

/// The square as far beyond `to` as `to` is from `from`, without leaving the realm.
fn onward(from: Cell, to: Cell) -> Option<Cell> {
    Cell::ALL.into_iter().find(|cell| {
        cell.file_index() == 2 * to.file_index() - from.file_index()
            && cell.rank_index() == 2 * to.rank_index() - from.rank_index()
    })
}

impl Game {
    /// The sites that move when the row or column opens at `gap` and its site goes to `toward`,
    /// nearest first. There has to be a site on the other side of the gap to part from, and void
    /// where the last of them goes.
    fn rift_run(&self, gap: Cell, toward: Cell) -> Option<Vec<(Cell, Cell)>> {
        let behind = onward(toward, gap)?;
        if !self.surface_location_exists(gap) || !self.surface_location_exists(behind) {
            return None;
        }
        let (mut from, mut to) = (gap, toward);
        let mut run = Vec::new();
        loop {
            if self.site_stays_put(from) {
                return None;
            }
            run.push((from, to));
            if !self.surface_location_exists(to) {
                return Some(run);
            }
            (from, to) = (to, onward(from, to)?);
        }
    }

    fn anything_in_void_at(&self, cell: Cell) -> bool {
        self.position.units.iter().any(|unit| {
            unit.region == Region::Void && Self::unit_occupied_cells(unit).contains(&cell)
        }) || self.position.artifacts.iter().any(|artifact| {
            matches!(artifact.placement, ArtifactPlacement::Loose { location, region: Region::Void }
                if location == cell)
        }) || self.position.auras.iter().any(|aura| aura.cells == [cell])
    }

    pub(in crate::game) fn rift_choices(&self, rift: Option<Rift>) -> Vec<Location> {
        let sides = |gap: Cell| {
            Cell::ALL.into_iter().filter(move |toward| {
                gap.file_index().abs_diff(toward.file_index())
                    + gap.rank_index().abs_diff(toward.rank_index())
                    == 1
                    && self.rift_run(gap, *toward).is_some()
            })
        };
        let cells: Vec<Cell> = match rift.unwrap_or_default() {
            Rift {
                toward: Some(_), ..
            } => Vec::new(),
            Rift { gap: Some(gap), .. } => sides(gap).collect(),
            Rift { gap: None, .. } => Cell::ALL
                .into_iter()
                .filter(|gap| sides(*gap).next().is_some())
                .collect(),
        };
        cells
            .into_iter()
            .map(|cell| Location {
                cell,
                region: Region::Surface,
            })
            .collect()
    }

    pub(in crate::game) fn answer_rift(frame: &mut EffectFrame, cell: Cell) {
        let rift = frame.rift.get_or_insert_default();
        if rift.gap.is_none() {
            rift.gap = Some(cell);
        } else {
            rift.toward = Some(cell);
        }
    }

    /// Pulls the row or column apart as chosen. The Rubble damages every minion near it.
    pub(in crate::game) fn op_pull_apart(
        &mut self,
        frame: &mut EffectFrame,
        amount: u8,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<DamageCasualties, GameError> {
        let Some(Rift {
            gap: Some(gap),
            toward: Some(toward),
        }) = frame.rift.take()
        else {
            return Ok(DamageCasualties::default());
        };
        let run = self.rift_run(gap, toward).ok_or(GameError::IllegalAction)?;
        let (_, filled) = *run.last().ok_or(GameError::IllegalAction)?;
        if self.anything_in_void_at(filled) {
            return Err(GameError::UnsupportedMechanic(
                "moving a site over something in the void".to_owned(),
            ));
        }
        self.refuse_waiting_entries()?;
        self.move_sites(frame, &run);
        let source_id = frame.source.instance_id.clone();
        let rubble = identity_hash(&json!({
            "cell": gap,
            "kind": "rubble",
            "sourceInstanceId": source_id,
            "stateVersion": self.position.state_version,
        }))?;
        self.position.sites[gap.index()] = None;
        self.position.rubble[gap.index()] = Some(rubble.clone());
        self.settle_overlay_layers(&[gap]);
        outcomes.push("sites-pulled-apart", || {
            json!({
                "moved": run.iter().map(|(from, to)| json!({"from": from, "to": to}))
                    .collect::<Vec<_>>(),
                "sourceInstanceId": source_id,
            })
        });
        outcomes.push(
            "rubble-created",
            || json!({"cell": gap, "instanceId": rubble, "sourceInstanceId": source_id}),
        );
        frame.pending_settlement = Some(EffectSettlement::Consequences);
        let hits: Vec<_> = self
            .position
            .units
            .iter()
            .filter(|unit| {
                unit.region == Region::Surface
                    && Self::footprints_nearby(&[gap], Self::unit_occupied_cells(unit))
                    && !self.shielded_from_sites(Self::minion_standing(unit))
            })
            .map(|unit| {
                (
                    unit.card.instance_id.clone(),
                    UnitKind::Minion,
                    unit.controller,
                    vec![u16::from(amount)],
                )
            })
            .collect();
        // The Rubble deals the damage, not the unit that made it.
        let realm = frame.source.realm.take();
        let damage = std::mem::replace(
            &mut frame.source.damage,
            UnitDamageSource {
                card: frame.card_id,
                origin: DamageOrigin::Other,
                current_power: 0,
                lethal: false,
            },
        );
        let dealt = self.deal_damage_group(frame, hits, None, "rubble-damage-allocated", outcomes);
        frame.source.realm = realm;
        frame.source.damage = damage;
        let casualties = dealt?;
        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)
    }
}
