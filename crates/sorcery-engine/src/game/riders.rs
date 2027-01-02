//! Units carried by other units.
//!
//! A carried unit moves along with its carrier as a forced move. It stays a full unit: once it
//! no longer shares a location with its carrier, or the carrier can't carry any more, it is
//! simply there on its own.

#[allow(clippy::wildcard_imports)] // One module, split by area.
use super::*;
use crate::facts::{CarriedKind, UnitCarrying};
use effect::RealmReference;

/// One unit on another.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Rider {
    unit: RealmReference,
    carrier: RealmReference,
}

impl Rider {
    pub(super) fn value(&self) -> Value {
        json!({
            "carrierInstanceId": self.carrier.instance_id(),
            "unitInstanceId": self.unit.instance_id(),
        })
    }
}

/// The minions a move brought somewhere, each with the sites it was at before.
pub(super) type RidersBefore = Vec<(IdentityHash, Vec<RealmReference>)>;

impl Game {
    fn rider_unit(&self, reference: &RealmReference) -> Option<UnitTarget> {
        for (seat, player) in [Seat::North, Seat::South]
            .into_iter()
            .zip(&self.position.players)
        {
            if reference.matches(&player.avatar.card) {
                return Some(UnitTarget::Avatar {
                    instance_id: player.avatar.card.instance_id.clone(),
                    seat,
                });
            }
        }
        self.position
            .units
            .iter()
            .find(|unit| reference.matches(&unit.card))
            .map(|unit| UnitTarget::Minion {
                instance_id: unit.card.instance_id.clone(),
                seat: unit.controller,
            })
    }

    /// The ability to carry units that a minion has now.
    fn carrying_ability(&self, unit: &UnitPosition) -> Option<UnitCarrying> {
        self.minion_facts_of(unit)
            .may_carry
            .filter(|_| !self.minion_abilities_lost(unit))
    }

    /// The minion that carries this unit where the unit is, or would be, now.
    pub(super) fn carrier_at(
        &self,
        instance_id: &IdentityHash,
        cell: Cell,
        region: Region,
    ) -> Option<&UnitPosition> {
        let rider = self
            .position
            .riders
            .iter()
            .find(|rider| rider.unit.instance_id() == instance_id)?;
        self.position.units.iter().find(|unit| {
            rider.carrier.matches(&unit.card)
                && unit.region == region
                && Self::unit_occupied_cells(unit).contains(&cell)
                && self.carrying_ability(unit).is_some()
        })
    }

    /// Whether the minion that carries this one gives it a keyword.
    pub(super) fn carrier_grants(
        &self,
        unit: &UnitPosition,
        has: impl Fn(&UnitPosition, &MinionFacts) -> bool,
    ) -> bool {
        !self.position.riders.is_empty()
            && self
                .carrier_at(&unit.card.instance_id, unit.location, unit.region)
                .is_some_and(|carrier| has(carrier, self.minion_facts_of(carrier)))
    }

    /// Everyone this unit carries.
    pub(super) fn carried_units(&self, instance_id: &IdentityHash) -> Vec<UnitTarget> {
        self.position
            .riders
            .iter()
            .filter(|rider| rider.carrier.instance_id() == instance_id)
            .filter_map(|rider| self.rider_unit(&rider.unit))
            .collect()
    }

