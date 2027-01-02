//! Engine-issued ordinary choices during an effect's resolution.

use super::ability::{SpatialRelation, UnitChoiceSpec};
use super::effect::{EffectSource, RealmReference, ResolvedTokenLocation};
use super::{
    AbilityEntry, ActionDescriptor, EffectFrame, EngineRandomDraw, Game, GameError, IdentityHash,
    IssuedAction, OutcomeLog, Phase, ResolutionContinuation, Seat, UnitQuery, UnitTarget, Value,
    json,
};
use super::{Location, Region};
use crate::action::DeckZone;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PendingAbilityChoice {
    pub(super) frame: Box<EffectFrame>,
    pub(super) spec: AbilityChoiceSpec,
    pub(super) continuation: Option<ResolutionContinuation>,
    /// The choice that was already open when a Deathrite inside its settlement needed one.
    pub(super) interrupted: Option<Box<PendingAbilityChoice>>,
    pub(super) return_phase: Phase,
    pub(super) return_decision_seat: Seat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum AbilityChoiceSpec {
    Unit(UnitChoiceSpec),
    Location(SpatialRelation),
    Site(crate::ability::ChoiceSiteArea),
    TokenLocation(RealmReference),
    SiteTokenLocation,
    /// Where the next pulled unit ends up, when more than one place is possible.
    PullLanding,
    /// The corner of a two-by-two area, then the site for each of its squares.
    Rearrange,
    /// Another site snow starts from, or no more of them.
    SnowStart,
    /// Where a row or column opens, then the way its sites go.
    RiftPlace,
    /// Where the chosen unit is pushed.
    PushLanding,
    EmergePlace,
    /// One card outside the realm, or none.
    Card,
    /// Where the chosen card enters.
    CardPlace(crate::ability::ChosenCardPlace),
    /// Where the target's own step leads, when there is more than one way.
    StepLanding(super::effect::StepRule),
    DrawCard,
    /// How many of several cards come from each deck.
    DrawSplit(u8),
    /// Whether only the left and the right are offered.
    Direction(bool),
    ProjectileHit,
    May,
    TeleportPlace,
    /// Where the source teleports to.
    TeleportSource(crate::ability::SourceSitesRelation),
    /// Draw a site, or play one from hand.
    DrawOrPlaySite,
}

impl Game {
    /// Whether the interrupted action itself still owes a choice, rather than a Deathrite
    /// that its deaths triggered.
    pub(super) fn action_owes_ability_choice(&self) -> bool {
        self.position
            .pending_ability_choice
            .as_ref()
            .is_some_and(|pending| {
                pending.frame.entry != AbilityEntry::Deathrite || pending.interrupted.is_some()
            })
    }

    pub(super) fn ability_unit_choices(
        &self,
        source: &EffectSource,
        spec: UnitChoiceSpec,
    ) -> Vec<UnitTarget> {
        let mut units = self.selected_units(
            UnitQuery {
                region: (spec.relation != SpatialRelation::Anywhere).then_some(source.region),
                cells: Some(&source.cells),
                kind: spec.kind,
                controller: spec.allied_only.then_some(source.controller),
                exclude: source
                    .realm
                    .as_ref()
                    .filter(|reference| {
                        spec.exclude_source && self.realm_reference_exists(reference)
                    })
                    .map(super::effect::RealmReference::instance_id),
            },
            spec.relation,
            None,
        );
        if spec.or_disabled_enemy {
            units.extend(
                self.selected_units(
                    UnitQuery {
                        region: (spec.relation != SpatialRelation::Anywhere)
                            .then_some(source.region),
                        cells: Some(&source.cells),
                        kind: Some(crate::ability::UnitKind::Minion),
                        controller: Some(super::other_seat(source.controller)),
                        exclude: None,
                    },
                    spec.relation,
                    None,
                )
                .into_iter()
                .filter(|unit| self.is_disabled_minion(unit.instance_id())),
            );
        }
        units.retain(|unit| {
            self.target_subtype_matches(unit.instance_id(), spec.subtype)
                && (!spec.ordinary
                    || self.position.units.iter().any(|minion| {
                        minion.card.instance_id == *unit.instance_id()
                            && self.minion_facts_of(minion).ordinary
                    }))
        });
        units
    }

    /// The units an open or coming choice of this program offers.
    pub(super) fn frame_unit_choices(
        &self,
        frame: &EffectFrame,
        spec: UnitChoiceSpec,
    ) -> Vec<UnitTarget> {
        let mut units = self.reached_unit_choices(frame, spec);
        if spec.targets {
            units.retain(|unit| {
                !self.minion_shuns(frame.card_id, unit.instance_id())
                    && (unit.seat() == frame.source.controller
                        || !self.position.units.iter().any(|minion| {
                            minion.card.instance_id == *unit.instance_id()
                                && self.minion_has_active_stealth(minion)
                        }))
            });
        }
        units
    }

    fn reached_unit_choices(&self, frame: &EffectFrame, spec: UnitChoiceSpec) -> Vec<UnitTarget> {
        if spec.from == crate::ability::ChoiceAnchor::Source {
            let mut units = self.ability_unit_choices(&frame.source, spec);
            if let Some(wanted) = spec.only {
                units.retain(|unit| self.unit_has_trait(frame, unit, wanted));
            }
            return units;
        }
        let Some(Location { cell, region }) = self.live_target_location(frame) else {
            return Vec::new();
        };
        let mut source = frame.source.clone();
        (source.region, source.cells) = (region, vec![cell]);
        self.ability_unit_choices(&source, spec)
    }

    fn is_enemy_minion(&self, frame: &EffectFrame, unit: &UnitTarget) -> bool {
        matches!(unit, UnitTarget::Minion { seat, .. } if *seat != frame.source.controller)
    }

    fn beside_held(&self, frame: &EffectFrame, unit: &UnitTarget) -> bool {
        frame.held_unit.as_ref().is_some_and(|held| {
            held.instance_id() != unit.instance_id()
                && self.realm_reference_exists(held)
                && self.referenced_geometry(held).is_ok_and(|(region, cells)| {
                    self.unit_target_region(unit).is_ok_and(|own| own == region)
                        && self
                            .unit_target_occupied_cells(unit)
                            .is_ok_and(|own| own.iter().any(|cell| cells.contains(cell)))
                })
        })
    }

    pub(super) fn unit_has_trait(
        &self,
        frame: &EffectFrame,
        unit: &UnitTarget,
        wanted: crate::ability::UnitTrait,
    ) -> bool {
        use crate::ability::{UnitSet, UnitTrait};
        let power = |unit: &UnitTarget| match unit {
            UnitTarget::Avatar { seat, .. } => Some(u16::from(self.avatar_entry_power(*seat))),
            UnitTarget::Minion { instance_id, .. } => self.minion_power_now(instance_id).ok(),
        };
        let other = |set| {
            let (id, kind, seat) = self.effect_recipients(frame, set).ok()?.pop()?;
            power(&super::effect::ops::unit_target(id, kind, seat))
        };
        match wanted {
            UnitTrait::WeakerThanSource => power(unit)
                .zip(other(UnitSet::Source))
                .is_some_and(|(own, source)| own < source),
            UnitTrait::StrongerThanTarget => power(unit)
                .zip(other(UnitSet::Target))
                .is_some_and(|(own, target)| own > target),
            UnitTrait::Wounded => {
                self.position.units.iter().any(|minion| {
                    minion.card.instance_id == *unit.instance_id() && minion.damage > 0
                })
            }
            UnitTrait::Enemy => self.is_enemy_minion(frame, unit),
            UnitTrait::Evil => self.position.units.iter().any(|minion| {
                minion.card.instance_id == *unit.instance_id() && self.minion_is_evil(minion)
            }),
            UnitTrait::BesideHeld => self.beside_held(frame, unit),
            UnitTrait::AtShot => frame.shot.is_some_and(|shot| {
                self.unit_target_region(unit)
                    .is_ok_and(|own| own == shot.region)
                    && self
                        .unit_target_occupied_cells(unit)
                        .is_ok_and(|own| own.contains(&shot.origin))
            }),
            UnitTrait::EnemyBesideHeld => {
                self.is_enemy_minion(frame, unit) && self.beside_held(frame, unit)
            }
            UnitTrait::Elsewhere => self.unit_target_location(unit).is_ok_and(|place| {
                place.region != frame.source.region
                    || !self.unit_target_occupied_cells(unit).is_ok_and(|cells| {
                        cells.iter().any(|cell| frame.source.cells.contains(cell))
                    })
            }),
        }
    }

    pub(super) fn begin_ability_unit_choice(
        &mut self,
        mut frame: EffectFrame,
        spec: UnitChoiceSpec,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if spec.is_at_source() {
            (frame.source.region, frame.source.cells) = self.effect_anchor(&frame.source)?;
        }
        self.select_effect_unit(&mut frame, None)?;
        if self.frame_unit_choices(&frame, spec).is_empty() {
            return self.run_effect_frame(frame, outcomes);
        }
        let controller = frame.source.controller;
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec: AbilityChoiceSpec::Unit(spec),
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
        Ok(())
    }

    fn ability_location_choices(
        &self,
        frame: &EffectFrame,
        spec: &AbilityChoiceSpec,
    ) -> Result<Vec<Location>, GameError> {
        Ok(match spec {
            AbilityChoiceSpec::Location(SpatialRelation::Anywhere) => [
                Region::Surface,
                Region::Underground,
                Region::Underwater,
                Region::Void,
            ]
            .into_iter()
            .flat_map(|region| self.selected_locations(region, &[], SpatialRelation::Anywhere))
            .collect(),
            AbilityChoiceSpec::Location(relation) => {
                self.selected_locations(frame.source.region, &frame.source.cells, *relation)
            }
            AbilityChoiceSpec::SiteTokenLocation => self.site_token_location_choices(frame)?,
            AbilityChoiceSpec::TeleportPlace => self.teleport_choices(frame)?,
            AbilityChoiceSpec::TeleportSource(to) => self.source_teleport_places(frame, *to)?,
            AbilityChoiceSpec::PullLanding => self.pull_landing_choices(frame)?,
            AbilityChoiceSpec::PushLanding => self.push_landings(frame)?,
            AbilityChoiceSpec::SnowStart => self.snow_choices(frame),
            AbilityChoiceSpec::RiftPlace => self.rift_choices(frame.rift),
            AbilityChoiceSpec::EmergePlace => self.emerging_places(frame)?,
            AbilityChoiceSpec::CardPlace(at) => self.chosen_card_places(frame, *at)?,
            AbilityChoiceSpec::Rearrange => self.rearrangement_choices(frame),
            AbilityChoiceSpec::StepLanding(rule) => self.step_destinations(frame, *rule)?,
            AbilityChoiceSpec::Site(area) => self
                .choice_sites(&frame.source, *area)?
                .into_iter()
                .filter(|cell| {
                    *area != crate::ability::ChoiceSiteArea::OtherThanTarget
                        || frame
                            .location
                            .as_ref()
                            .is_none_or(|target| target.location.cell != *cell)
                })
                .map(|cell| Location {
                    cell,
                    region: Region::Surface,
                })
                .collect(),
            AbilityChoiceSpec::TokenLocation(reference) => {
                if !self.realm_reference_exists(reference) {
                    return Ok(Vec::new());
                }
                let (region, cells) = self.referenced_geometry(reference)?;
                cells
                    .into_iter()
                    .filter(|cell| self.location_exists_in_region(*cell, region))
                    .map(|cell| Location { cell, region })
                    .collect()
            }
            _ => Vec::new(),
        })
    }

    pub(super) fn begin_ability_location_choice(
        &mut self,
        mut frame: EffectFrame,
        spec: AbilityChoiceSpec,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        match spec {
            AbilityChoiceSpec::Location(relation) => {
                frame.chosen_location = None;
                if relation != SpatialRelation::Anywhere {
                    (frame.source.region, frame.source.cells) =
                        self.effect_anchor(&frame.source)?;
                }
            }
            AbilityChoiceSpec::TokenLocation(_) => {
                frame.token_location = Some(ResolvedTokenLocation { location: None });
            }
            AbilityChoiceSpec::Site(_) => frame.chosen_site = None,
            AbilityChoiceSpec::SiteTokenLocation
            | AbilityChoiceSpec::TeleportPlace
            | AbilityChoiceSpec::TeleportSource(_)
            | AbilityChoiceSpec::PullLanding
            | AbilityChoiceSpec::PushLanding
            | AbilityChoiceSpec::SnowStart
            | AbilityChoiceSpec::RiftPlace
            | AbilityChoiceSpec::EmergePlace
            | AbilityChoiceSpec::CardPlace(_)
            | AbilityChoiceSpec::Rearrange
            | AbilityChoiceSpec::StepLanding(_) => {}
            _ => return Err(GameError::IllegalAction),
        }
        if self.ability_location_choices(&frame, &spec)?.is_empty() {
            if spec == AbilityChoiceSpec::SiteTokenLocation {
                self.resume_site_token_placement(&mut frame, None)?;
            }
            return self.run_effect_frame(frame, outcomes);
        }
        let controller = frame.source.controller;
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
        Ok(())
    }

    pub(super) fn apply_ability_location_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        location: Location,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_ability_choice else {
            return self.apply_genesis_location_choice(
                seat,
                source,
                location,
                outcomes,
                random_draws,
            );
        };
        if self.position.phase != Phase::AbilityChoice
            || seat != pending.frame.source.controller
            || source != &pending.frame.source.instance_id
            || !self
                .ability_location_choices(&pending.frame, &pending.spec)?
                .contains(&location)
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending location choice");
        match pending.spec {
            AbilityChoiceSpec::Location(_) => pending.frame.chosen_location = Some(location),
            AbilityChoiceSpec::Site(_) => {
                pending.frame.chosen_site = self.capture_site_destination(location.cell)?;
            }
            AbilityChoiceSpec::SiteTokenLocation => {
                self.resume_site_token_placement(&mut pending.frame, Some(location))?;
            }
            AbilityChoiceSpec::TeleportPlace => {
                self.answer_teleport_choice(&mut pending.frame, location, outcomes)?;
            }
            AbilityChoiceSpec::TeleportSource(_) => {
                self.answer_source_teleport(&mut pending.frame, location, outcomes)?;
            }
            AbilityChoiceSpec::PullLanding => Self::decide_pull(&mut pending.frame, location.cell)?,
            AbilityChoiceSpec::Rearrange => {
                self.answer_rearrangement(&mut pending.frame, location.cell)?;
            }
            AbilityChoiceSpec::RiftPlace => Self::answer_rift(&mut pending.frame, location.cell),
            AbilityChoiceSpec::SnowStart => {
                Self::answer_snow(&mut pending.frame, Some(location.cell));
            }
            AbilityChoiceSpec::EmergePlace => {
                self.emerge_at(&mut pending.frame, location, outcomes)?;
            }
            AbilityChoiceSpec::CardPlace(_) => pending.frame.chosen_card_place = Some(location),
            AbilityChoiceSpec::PushLanding => {
                self.answer_push(&mut pending.frame, location, outcomes)?;
            }
            AbilityChoiceSpec::StepLanding(rule) => {
                self.answer_step(&mut pending.frame, rule, location, outcomes)?;
            }
            AbilityChoiceSpec::TokenLocation(_) => {
                pending.frame.token_location = Some(ResolvedTokenLocation {
                    location: Some(location),
                });
            }
            _ => return Err(GameError::IllegalAction),
        }
        outcomes.push(
            "ability-location-choice-committed",
            || json!({"seat": seat, "sourceInstanceId": source, "location": location}),
        );
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn can_draw_or_play_site(&self, seat: Seat) -> Result<bool, GameError> {
        if !self.position.players[super::seat_index(seat)]
            .atlas
            .is_empty()
        {
            return Ok(true);
        }
        let mut plays = Vec::new();
        self.append_play_site_actions(&mut plays, seat, None)?;
        Ok(!plays.is_empty())
    }

    pub(super) fn begin_draw_or_play_site(&mut self, frame: EffectFrame) {
        let controller = frame.source.controller;
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec: AbilityChoiceSpec::DrawOrPlaySite,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
    }

    pub(super) fn begin_ability_draw_choice(&mut self, frame: EffectFrame, count: u8) {
        let controller = frame.source.controller;
        let spec = if count > 1 && !frame.has_draw_split() {
            AbilityChoiceSpec::DrawSplit(count)
        } else {
            AbilityChoiceSpec::DrawCard
        };
        self.position.pending_ability_choice = Some(Box::new(PendingAbilityChoice {
            frame: Box::new(frame),
            spec,
            continuation: None,
            interrupted: self.position.pending_ability_choice.take(),
            return_phase: self.position.phase,
            return_decision_seat: self.position.decision_seat,
        }));
        self.position.phase = Phase::AbilityChoice;
        self.position.decision_seat = controller;
    }

    pub(super) fn append_ability_choice_actions(
        &self,
        actions: &mut Vec<IssuedAction>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_ability_choice else {
            return self.append_trigger_order_actions(actions);
        };
        match &pending.spec {
            AbilityChoiceSpec::Unit(spec) => {
                for target in self.frame_unit_choices(&pending.frame, *spec) {
                    self.push_ability_choice(
                        actions,
                        &pending.frame.source.instance_id,
                        Some(target),
                    );
                }
                if spec.optional {
                    self.push_ability_choice(actions, &pending.frame.source.instance_id, None);
                }
            }
            AbilityChoiceSpec::DrawOrPlaySite => {
                let seat = pending.frame.source.controller;
                if !self.position.players[super::seat_index(seat)]
                    .atlas
                    .is_empty()
                {
                    self.push_ability_draw_choice(
                        actions,
                        &pending.frame.source.instance_id,
                        DeckZone::Atlas,
                    );
                }
                self.append_play_site_actions(actions, seat, None)?;
            }
            AbilityChoiceSpec::Direction(sideways) => {
                self.append_projectile_direction_actions(actions, &pending.frame, *sideways);
            }
            AbilityChoiceSpec::ProjectileHit => {
                for target in self.projectile_hit_choices(&pending.frame)? {
                    self.push_ability_choice(
                        actions,
                        &pending.frame.source.instance_id,
                        Some(target),
                    );
                }
                if Self::projectile_damage_may_be_declined(&pending.frame) {
                    self.push_ability_choice(actions, &pending.frame.source.instance_id, None);
                }
            }
            AbilityChoiceSpec::Location(_)
            | AbilityChoiceSpec::Site(_)
            | AbilityChoiceSpec::TokenLocation(_)
            | AbilityChoiceSpec::TeleportPlace
            | AbilityChoiceSpec::TeleportSource(_)
            | AbilityChoiceSpec::PullLanding
            | AbilityChoiceSpec::PushLanding
            | AbilityChoiceSpec::SnowStart
            | AbilityChoiceSpec::RiftPlace
            | AbilityChoiceSpec::EmergePlace
            | AbilityChoiceSpec::CardPlace(_)
            | AbilityChoiceSpec::Rearrange
            | AbilityChoiceSpec::StepLanding(_)
            | AbilityChoiceSpec::SiteTokenLocation => {
                for location in self.ability_location_choices(&pending.frame, &pending.spec)? {
                    self.push_ability_location_choice(
                        actions,
                        &pending.frame.source.instance_id,
                        location,
                    );
                }
                if pending.spec == AbilityChoiceSpec::SnowStart {
                    self.append_may_actions(actions, &pending.frame, false);
                }
            }
            AbilityChoiceSpec::May => self.append_may_actions(actions, &pending.frame, true),
            AbilityChoiceSpec::Card => self.append_card_choice_actions(actions, &pending.frame)?,
            AbilityChoiceSpec::DrawSplit(count) => {
                self.append_draw_split_actions(actions, &pending.frame, *count);
            }
            AbilityChoiceSpec::DrawCard => {
                for zone in [DeckZone::Atlas, DeckZone::Spellbook] {
                    self.push_ability_draw_choice(actions, &pending.frame.source.instance_id, zone);
                }
            }
        }
        Ok(())
    }

    pub(super) fn push_ability_location_choice(
        &self,
        actions: &mut Vec<IssuedAction>,
        source: &IdentityHash,
        location: Location,
    ) {
        let descriptor = ActionDescriptor::ChooseAbilityLocation {
            source_instance_id: source.clone(),
            location,
        };
        let label = descriptor
            .state_independent_label()
            .expect("location choice label");
        self.push_action(actions, descriptor, label);
    }

    pub(super) fn push_ability_choice(
        &self,
        actions: &mut Vec<IssuedAction>,
        source: &IdentityHash,
        target: Option<UnitTarget>,
    ) {
        let descriptor = ActionDescriptor::ChooseAbility {
            source_instance_id: source.clone(),
            target,
        };
        let label = descriptor
            .state_independent_label()
            .expect("ability choice label");
        self.push_action(actions, descriptor, label);
    }

    pub(super) fn apply_ability_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        target: Option<&UnitTarget>,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_ability_choice else {
            return self.apply_genesis_target_choice(seat, source, target, outcomes);
        };
        let offered = match (&pending.spec, target) {
            (AbilityChoiceSpec::Unit(spec), None) => spec.optional,
            (AbilityChoiceSpec::Unit(spec), Some(target)) => self
                .frame_unit_choices(&pending.frame, *spec)
                .contains(target),
            (AbilityChoiceSpec::ProjectileHit, Some(target)) => self
                .projectile_hit_choices(&pending.frame)?
                .contains(target),
            (AbilityChoiceSpec::ProjectileHit, None) => {
                Self::projectile_damage_may_be_declined(&pending.frame)
            }
            _ => false,
        };
        if self.position.phase != Phase::AbilityChoice
            || seat != pending.frame.source.controller
            || source != &pending.frame.source.instance_id
            || !offered
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending choice");
        match (&pending.spec, target) {
            (AbilityChoiceSpec::ProjectileHit, target) => {
                self.answer_projectile_choice(&mut pending.frame, target)?;
            }
            _ => self.select_effect_unit(&mut pending.frame, target)?,
        }
        Self::emit_ability_choice(seat, source, target, outcomes);
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn push_ability_draw_choice(
        &self,
        actions: &mut Vec<IssuedAction>,
        source: &IdentityHash,
        zone: DeckZone,
    ) {
        let descriptor = ActionDescriptor::ChooseAbilityDraw {
            source_instance_id: source.clone(),
            zone,
        };
        let label = descriptor
            .state_independent_label()
            .expect("ability draw choice label");
        self.push_action(actions, descriptor, label);
    }

    pub(super) fn apply_ability_draw_choice_action(
        &mut self,
        seat: Seat,
        source: &IdentityHash,
        zone: DeckZone,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        let Some(pending) = &self.position.pending_ability_choice else {
            return Err(GameError::IllegalAction);
        };
        if self.position.phase != Phase::AbilityChoice
            || seat != pending.frame.source.controller
            || source != &pending.frame.source.instance_id
            || !(pending.spec == AbilityChoiceSpec::DrawCard
                || pending.spec == AbilityChoiceSpec::DrawOrPlaySite
                    && zone == DeckZone::Atlas
                    && !self.position.players[super::seat_index(seat)]
                        .atlas
                        .is_empty())
        {
            return Err(GameError::IllegalAction);
        }
        let mut pending = self
            .position
            .pending_ability_choice
            .take()
            .expect("pending draw choice");
        if pending.spec == AbilityChoiceSpec::DrawCard {
            pending.frame.take_from_draw_split(zone)?;
        }
        outcomes.push(
            "ability-draw-choice-committed",
            || json!({"seat": seat, "sourceInstanceId": source, "zone": zone}),
        );
        self.apply_genesis_draws(seat, source, zone, 1, outcomes);
        self.record_deathrite_deck_loss(&pending.frame)?;
        self.resume_ability_choice(*pending, outcomes, random_draws)?;
        self.position.state_version += 1;
        Ok(())
    }

    pub(super) fn resume_ability_choice(
        &mut self,
        pending: PendingAbilityChoice,
        outcomes: &mut OutcomeLog<'_>,
        random_draws: Option<&mut Vec<EngineRandomDraw>>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_none() {
            self.position.phase = pending.return_phase;
            self.position.decision_seat = pending.return_decision_seat;
        }
        self.position.pending_ability_choice = pending.interrupted;
        if pending.frame.entry == AbilityEntry::Deathrite {
            // Later work waits on the death chain, never on the choice inside it.
            if pending.continuation.is_some() {
                return Err(GameError::IllegalAction);
            }
            return self.resume_deathrite_program(*pending.frame, outcomes, random_draws);
        }
        let mut steps = vec![ResolutionContinuation::Effect(pending.frame)];
        steps.extend(pending.continuation);
        self.continue_resolution_with_draws(
            ResolutionContinuation::Sequence(steps),
            outcomes,
            random_draws,
        )
    }

    /// Ends the ability that played a site, and then resolves what the site does on its own.
    pub(super) fn resume_with_played_site(
        &mut self,
        pending: PendingAbilityChoice,
        site: super::SiteGenesisContinuation,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        self.position.phase = pending.return_phase;
        self.position.decision_seat = pending.return_decision_seat;
        self.position.pending_ability_choice = pending.interrupted;
        let mut steps = vec![
            ResolutionContinuation::Effect(pending.frame),
            ResolutionContinuation::SiteGenesis(site),
        ];
        steps.extend(pending.continuation);
        self.continue_resolution(ResolutionContinuation::Sequence(steps), outcomes)
    }

    /// Settlement may remove every eligible unit while an interrupted choice is pending.
    pub(super) fn resume_empty_ability_choice(
        &mut self,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        if self.position.terminal.is_some()
            || self.position.pending_deathrites.is_some()
            || self.position.pending_trigger_order.is_some()
        {
            return Ok(());
        }
        let Some(pending) = &self.position.pending_ability_choice else {
            return Ok(());
        };
        let empty = match &pending.spec {
            AbilityChoiceSpec::Unit(spec) => {
                self.frame_unit_choices(&pending.frame, *spec).is_empty()
            }
            AbilityChoiceSpec::Location(_)
            | AbilityChoiceSpec::Site(_)
            | AbilityChoiceSpec::TokenLocation(_)
            | AbilityChoiceSpec::TeleportPlace
            | AbilityChoiceSpec::TeleportSource(_)
            | AbilityChoiceSpec::PullLanding
            | AbilityChoiceSpec::PushLanding
            | AbilityChoiceSpec::SnowStart
            | AbilityChoiceSpec::RiftPlace
            | AbilityChoiceSpec::EmergePlace
            | AbilityChoiceSpec::CardPlace(_)
            | AbilityChoiceSpec::Rearrange
            | AbilityChoiceSpec::StepLanding(_)
            | AbilityChoiceSpec::SiteTokenLocation => self
                .ability_location_choices(&pending.frame, &pending.spec)?
                .is_empty(),
            AbilityChoiceSpec::ProjectileHit => {
                self.projectile_hit_choices(&pending.frame)?.is_empty()
            }
            AbilityChoiceSpec::May => !self.may_has_effect(&pending.frame)?,
            AbilityChoiceSpec::Card => self.card_choice_is_empty(&pending.frame)?,
            AbilityChoiceSpec::DrawOrPlaySite => {
                !self.can_draw_or_play_site(pending.frame.source.controller)?
            }
            AbilityChoiceSpec::DrawCard
            | AbilityChoiceSpec::DrawSplit(_)
            | AbilityChoiceSpec::Direction(_) => false,
        };
        if empty {
            let mut pending = self
                .position
                .pending_ability_choice
                .take()
                .expect("empty choice");
            match pending.spec {
                AbilityChoiceSpec::Unit(_) => self.select_effect_unit(&mut pending.frame, None)?,
                AbilityChoiceSpec::Location(_) => pending.frame.chosen_location = None,
                AbilityChoiceSpec::Site(_) => pending.frame.chosen_site = None,
                AbilityChoiceSpec::SiteTokenLocation => {
                    self.resume_site_token_placement(&mut pending.frame, None)?;
                }
                AbilityChoiceSpec::TokenLocation(_) => {
                    pending.frame.token_location = Some(ResolvedTokenLocation { location: None });
                }
                AbilityChoiceSpec::ProjectileHit => Self::reopen_projectile(&mut pending.frame),
                AbilityChoiceSpec::May => self.decline_may(&mut pending.frame)?,
                // A pulled unit always has a place to be, even if only its own.
                AbilityChoiceSpec::PullLanding => return Err(GameError::IllegalAction),
                AbilityChoiceSpec::DrawCard
                | AbilityChoiceSpec::DrawSplit(_)
                | AbilityChoiceSpec::Direction(_)
                | AbilityChoiceSpec::DrawOrPlaySite
                | AbilityChoiceSpec::Card
                | AbilityChoiceSpec::TeleportPlace
                | AbilityChoiceSpec::TeleportSource(_)
                | AbilityChoiceSpec::PushLanding
                | AbilityChoiceSpec::SnowStart
                | AbilityChoiceSpec::RiftPlace
                | AbilityChoiceSpec::EmergePlace
                | AbilityChoiceSpec::CardPlace(_)
                | AbilityChoiceSpec::Rearrange
                | AbilityChoiceSpec::StepLanding(_) => {}
            }
            self.resume_ability_choice(*pending, outcomes, None)?;
        }
        Ok(())
    }

    pub(super) fn emit_ability_choice(
        seat: Seat,
        source: &IdentityHash,
        target: Option<&UnitTarget>,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        outcomes.push(
            "ability-choice-committed",
            || json!({"seat": seat, "sourceInstanceId": source, "target": target}),
        );
    }

    pub(super) fn ability_choice_value(&self, pending: &PendingAbilityChoice) -> Value {
        // The immutable program and cursor identify the selector; do not duplicate its facts.
        let mut value = json!({"frame": self.effect_frame_value(&pending.frame),
            "choice": match &pending.spec {
                AbilityChoiceSpec::Unit(_) => "unit",
                AbilityChoiceSpec::DrawCard => "draw-card",
                AbilityChoiceSpec::DrawSplit(_) => "draw-split",
                AbilityChoiceSpec::Direction(false) => "direction",
                AbilityChoiceSpec::Direction(true) => "sideways-direction",
                AbilityChoiceSpec::ProjectileHit => "projectile-hit",
                AbilityChoiceSpec::Location(_) => "location",
                AbilityChoiceSpec::Site(_) => "site",
                AbilityChoiceSpec::TokenLocation(_) => "token-location",
                AbilityChoiceSpec::SiteTokenLocation => "site-token-location",
                AbilityChoiceSpec::May => "may",
                AbilityChoiceSpec::DrawOrPlaySite => "draw-or-play-site",
                AbilityChoiceSpec::TeleportPlace => "teleport-place",
                AbilityChoiceSpec::TeleportSource(_) => "teleport-source",
                AbilityChoiceSpec::PullLanding => "pull-landing",
                AbilityChoiceSpec::PushLanding => "push-landing",
                AbilityChoiceSpec::SnowStart => "snow-start",
                AbilityChoiceSpec::RiftPlace => "rift-place",
                AbilityChoiceSpec::EmergePlace => "emerge-place",
                AbilityChoiceSpec::Card => "card",
                AbilityChoiceSpec::CardPlace(_) => "card-place",
                AbilityChoiceSpec::Rearrange => "rearrange",
                AbilityChoiceSpec::StepLanding(_) => "step-landing",
            },
            "locationReference": match &pending.spec { AbilityChoiceSpec::TokenLocation(reference) => Some(reference.value()), _ => None },
            "returnPhase": pending.return_phase.as_str(),
            "returnDecisionSeat": pending.return_decision_seat,
            "continuation": pending.continuation.as_ref().map(|tail| self.resolution_continuation_value(tail))});
        if let Some(interrupted) = &pending.interrupted {
            value["interrupted"] = self.ability_choice_value(interrupted);
        }
        value
    }
}
