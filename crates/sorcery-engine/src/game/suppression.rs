//! What an ability puts on sites, and on minions for as long as its source stays in the realm.
//!
//! A mark belongs to the exact site or Rubble it was put on and is gone once that has left. One
//! that lasts while its source is in the realm is asked live, so nothing happens when it ends.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::ability::{EffectDuration, MinionSuppression, SiteSuppression, SuppressedSites};
use effect::{EffectFrame, RealmReference, SiteDestinationReference};

/// When something an ability put in place ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MarkEnd {
    /// As this player's next turn starts.
    NextTurnOf(Seat),
    /// When the exact source is no longer in the realm.
    SourceLeaves,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SiteMark {
    site: SiteDestinationReference,
    source: RealmReference,
    end: MarkEnd,
    how: SiteSuppression,
}

impl SiteMark {
    pub(super) fn follow(&mut self, moved: &[(crate::board::Cell, crate::board::Cell)]) {
        self.site.follow(moved);
    }

    pub(super) fn value(&self) -> Value {
        json!({
            "expiresAtSeat": match self.end {
                MarkEnd::NextTurnOf(seat) => Some(seat),
                MarkEnd::SourceLeaves => None,
            },
            "how": self.how,
            "site": self.site.value(),
            "source": self.source.value(),
        })
    }
}

/// A minion disabled for as long as `source` is in the realm.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HeldMinion {
    unit: RealmReference,
    source: RealmReference,
    /// The source carries it along wherever it goes.
    swallowed: bool,
}

impl HeldMinion {
    pub(super) fn value(&self) -> Value {
        let mut value = json!({"source": self.source.value(), "unit": self.unit.value()});
        if self.swallowed {
            value["swallowed"] = json!(true);
        }
        value
    }
}

impl Game {
    fn site_marks_at(&self, cell: Cell) -> impl Iterator<Item = &SiteMark> {
        self.position.site_marks.iter().filter(move |mark| {
            self.site_destination_cell(&mark.site) == Some(cell)
                && (mark.end != MarkEnd::SourceLeaves || self.realm_reference_exists(&mark.source))
        })
    }

    /// Whether the site at `cell` is silenced or disabled by anything but a continuous effect.
    pub(super) fn site_abilities_lost_otherwise(&self, cell: Cell) -> bool {
        self.site_marks_at(cell).next().is_some() || self.site_loses_abilities_to_auras(cell)
    }

    /// Whether an ability silenced or disabled the site that is at `cell` now.
    pub(super) fn site_is_suppressed(&self, cell: Cell) -> bool {
        self.site_marks_at(cell).next().is_some() || self.static_site_suppression(cell).is_some()
    }

    /// Whether an ability stops the site at `cell` from providing affinity.
    pub(super) fn site_mark_stops_affinity(&self, cell: Cell) -> bool {
        self.site_marks_at(cell)
            .any(|mark| mark.how != SiteSuppression::Silenced)
            || self.static_site_suppression(cell) == Some(MinionSuppression::Disabled)
    }

    /// Whether an ability disabled the site at `cell`, which then provides no mana either.
    pub(super) fn site_is_disabled(&self, cell: Cell) -> bool {
        self.site_marks_at(cell)
            .any(|mark| mark.how == SiteSuppression::Disabled)
            || self.static_site_suppression(cell) == Some(MinionSuppression::Disabled)
    }

    /// Whether some site could gain its affinity, and so its water, back when a minion leaves.
    pub(super) fn has_affinity_marks(&self) -> bool {
        self.position
            .site_marks
            .iter()
            .any(|mark| mark.how != SiteSuppression::Silenced)
    }

    /// Whether the minion is disabled by something that is still in the realm.
    pub(super) fn minion_is_held(&self, unit: &UnitPosition, kept: bool) -> bool {
        self.position.held_minions.iter().any(|held| {
            held.unit.matches(&unit.card) && (self.realm_reference_exists(&held.source) || kept)
        })
    }

    /// The site the minion is on, when that site keeps disabled minions as they are.
    pub(super) fn disable_keeper(&self, unit: &UnitPosition) -> Option<&IdentityHash> {
        self.unshielded_disable_keeper(unit)
            .filter(|_| !self.shielded_from_sites(Self::minion_standing(unit)))
    }

    /// The same if nothing shielded the minion from sites.
    pub(super) fn unshielded_disable_keeper(&self, unit: &UnitPosition) -> Option<&IdentityHash> {
        Self::unit_occupied_cells(unit)
            .iter()
            .find_map(|cell| self.disable_keeper_at(*cell))
    }

    fn disable_keeper_at(&self, cell: Cell) -> Option<&IdentityHash> {
        let site = self.position.sites[cell.index()].as_ref()?;
        matches!(&self.rules.cards[usize::from(site.card.card_id.0)].facts,
            CardFacts::Site(facts) if facts.disabled_here_until_leaving)
        .then_some(&site.card.instance_id)
        .filter(|_| !self.site_abilities_lost(cell))
    }

