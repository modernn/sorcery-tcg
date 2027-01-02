//! "When it enters a place": who watches, what counts as entering, and when the triggers go.
//!
//! Every move of a minion passes [`Game::record_entry`], which only notes what is due. The owner
//! of the move lets it go with [`Game::begin_waiting_entries`] once the step has settled, so a
//! trigger on the way resolves before the next step and one at the end before the attack.

use super::effect::{EffectFrame, EffectSource, RealmReference};
use super::triggers::GenesisTrigger;
use super::{
    AbilityEntry, ArtifactEffect, AuraEffect, AuraPosition, CardFacts, Cell, DamageOrigin, Game,
    GameError, IdentityHash, Location, OutcomeLog, Region, UnitDamageSource, UnitPosition,
    UnitTarget, Value, json,
};

/// One corner a minion has entered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PlaceEntry {
    unit: RealmReference,
    cell: Cell,
    /// Whether the minion had its ability then.
    triggered: bool,
}

impl PlaceEntry {
    pub(super) fn value(&self) -> Value {
        json!({"unit": self.unit.value(), "cell": self.cell, "triggered": self.triggered})
    }
}

fn unresolved(what: &str) -> GameError {
    GameError::UnsupportedMechanic(format!("{what} is unresolved"))
}

impl Game {
    /// Notes the triggers of a minion that now covers squares outside `before`. Another layer of
    /// a square it already covered is not a new place.
    pub(super) fn record_entry(
        &mut self,
        instance_id: &IdentityHash,
        before: &[Cell],
    ) -> Result<(), GameError> {
        if !self.rules.has_place_entry {
            return Ok(());
        }
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let card_id = unit.card.card_id;
        self.record_aura_entries(instance_id, before)?;
        self.record_minion_ambush(instance_id, before)?;
        if !self.watches_corners(card_id) {
            return Ok(());
        }
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return Ok(());
        };
        let corners: Vec<_> = Self::unit_occupied_cells(unit)
            .iter()
            .copied()
            .filter(|cell| cell.is_realm_corner() && !before.contains(cell))
            .collect();
        let reference = RealmReference::from_card(&unit.card);
        let triggered = !self.minion_abilities_lost(unit);
        let target = UnitTarget::Minion {
            instance_id: instance_id.clone(),
            seat: unit.controller,
        };
        for cell in corners {
            let earlier = self
                .position
                .place_entries
                .iter()
                .find(|entry| entry.unit.instance_id() == instance_id && entry.cell == cell);
            match earlier {
                Some(entry) if entry.triggered && entry.unit == reference => continue,
                // The rules do not say whether it remembers corners from before it left, or
                // uses one up while it has no abilities.
                Some(_) if triggered => {
                    return Err(unresolved(
                        "entering a corner again after losing the ability",
                    ));
                }
                _ => {}
            }
            self.position.place_entries.push(PlaceEntry {
                unit: reference.clone(),
                cell,
                triggered,
            });
            if !triggered {
                continue;
            }
            let waiting = |trigger: &GenesisTrigger| {
                matches!(trigger, GenesisTrigger::Compiled(frame)
                    if frame.source.instance_id == *instance_id)
            };
            if self.position.waiting_entries.iter().any(waiting) {
                return Err(unresolved(
                    "entering a second place before the first trigger",
                ));
            }
            let source = self.unit_effect_source(&target)?;
            let frame =
                self.effect_frame(card_id, AbilityEntry::EntersPlace, source, None, None, None)?;
            self.position
                .waiting_entries
                .push(GenesisTrigger::Compiled(frame));
        }
        Ok(())
    }

    /// Notes the burrowed minions that see an enemy minion enter their controller's sites.
    pub(super) fn record_minion_ambush(
        &mut self,
        instance_id: &IdentityHash,
        before: &[Cell],
    ) -> Result<(), GameError> {
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .filter(|unit| unit.region == Region::Surface)
        else {
            return Ok(());
        };
        let entered: Vec<_> = Self::unit_occupied_cells(unit)
            .iter()
            .copied()
            .filter(|cell| !before.contains(cell))
            .collect();
        self.record_ambush(unit.controller, &entered)
    }

    /// Notes the same for every square an Avatar entered on its way. Its whole move is one step
    /// here, so whoever watches answers once it has arrived, before any attack.
    pub(super) fn record_avatar_entry(
        &mut self,
        seat: super::Seat,
        path: &[Location],
    ) -> Result<(), GameError> {
        if !self.rules.has_place_entry {
            return Ok(());
        }
        let entered: Vec<_> = path.iter().skip(1).map(|location| location.cell).collect();
        self.record_ambush(seat, &entered)
    }

    /// The burrowed minions of `enemy`'s opponent that watch this square.
    fn ambushers(&self, enemy: super::Seat, cell: Cell) -> impl Iterator<Item = &UnitPosition> {
        let watched = self.position.sites[cell.index()]
            .as_ref()
            .is_some_and(|site| site.controller != enemy);
        self.position.units.iter().filter(move |unit| {
            watched
                && unit.controller != enemy
                && unit.region == Region::Underground
                && self
                    .minion_facts_of(unit)
                    .at_enters_place
                    .as_ref()
                    .is_some_and(|ability| ability.who == crate::ability::EnteringWho::Enemy)
                && Self::footprints_nearby(Self::unit_occupied_cells(unit), &[cell])
                && !self.minion_abilities_lost(unit)
        })
    }

    fn record_ambush(&mut self, enemy: super::Seat, entered: &[Cell]) -> Result<(), GameError> {
        for cell in entered {
            let watching: Vec<_> = self
                .ambushers(enemy, *cell)
                .map(|unit| {
                    (
                        unit.card.card_id,
                        unit.card.instance_id.clone(),
                        unit.controller,
                    )
                })
                .collect();
            for (card_id, instance_id, seat) in watching {
                let known = self
                    .position
                    .waiting_entries
                    .iter_mut()
                    .find_map(|trigger| match trigger {
                        GenesisTrigger::Compiled(frame)
                            if frame.source.instance_id == instance_id =>
                        {
                            Some(frame)
                        }
                        _ => None,
                    });
                if let Some(frame) = known {
                    if !frame.entered_cells.contains(cell) {
                        frame.entered_cells.push(*cell);
                    }
                    continue;
                }
                let source = self.unit_effect_source(&UnitTarget::Minion { instance_id, seat })?;
                let mut frame = self.effect_frame(
                    card_id,
                    AbilityEntry::EntersPlace,
                    source,
                    None,
                    None,
                    None,
                )?;
                frame.entered_cells.push(*cell);
                self.position
                    .waiting_entries
                    .push(GenesisTrigger::Compiled(frame));
            }
        }
        Ok(())
    }

    /// Notes the carried artifacts that answer being brought up to the surface by this minion.
    pub(super) fn record_surfaced_artifacts(
        &mut self,
        instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .filter(|unit| unit.region == Region::Surface)
        else {
            return Ok(());
        };
        let mut found = Vec::new();
        for artifact in &self.position.artifacts {
            if artifact
                .bearer()
                .is_none_or(|bearer| bearer.instance_id() != instance_id)
                || !matches!(&self.rules.cards[usize::from(artifact.card.card_id.0)].facts,
                    CardFacts::Artifact(facts)
                        if matches!(facts.effect, ArtifactEffect::SurfacedSacrificeToDraw(_)))
                || !self.artifact_source_active(artifact)
            {
                continue;
            }
            found.push(EffectSource {
                instance_id: artifact.card.instance_id.clone(),
                owner: artifact.card.owner,
                controller: unit.controller,
                realm: Some(RealmReference::from_card(&artifact.card)),
                actor: None,
                region: Region::Surface,
                cells: vec![self.artifact_location(artifact)?.cell],
                damage: UnitDamageSource {
                    card: artifact.card.card_id,
                    origin: DamageOrigin::Other,
                    current_power: 0,
                    lethal: false,
                },
            });
        }
        for source in found {
            let frame = self.effect_frame(
                source.damage.card,
                AbilityEntry::EntersPlace,
                source,
                None,
                None,
                None,
            )?;
            self.position
                .waiting_entries
                .push(GenesisTrigger::Compiled(frame));
        }
        Ok(())
    }

    fn entry_auras(&self) -> impl Iterator<Item = &AuraPosition> {
        self.position.auras.iter().filter(|aura| {
            matches!(&self.rules.cards[usize::from(aura.card.card_id.0)].facts,
                CardFacts::Aura(facts) if facts.effect
                    == AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf)
        })
    }

    /// The Auras with an entry ability that cover this cell while it is a water site.
    fn auras_watching(&self, cell: Cell) -> impl Iterator<Item = &AuraPosition> {
        let water = self.is_water_site(cell);
        self.entry_auras()
            .filter(move |aura| water && aura.cells.contains(&cell))
    }

    /// Notes the Auras that see this minion enter one of their water sites, however often it
    /// enters. The Void beside a site is not that site. A large minion enters all its new squares
    /// at once, which is one entry for an Aura that covers several of them.
    fn record_aura_entries(
        &mut self,
        instance_id: &IdentityHash,
        before: &[Cell],
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        if unit.region == Region::Void {
            return Ok(());
        }
        let entered = RealmReference::from_card(&unit.card);
        let new_cells = Self::unit_occupied_cells(unit)
            .iter()
            .filter(|cell| !before.contains(cell));
        let turns_terrain = matches!(
            &self.rules.cards[usize::from(unit.card.card_id.0)].facts,
            CardFacts::Minion(facts) if super::floods::changes_own_terrain(facts))
            && !self.minion_abilities_lost(unit);
        if turns_terrain
            && self
                .entry_auras()
                .any(|aura| new_cells.clone().any(|cell| aura.cells.contains(cell)))
        {
            return Err(unresolved(
                "entering a site that is water only through the minion",
            ));
        }
        let mut sources: Vec<EffectSource> = Vec::new();
        for cell in new_cells {
            for aura in self.auras_watching(*cell) {
                let known = |id: &IdentityHash| *id == aura.card.instance_id;
                let waits = self.position.waiting_entries.iter().any(|trigger| {
                    matches!(trigger, GenesisTrigger::Compiled(frame)
                        if known(&frame.source.instance_id))
                });
                if waits {
                    return Err(unresolved("one Aura seeing two entries at once"));
                }
                if sources.iter().any(|source| known(&source.instance_id)) {
                    continue;
                }
                sources.push(EffectSource {
                    instance_id: aura.card.instance_id.clone(),
                    owner: aura.card.owner,
                    controller: aura.controller,
                    realm: Some(RealmReference::from_card(&aura.card)),
                    actor: None,
                    region: Region::Surface,
                    cells: aura.cells.clone(),
                    damage: UnitDamageSource {
                        card: aura.card.card_id,
                        origin: DamageOrigin::Other,
                        current_power: 0,
                        lethal: false,
                    },
                });
            }
        }
        for source in sources {
            let mut frame = self.effect_frame(
                source.damage.card,
                AbilityEntry::EntersPlace,
                source,
                None,
                None,
                None,
            )?;
            frame.chosen = Some(entered.clone());
            self.position
                .waiting_entries
                .push(GenesisTrigger::Compiled(frame));
        }
        Ok(())
    }

    fn watches_corners(&self, card_id: super::CardId) -> bool {
        matches!(&self.rules.cards[usize::from(card_id.0)].facts,
            CardFacts::Minion(facts) if facts.at_enters_place.as_ref().is_some_and(
                |ability| ability.who == crate::ability::EnteringWho::Itself))
    }

    /// The rules do not say whether a unit enters the square its site moves to. The site must
    /// already stand there, because an Aura asks whether it is water.
    pub(super) fn refuse_carried_entry(
        &self,
        carried: &[IdentityHash],
        cell: Cell,
    ) -> Result<(), GameError> {
        let watched = !carried.is_empty() && self.auras_watching(cell).next().is_some()
            || cell.is_realm_corner()
                && self.position.units.iter().any(|unit| {
                    carried.contains(&unit.card.instance_id)
                        && self.watches_corners(unit.card.card_id)
                });
        if watched {
            return Err(unresolved("entering a place along with a moving site"));
        }
        Ok(())
    }

    /// A move of several steps that is stored without its way cannot say which place it passed.
    /// One that also fits in a single step counts as that step.
    pub(super) fn refuse_unseen_entry(
        &self,
        target: &UnitTarget,
        from: Location,
        to: Location,
    ) -> Result<(), GameError> {
        let UnitTarget::Minion { instance_id, .. } = target else {
            return Ok(());
        };
        let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
        else {
            return Ok(());
        };
        let corners = self.watches_corners(unit.card.card_id);
        let mover = unit.controller;
        if !self.rules.has_place_entry || from == to {
            return Ok(());
        }
        let leaves = self.leaving_damage(unit).is_some();
        let steps = self.card_effect_step_destinations(target, from)?;
        if steps.contains(&to) {
            return Ok(());
        }
        let reference = RealmReference::from_card(&unit.card);
        let used = |cell: Cell| {
            self.position
                .place_entries
                .iter()
                .any(|entry| entry.triggered && entry.unit == reference && entry.cell == cell)
        };
        // A step reaches the same squares in both directions, except for one-way walkers, whose
        // corners are refused a little too often.
        let joined = crate::board::JoinedEdges {
            top_bottom: true,
            sides: true,
        };
        let passes = steps.iter().any(|middle| {
            (corners && middle.cell.is_realm_corner() && !used(middle.cell)
                || self.ambushers(mover, middle.cell).next().is_some()
                || self.auras_watching(middle.cell).next().is_some())
                && middle.cell != from.cell
                && middle.cell != to.cell
                && middle
                    .cell
                    .bordering(joined)
                    .chain(middle.cell.diagonals(joined))
                    .any(|cell| cell == to.cell)
        });
        let watching = corners || self.entry_auras().next().is_some();
        if passes || leaves || watching && unit.is_large() {
            return Err(unresolved("a watched place on an unrecorded way"));
        }
        Ok(())
    }

    /// Fights and strikes that directly follow a move leave no moment for its triggers yet.
    pub(super) fn refuse_waiting_entries(&self) -> Result<(), GameError> {
        if self.position.waiting_entries.is_empty() && !self.fire_trail_waits() {
            Ok(())
        } else {
            Err(unresolved(
                "an entry trigger before the strikes of the same move",
            ))
        }
    }

    /// What a minion that damages the sites it leaves does there, asked before it moves.
    pub(super) fn leaving_damage(&self, unit: &UnitPosition) -> Option<u8> {
        match &self.rules.cards[usize::from(unit.card.card_id.0)].facts {
            CardFacts::Minion(facts) => facts
                .at_leaves_site_damage_each_unit_there
                .filter(|_| unit.region != Region::Void && !self.minion_abilities_lost(unit)),
            _ => None,
        }
    }

    /// Notes the trigger of a minion that moved off sites. Going below a site isn't leaving it.
    pub(super) fn record_left_sites(
        &mut self,
        instance_id: &IdentityHash,
        before: &[Cell],
    ) -> Result<(), GameError> {
        let unit = self
            .position
            .units
            .iter()
            .find(|unit| unit.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        let cells: Vec<_> = before
            .iter()
            .copied()
            .filter(|cell| {
                !Self::unit_occupied_cells(unit).contains(cell)
                    && self.surface_location_exists(*cell)
            })
            .collect();
        if cells.is_empty() {
            return Ok(());
        }
        let card_id = unit.card.card_id;
        let source = self.unit_effect_source(&UnitTarget::Minion {
            instance_id: instance_id.clone(),
            seat: unit.controller,
        })?;
        self.position
            .waiting_entries
            .push(GenesisTrigger::LeftSite {
                card_id,
                source,
                cells,
            });
        Ok(())
    }

    /// Damages every unit at the sites left, on every layer. Nothing happens once the minion has
    /// left the realm.
    pub(super) fn resolve_left_site(
        &mut self,
        source: &EffectSource,
        cells: &[Cell],
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let reference = source.realm.as_ref().ok_or(GameError::IllegalAction)?;
        if !self.realm_reference_exists(reference) {
            return Ok(());
        }
        let CardFacts::Minion(facts) = &self.rules.cards[usize::from(source.damage.card.0)].facts
        else {
            return Err(GameError::IllegalAction);
        };
        let amount = facts
            .at_leaves_site_damage_each_unit_there
            .ok_or(GameError::IllegalAction)?;
        let mut targets = Vec::new();
        for cell in cells {
            for region in [Region::Surface, Region::Underground, Region::Underwater] {
                for target in self.units_at_location(Location {
                    cell: *cell,
                    region,
                }) {
                    if !targets.contains(&target) {
                        targets.push(target);
                    }
                }
            }
        }
        if targets.is_empty() {
            return Ok(());
        }
        let casualties = self.apply_area_damage(
            targets,
            amount.into(),
            source.damage,
            ("leaves-site-damage-allocated", &source.instance_id),
            outcomes,
        )?;
        let casualties =
            self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
            self.begin_minion_deaths(
                &casualties.minions,
                &casualties.avatars,
                self.position.phase,
                self.position.decision_seat,
                outcomes,
            )?;
        }
        Ok(())
    }

    /// Lets the triggers of the last step go. Returns whether something waits now.
    pub(super) fn begin_waiting_entries(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        if self.position.waiting_entries.is_empty() || self.resolution_is_paused() {
            return Ok(self.resolution_is_paused());
        }
        // The batch takes everything that waits.
        self.begin_genesis_triggers(Vec::new(), outcomes)?;
        Ok(self.resolution_is_paused())
    }

    pub(super) fn resolution_is_paused(&self) -> bool {
        self.position.pending_damage_order.is_some()
            || self.position.pending_deathrites.is_some()
            || self.position.pending_trigger_order.is_some()
            || self.position.pending_ability_choice.is_some()
    }

    /// Whether a program lets entry triggers go before its next operation. Equipment is part of
    /// arriving, and a Deathrite finishes with its whole death chain first.
    pub(super) fn entries_wait_for(&self, frame: &EffectFrame) -> bool {
        !self.position.waiting_entries.is_empty()
            && frame.entry != AbilityEntry::Entry
            && !self.owns_resolving_deathrite(frame)
    }
}