    /// The units here that this one could pick up now, and how many of them at most.
    pub(super) fn units_to_pick_up(
        &self,
        carrier: &UnitTarget,
        cell: Cell,
        region: Region,
    ) -> Result<(Vec<IdentityHash>, usize), GameError> {
        let UnitTarget::Minion {
            instance_id: own,
            seat,
        } = carrier
        else {
            return Ok((Vec::new(), 0));
        };
        let Some(ability) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *own)
            .and_then(|unit| self.carrying_ability(unit))
        else {
            return Ok((Vec::new(), 0));
        };
        let room = if ability.any {
            usize::MAX
        } else {
            1_usize.saturating_sub(self.carried_units(own).len())
        };
        // Nobody picks up the one that carries it, however many carry each other.
        let mut above = vec![own.clone()];
        while let Some(rider) = self.position.riders.iter().find(|rider| {
            above.contains(rider.unit.instance_id()) && !above.contains(rider.carrier.instance_id())
        }) {
            above.push(rider.carrier.instance_id().clone());
        }
        let strength = |target: &UnitTarget| match target {
            UnitTarget::Avatar { seat, .. } => Ok(u16::from(self.avatar_entry_power(*seat))),
            UnitTarget::Minion { instance_id, .. } => self.minion_power_now(instance_id),
        };
        let own_strength = strength(carrier)?;
        let mut found = Vec::new();
        for side in [Seat::North, Seat::South] {
            if side != *seat && ability.who != CarriedKind::Minion {
                continue;
            }
            for target in self.seat_unit_targets(side) {
                let id = target.instance_id();
                if (matches!(target, UnitTarget::Avatar { .. }) && ability.who != CarriedKind::Ally)
                    || above.contains(id)
                    || self.unit_target_location(&target)? != (Location { cell, region })
                    || self
                        .position
                        .riders
                        .iter()
                        .any(|rider| rider.unit.instance_id() == id)
                    || self.minion_is_swallowed(id)
                    || self.position.units.iter().any(|unit| {
                        unit.card.instance_id == *id
                            && (unit.is_large() || unit.rings_realm || unit.death_marked)
                    })
                    || (side != *seat
                        && self.position.units.iter().any(|unit| {
                            unit.card.instance_id == *id && self.minion_has_active_stealth(unit)
                        }))
                    || (ability.weaker && strength(&target)? >= own_strength)
                {
                    continue;
                }
                found.push(id.clone());
            }
        }
        found.sort_unstable();
        Ok((found, room))
    }

    /// Puts chosen units on their carrier. An opponent's Ward is spent instead.
    pub(super) fn pick_up_units(
        &mut self,
        carrier: &UnitTarget,
        chosen: &[IdentityHash],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let onto = self.unit_reference(carrier)?;
        for side in [Seat::North, Seat::South] {
            for target in self.seat_unit_targets(side) {
                let id = target.instance_id();
                if !chosen.contains(id) {
                    continue;
                }
                if side != carrier.seat()
                    && let Some(unit) = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| unit.card.instance_id == *id && unit.warded)
                {
                    unit.warded = false;
                    outcomes.push("ward-broken", || json!({ "instanceId": id, "seat": side }));
                    continue;
                }
                let unit = self.unit_reference(&target)?;
                self.position.riders.push(Rider {
                    unit,
                    carrier: onto.clone(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn drop_units(&mut self, chosen: &[IdentityHash]) {
        self.position
            .riders
            .retain(|rider| !chosen.contains(rider.unit.instance_id()));
    }

    /// Drops everyone whose carrier is gone, elsewhere, or no longer able to carry.
    pub(super) fn settle_riders(&mut self) {
        if self.position.riders.is_empty() {
            return;
        }
        let fallen: Vec<_> = self
            .position
            .riders
            .iter()
            .filter(|rider| {
                let Some(target) = self.rider_unit(&rider.unit) else {
                    return true;
                };
                let Ok(at) = self.unit_target_location(&target) else {
                    return true;
                };
                self.carrier_at(target.instance_id(), at.cell, at.region)
                    .is_none_or(|carrier| !rider.carrier.matches(&carrier.card))
            })
            .map(|rider| rider.unit.instance_id().clone())
            .collect();
        self.drop_units(&fallen);
    }

    /// Every minion that would come along with this one, each with the sites it is at.
    pub(super) fn riders_before(
        &self,
        instance_id: &IdentityHash,
    ) -> Result<RidersBefore, GameError> {
        let mut found = Vec::new();
        let mut open = vec![instance_id.clone()];
        while let Some(carrier) = open.pop() {
            for target in self.carried_units(&carrier) {
                if let UnitTarget::Minion { instance_id, .. } = target {
                    let sites = self.minion_occupied_site_incarnations(&instance_id)?;
                    open.push(instance_id.clone());
                    found.push((instance_id, sites));
                }
            }
        }
        Ok(found)
    }

    /// Brings those a minion carries from where it was to where it is now. Whoever can't go
    /// there, or can't be moved, stays behind and is dropped.
    pub(super) fn bring_riders(
        &mut self,
        instance_id: &IdentityHash,
        from: (Region, &[Cell]),
        to: Location,
    ) -> Result<(), GameError> {
        for target in self.carried_units(instance_id) {
            let at = self.unit_target_location(&target)?;
            if at.region != from.0 || !from.1.contains(&at.cell) {
                continue;
            }
            if at == to {
                continue;
            }
            if self.minion_resists_teleport(target.instance_id())
                || self.avatar_is_kept(&target, to.cell)
                || !self.teleport_entry_allowed(
                    to,
                    target.seat(),
                    self.unit_target_entry_power(&target)?,
                )
                || (matches!(target, UnitTarget::Avatar { .. }) && to.region != Region::Surface)
            {
                let left = [target.instance_id().clone()];
                self.drop_units(&left);
                continue;
            }
            match &target {
                UnitTarget::Avatar { seat, .. } => {
                    self.position.players[seat_index(*seat)].avatar.location = to.cell;
                    self.record_avatar_trail(*seat, &[at, to]);
                    self.record_avatar_entry(*seat, &[at, to])?;
                }
                UnitTarget::Minion { instance_id, .. } => {
                    self.relocate_minion_with_riders(instance_id, to, None)?;
                }
            }
        }
        Ok(())
    }

    /// Whoever moves away from its carrier on its own is carried no longer.
    pub(super) fn leave_carrier(&mut self, instance_id: &IdentityHash, to: Location) {
        if !self.position.riders.is_empty()
            && self.carrier_at(instance_id, to.cell, to.region).is_none()
        {
            self.drop_units(std::slice::from_ref(instance_id));
        }
    }
}