    /// Before an Aura that disables leaves its squares: what it disabled on a site that keeps it so
    /// stays disabled.
    pub(super) fn keep_aura_disables(&mut self, aura_index: usize) {
        let aura = &self.position.auras[aura_index];
        if !matches!(&self.rules.cards[usize::from(aura.card.card_id.0)].facts,
            CardFacts::Aura(facts)
                if facts.effect == super::AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites)
        {
            return;
        }
        let source_instance_id = aura.card.instance_id.clone();
        let (cells, seat) = (aura.cells.clone(), self.position.active_seat);
        let kept: Vec<_> = (0..self.position.units.len())
            .filter(|index| {
                let unit = &self.position.units[*index];
                unit.region == crate::board::Region::Surface
                    && Self::unit_occupied_cells(unit)
                        .iter()
                        .any(|cell| cells.contains(cell))
                    && self.disable_keeper(unit).is_some()
                    && !self.minion_cannot_be_disabled(&unit.card.instance_id)
            })
            .collect();
        for index in kept {
            self.position.units[index]
                .disable_effects
                .push(super::DisableEffect {
                    expires_at_seat: seat,
                    overstayed: true,
                    source_instance_id: source_instance_id.clone(),
                });
        }
    }

    /// A minion that left every site that kept it disabled is free of what disabled it there.
    pub(super) fn end_kept_disables(
        &mut self,
        unit_index: usize,
        (layer, before): (super::Region, &[Cell]),
    ) {
        let seat = self.position.units[unit_index].controller;
        if self.shielded_from_sites((layer, before, seat)) {
            return;
        }
        let after = Self::unit_occupied_cells(&self.position.units[unit_index]).to_vec();
        let keepers = |cells: &[Cell]| -> Vec<IdentityHash> {
            cells
                .iter()
                .filter_map(|cell| self.disable_keeper_at(*cell).cloned())
                .collect()
        };
        let (left, now) = (keepers(before), keepers(&after));
        if left.is_empty() || left.iter().any(|site| now.contains(site)) {
            return;
        }
        let unit = &mut self.position.units[unit_index];
        unit.disable_effects.clear();
        unit.disabled_until_damaged = false;
        let card = &unit.card;
        self.position
            .held_minions
            .retain(|held| held.swallowed || !held.unit.matches(card));
    }

    /// Silences or disables sites. They are fixed now; a site played later is not among them.
    pub(in crate::game) fn op_suppress_sites(
        &mut self,
        frame: &EffectFrame,
        sites: SuppressedSites,
        how: SiteSuppression,
        duration: EffectDuration,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = frame
            .source
            .realm
            .clone()
            .or_else(|| frame.source.actor.clone())
            .ok_or(GameError::IllegalAction)?;
        let (region, anchor) = match sites {
            SuppressedSites::Target => {
                let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
                if binding.state != effect::BindingState::Active {
                    return Ok(());
                }
                (Region::Surface, vec![binding.location.cell])
            }
            _ => self.effect_anchor(&frame.source)?,
        };
        let cells: BTreeSet<_> = match sites {
            SuppressedSites::Target => anchor.into_iter().collect(),
            SuppressedSites::Source if region == Region::Void => BTreeSet::new(),
            SuppressedSites::Source => anchor.into_iter().collect(),
            SuppressedSites::NearSource => {
                let edges = JoinedEdges::default();
                anchor
                    .into_iter()
                    .flat_map(|cell| {
                        std::iter::once(cell)
                            .chain(cell.bordering(edges))
                            .chain(cell.diagonals(edges))
                    })
                    .collect()
            }
        };
        let end = match duration {
            EffectDuration::UntilYourNextTurn => MarkEnd::NextTurnOf(frame.source.controller),
            EffectDuration::WhileSourceInRealm => MarkEnd::SourceLeaves,
            EffectDuration::ThisTurn | EffectDuration::NoEnd => {
                return Err(GameError::IllegalAction);
            }
        };
        let mut changed = Vec::new();
        for cell in cells {
            if self.site_cannot_be_modified(cell) {
                continue;
            }
            let Some(site) = self.capture_site_destination(cell)? else {
                continue;
            };
            outcomes.push("site-suppressed", || {
                json!({
                    "cell": cell,
                    "duration": duration,
                    "how": how,
                    "instanceId": site.instance_id(),
                    "sourceInstanceId": frame.source.instance_id,
                })
            });
            self.position.site_marks.push(SiteMark {
                site,
                source: source.clone(),
                end,
                how,
            });
            changed.push(cell);
        }
        self.settle_overlay_layers(&changed);
        Ok(())
    }

