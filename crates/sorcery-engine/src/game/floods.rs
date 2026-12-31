//! Floods that an ability puts on one site, each with its own start and end.
//!
//! A flood belongs to the exact site or Rubble it was put on: it moves with that site and is
//! gone once that site has left. It takes its place among the terrain Auras by age.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::ability::{ChoiceSiteArea, FloodDuration};
use effect::{EffectSource, RealmReference, SiteDestinationReference};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SiteFlood {
    site: SiteDestinationReference,
    source: RealmReference,
    duration: FloodDuration,
    /// The terrain Auras that were in the realm first; every other one is newer.
    older_auras: Vec<RealmReference>,
}

impl SiteFlood {
    pub(super) fn value(&self) -> Value {
        json!({
            "duration": self.duration,
            "olderAuras": self.older_auras.iter().map(RealmReference::value).collect::<Vec<_>>(),
            "site": self.site.value(),
            "source": self.source.value(),
        })
    }
}

impl Game {
    /// How many of the current Auras are older than each flood on `cell`.
    pub(super) fn site_flood_ages(&self, cell: Cell) -> Vec<usize> {
        self.position
            .site_floods
            .iter()
            .filter(|flood| self.site_destination_cell(&flood.site) == Some(cell))
            .map(|flood| {
                self.position
                    .auras
                    .iter()
                    .rposition(|aura| {
                        flood
                            .older_auras
                            .iter()
                            .any(|older| older.matches(&aura.card))
                    })
                    .map_or(0, |index| index + 1)
            })
            .collect()
    }

    /// The sites an ability may choose as it resolves, Rubble included.
    pub(super) fn choice_sites(
        &self,
        source: &EffectSource,
        area: ChoiceSiteArea,
    ) -> Result<Vec<Cell>, GameError> {
        // A site is adjacent to every layer beside it, the void included.
        let (_, anchor) = self.effect_anchor(source)?;
        let mut cells = BTreeSet::new();
        match area {
            ChoiceSiteArea::AdjacentToSource => {
                for cell in anchor {
                    cells.insert(cell);
                    cells.extend(cell.bordering(false));
                }
            }
            ChoiceSiteArea::NearSourceBodyOfWater => {
                for cell in anchor
                    .into_iter()
                    .flat_map(|cell| self.body_of_water(cell))
                    .collect::<BTreeSet<_>>()
                {
                    cells.insert(cell);
                    cells.extend(cell.bordering(false));
                    cells.extend(cell.diagonals(false));
                }
            }
        }
        cells.retain(|cell| self.surface_location_exists(*cell));
        Ok(cells.into_iter().collect())
    }

    /// Floods the chosen site, ending the older flood of the same ability in the same moment.
    /// Returns whether the realm has to settle.
    pub(super) fn flood_site(
        &mut self,
        site: Option<&SiteDestinationReference>,
        source: &RealmReference,
        duration: FloodDuration,
        outcomes: &mut OutcomeLog<'_>,
    ) -> bool {
        let Some((site, cell)) =
            site.and_then(|site| Some((site, self.site_destination_cell(site)?)))
        else {
            return false;
        };
        let protected = self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| {
                matches!(
                    &self.rules.cards[usize::from(site.card.card_id.0)].facts,
                    CardFacts::Site(facts) if facts.cannot_be_moved_destroyed_or_modified
                )
            });
        if protected {
            return false;
        }
        let ended = match duration {
            FloodDuration::UntilUsedAgain => self.remove_site_floods(|flood| {
                flood.duration == FloodDuration::UntilUsedAgain && flood.source == *source
            }),
            FloodDuration::ThisTurn => Vec::new(),
        };
        let older_auras = self
            .position
            .auras
            .iter()
            .filter(|aura| self.aura_changes_site_water(aura))
            .map(|aura| RealmReference::from_card(&aura.card))
            .collect();
        self.position.site_floods.push(SiteFlood {
            site: site.clone(),
            source: source.clone(),
            duration,
            older_auras,
        });
        outcomes.push("site-flooded", || {
            json!({
                "cell": cell,
                "duration": duration,
                "endedFloodCells": ended,
                "instanceId": site.instance_id(),
                "sourceInstanceId": source.instance_id(),
            })
        });
        let mut changed = ended;
        changed.push(cell);
        self.settle_overlay_layers(&changed);
        true
    }

    /// Ends every flood that lasts for the turn. Returns whether the caller has to settle.
    pub(super) fn end_this_turn_floods(&mut self, outcomes: &mut OutcomeLog<'_>) -> bool {
        let ended = self.remove_site_floods(|flood| flood.duration == FloodDuration::ThisTurn);
        for cell in &ended {
            outcomes.push("site-flood-ended", || json!({ "cell": cell }));
        }
        self.settle_overlay_layers(&ended);
        !ended.is_empty()
    }

    /// Forgets the floods of a site or Rubble that is no longer in the realm.
    pub(super) fn drop_departed_site_floods(&mut self) {
        if self.position.site_floods.is_empty() {
            return;
        }
        let mut floods = std::mem::take(&mut self.position.site_floods);
        floods.retain(|flood| self.site_destination_cell(&flood.site).is_some());
        self.position.site_floods = floods;
    }

    /// Ends the floods on Rubble that was destroyed again. The new Rubble keeps the identity of
    /// the old, but nothing that was put on the old. The caller settles the realm.
    pub(super) fn end_floods_on_destroyed_rubble(&mut self, cell: Cell) {
        let ended = self.remove_site_floods(|flood| {
            matches!(&flood.site, SiteDestinationReference::Rubble { cell: on, .. } if *on == cell)
        });
        self.settle_overlay_layers(&ended);
    }

    /// The floods on `cell` as every player sees them.
    pub(super) fn site_floods_public_value(&self, cell: Cell) -> Option<Value> {
        let floods: Vec<_> = self
            .position
            .site_floods
            .iter()
            .filter(|flood| self.site_destination_cell(&flood.site) == Some(cell))
            .map(|flood| {
                json!({
                    "duration": flood.duration,
                    "sourceInstanceId": flood.source.instance_id(),
                })
            })
            .collect();
        (!floods.is_empty()).then(|| json!(floods))
    }

    /// Removes the matching floods and returns the squares they were on.
    fn remove_site_floods(&mut self, ends: impl Fn(&SiteFlood) -> bool) -> Vec<Cell> {
        let (ended, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.position.site_floods)
            .into_iter()
            .partition(ends);
        self.position.site_floods = kept;
        ended
            .iter()
            .filter_map(|flood| self.site_destination_cell(&flood.site))
            .collect()
    }
}