    /// Disables minions for as long as the source of the ability is in the realm.
    pub(in crate::game) fn hold_minions(
        &mut self,
        frame: &EffectFrame,
        recipients: &[(IdentityHash, UnitKind, Seat)],
        swallowed: bool,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let source = frame.source.realm.clone().ok_or(GameError::IllegalAction)?;
        for (instance_id, _, seat) in recipients {
            if swallowed {
                let small = |id: &IdentityHash| {
                    self.position.units.iter().any(|unit| {
                        unit.card.instance_id == *id && !unit.is_large() && !unit.rings_realm
                    })
                };
                if !small(instance_id)
                    || !small(source.instance_id())
                    || self.minion_cannot_be_disabled(instance_id)
                {
                    return Err(GameError::UnsupportedMechanic(
                        "swallowing a large minion or one that can't be disabled".to_owned(),
                    ));
                }
            }
            if self.minion_cannot_be_disabled(instance_id) {
                continue;
            }
            let unit = self
                .position
                .units
                .iter_mut()
                .find(|unit| unit.card.instance_id == *instance_id)
                .ok_or(GameError::IllegalAction)?;
            unit.stealthed = false;
            unit.warded = false;
            let held = HeldMinion {
                unit: RealmReference::from_card(&unit.card),
                source: source.clone(),
                swallowed,
            };
            if self.position.held_minions.contains(&held) {
                continue;
            }
            self.position.held_minions.push(held);
            outcomes.push("minion-disabled", || {
                json!({
                    "instanceId": instance_id,
                    "seat": seat,
                    "sourceInstanceId": frame.source.instance_id,
                    "whileSourceInRealm": true,
                })
            });
        }
        Ok(())
    }

    /// Who carries the minion, while that one is in the realm.
    fn swallower(&self, card: &CardInstance) -> Option<&UnitPosition> {
        self.position
            .held_minions
            .iter()
            .filter(|held| held.swallowed && held.unit.matches(card))
            .find_map(|held| {
                self.position
                    .units
                    .iter()
                    .find(|unit| held.source.matches(&unit.card))
            })
    }

    pub(super) fn minion_is_swallowed(&self, instance_id: &IdentityHash) -> bool {
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *instance_id && self.swallower(&unit.card).is_some()
        })
    }

    /// A swallowed minion that is teleported is free and no longer disabled by what had it.
    pub(super) fn release_swallowed(&mut self, instance_id: &IdentityHash) {
        self.position
            .held_minions
            .retain(|held| !held.swallowed || held.unit.instance_id() != instance_id);
    }

    /// Brings every swallowed minion to where its carrier is now.
    pub(super) fn carry_swallowed(&mut self) -> Result<(), GameError> {
        while let Some((instance_id, location)) = self.position.units.iter().find_map(|unit| {
            let carrier = self.swallower(&unit.card)?;
            let location = Location {
                cell: carrier.location,
                region: carrier.region,
            };
            (location
                != Location {
                    cell: unit.location,
                    region: unit.region,
                })
            .then(|| (unit.card.instance_id.clone(), location))
        }) {
            self.relocate_minion(&instance_id, location, None)?;
        }
        Ok(())
    }

    /// Ends what lasted until this player's turn and forgets what nothing can show any more.
    pub(super) fn end_suppression(&mut self, next_seat: Seat, outcomes: &mut OutcomeLog<'_>) {
        self.end_unit_shields(next_seat);
        if self.position.site_marks.is_empty() && self.position.held_minions.is_empty() {
            return;
        }
        let marks = std::mem::take(&mut self.position.site_marks);
        let (kept, ended): (Vec<_>, Vec<_>) = marks.into_iter().partition(|mark| {
            self.site_destination_cell(&mark.site).is_some()
                && match mark.end {
                    MarkEnd::NextTurnOf(seat) => seat != next_seat,
                    MarkEnd::SourceLeaves => self.realm_reference_exists(&mark.source),
                }
        });
        self.position.site_marks = kept;
        let mut cells = Vec::new();
        for mark in ended {
            let Some(cell) = self.site_destination_cell(&mark.site) else {
                continue;
            };
            cells.push(cell);
            outcomes.push(
                "site-suppression-ended",
                || json!({"cell": cell, "sourceInstanceId": mark.source.instance_id()}),
            );
        }
        let mut held = std::mem::take(&mut self.position.held_minions);
        held.retain(|held| {
            self.realm_reference_exists(&held.unit)
                && (self.realm_reference_exists(&held.source)
                    || self.position.units.iter().any(|unit| {
                        held.unit.matches(&unit.card) && self.disable_keeper(unit).is_some()
                    }))
        });
        self.position.held_minions = held;
        self.settle_overlay_layers(&cells);
    }

    /// What is on `cell`'s site, as every player sees it.
    pub(super) fn site_marks_public_value(&self, cell: Cell) -> Option<Value> {
        let marks: Vec<_> = self
            .site_marks_at(cell)
            .map(|mark| json!(mark.how))
            .collect();
        (!marks.is_empty()).then(|| json!(marks))
    }
}
