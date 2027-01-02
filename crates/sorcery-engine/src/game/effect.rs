//! Shared execution of admitted composed abilities, suspended by the existing death driver.

use super::ability::{AbilityProgram, Effect, SelectionSpec, UnitSet};
use super::{
    CardFacts, CardId, CardInstance, Cell, DeferredMagicResolved, Game, GameError, IdentityHash,
    Location, OutcomeLog, ProgramStep, Region, ResolutionContinuation, Seat, UnitDamageSource,
    UnitKind, UnitQuery, UnitTarget, Value, json, seat_index,
};
use crate::ability::{
    ArtifactTokenPlacement, ChosenSite, ControllerRelation, EffectDuration, PullRoute,
    SiteDestinationArea, SiteDestinationQuery, SourceWord, TokenDestination,
};

pub(super) mod ops;
#[cfg(test)]
mod other_than_caster_tests;
#[cfg(test)]
mod pull_tests;
#[cfg(test)]
mod step_tests;
#[cfg(test)]
mod tests;

use ops::{ProjectileFlight, ProjectileStep, PullPlan};
pub(super) use ops::{ShotDirection, StepRule};

/// The operation's own name in card data.
fn effect_name(effect: &Effect) -> String {
    serde_json::to_value(effect)
        .ok()
        .and_then(|value| value.get("op")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unnamed".to_owned())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AbilityEntry {
    Magic,
    Genesis,
    Entry,
    Activated,
    EndOfControllerTurn,
    StartOfControllerTurn,
    Deathrite,
    EntersPlace,
    Moment,
    /// What a card lets another unit do.
    Lent,
}

impl AbilityEntry {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Magic => "magic",
            Self::Genesis => "genesis",
            Self::Entry => "entry",
            Self::Activated => "activated",
            Self::EndOfControllerTurn => "end-of-controller-turn",
            Self::StartOfControllerTurn => "start-of-controller-turn",
            Self::Deathrite => "deathrite",
            Self::EntersPlace => "enters-place",
            Self::Moment => "moment",
            Self::Lent => "lent",
        }
    }

    /// Keeps token identities apart when several abilities of one source create the same
    /// token at one state version: a Genesis that kills its minion and then the Deathrite,
    /// or a Genesis and the end-of-turn program that directly follows it.
    const fn token_ordinal_base(self) -> usize {
        let range = match self {
            Self::Magic | Self::Genesis => 0,
            Self::Deathrite => 1,
            Self::EndOfControllerTurn => 2,
            Self::Entry => 3,
            Self::Activated => 4,
            Self::StartOfControllerTurn => 5,
            Self::EntersPlace => 6,
            Self::Moment => 7,
            Self::Lent => 8,
        };
        range << 20
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RealmReference {
    instance_id: IdentityHash,
    realm_entry: u64,
}

impl RealmReference {
    pub(super) fn instance_id(&self) -> &IdentityHash {
        &self.instance_id
    }

    pub(super) fn from_card(card: &CardInstance) -> Self {
        Self {
            instance_id: card.instance_id.clone(),
            realm_entry: card.realm_entry,
        }
    }

    /// A source that never enters the realm, such as a spell; it matches no card there.
    pub(super) fn outside(instance_id: &IdentityHash) -> Self {
        Self {
            instance_id: instance_id.clone(),
            realm_entry: 0,
        }
    }

    pub(super) fn matches(&self, card: &CardInstance) -> bool {
        self.instance_id == card.instance_id && self.realm_entry == card.realm_entry
    }

    pub(super) fn value(&self) -> Value {
        json!({ "instanceId": self.instance_id, "realmEntry": self.realm_entry })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EffectSource {
    pub(super) instance_id: IdentityHash,
    pub(super) owner: Seat,
    pub(super) controller: Seat,
    /// Realm object owning the ability and its damage characteristics; Magic has none.
    pub(super) realm: Option<RealmReference>,
    /// Casting or activating unit, retained separately from the effect's damage source.
    pub(super) actor: Option<RealmReference>,
    pub(super) region: Region,
    pub(super) cells: Vec<Cell>,
    pub(super) damage: UnitDamageSource,
}

impl EffectSource {
    pub(super) fn value(&self) -> Value {
        let mut value = json!({ "instanceId": self.instance_id, "owner": self.owner, "controller": self.controller,
            "realm": self.realm.as_ref().map(RealmReference::value), "actor": self.actor.as_ref().map(RealmReference::value),
            "region": self.region, "cells": self.cells, "power": self.damage.current_power, "lethal": self.damage.lethal });
        if self.damage.origin != super::DamageOrigin::Other {
            value["damageOrigin"] = self.damage.origin.value();
        }
        value
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BindingState {
    Active,
    Invalid,
    Protected,
}

impl BindingState {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Invalid => "invalid",
            Self::Protected => "protected",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct UnitBinding {
    reference: RealmReference,
    state: BindingState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LocationBinding {
    pub(super) location: Location,
    site: Option<RealmReference>,
    pub(super) state: BindingState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EffectSettlement {
    Region,
    StaticPower,
    /// Everything a change of control can set off, repeated until nothing changes.
    Consequences,
}

impl EffectSettlement {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::StaticPower => "static-power",
            Self::Consequences => "consequences",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ResolvedTokenLocation {
    pub(super) location: Option<Location>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum SiteDestinationReference {
    Card(RealmReference),
    Rubble {
        cell: Cell,
        instance_id: IdentityHash,
    },
}

impl SiteDestinationReference {
    /// Rubble is known by its square too, which changes when it moves.
    pub(super) fn follow(&mut self, moved: &[(Cell, Cell)]) {
        if let Self::Rubble { cell, .. } = self
            && let Some((_, to)) = moved.iter().find(|(from, _)| from == cell)
        {
            *cell = *to;
        }
    }

    pub(super) fn instance_id(&self) -> &IdentityHash {
        match self {
            Self::Card(reference) => reference.instance_id(),
            Self::Rubble { instance_id, .. } => instance_id,
        }
    }

    pub(super) fn value(&self) -> Value {
        match self {
            Self::Card(reference) => json!({"kind": "card", "reference": reference.value()}),
            Self::Rubble { cell, instance_id } => {
                json!({"kind": "rubble", "cell": cell, "instanceId": instance_id})
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SiteTokenPlacement {
    sites: Vec<SiteDestinationReference>,
    locations: Vec<Option<Location>>,
    next: usize,
    origin_state_version: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EffectFrame {
    pub(super) card_id: CardId,
    pub(super) entry: AbilityEntry,
    cursor: usize,
    started: bool,
    pub(super) source: EffectSource,
    pub(super) declaration_pending: bool,
    target: Option<UnitBinding>,
    pub(super) chosen: Option<RealmReference>,
    bound_sets: Vec<(u8, Vec<RealmReference>)>,
    pub(super) chosen_location: Option<Location>,
    /// Picked by `choose-card`, outside the realm until something brings it in.
    pub(super) chosen_card: Option<IdentityHash>,
    /// Where that card is about to enter, when there was more than one place.
    pub(super) chosen_card_place: Option<Location>,
    /// Chosen by `choose-site`; that exact site or Rubble, wherever it is now.
    pub(super) chosen_site: Option<SiteDestinationReference>,
    pub(super) token_location: Option<ResolvedTokenLocation>,
    site_tokens: Option<SiteTokenPlacement>,
    pub(super) location: Option<LocationBinding>,
    /// Chosen by `choose-direction` and reused by every later projectile.
    pub(super) shot: Option<ShotDirection>,
    /// Directions an earlier `choose-direction` took, which another one may not.
    used_directions: Vec<crate::action::ProjectileDirection>,
    /// The two-by-two area whose sites are being put in order, kept for `burrow-area`.
    rearrangement: Option<ops::quake::Rearrangement>,
    flight: Option<ProjectileFlight>,
    /// Where the last projectile hit, for a grid that spreads from there.
    impact: Option<Location>,
    /// Whether the last `surface` moved the source.
    surfaced: bool,
    /// Whether the last `sacrifice-site` of the source's own site did so.
    site_sacrificed: bool,
    /// Kept by `hold-site` for a later exchange.
    held_site: Option<SiteDestinationReference>,
    /// Kept by `hold-card` until both cards enter.
    held_card: Option<IdentityHash>,
    /// Kept by `hold-unit` until it fights.
    pub(super) held_unit: Option<RealmReference>,
    /// On top of the controller's spellbook, from `look-top-seven` on.
    pub(super) looked: Vec<IdentityHash>,
    /// Cards of which one was taken from among them.
    taken_names: Vec<CardId>,
    /// Whose cemetery the last card was picked from.
    pub(super) card_cemetery: Option<Seat>,
    /// The squares an enemy entered while the source watched them.
    pub(super) entered_cells: Vec<Cell>,
    /// The pull whose landing squares are being chosen.
    pull: Option<PullPlan>,
    /// Where snow starts from, while `snowfall` asks.
    pub(super) snow: Option<ops::snow::Snow>,
    /// Where a row or column opens, while `pull-apart` asks.
    pub(super) rift: Option<ops::rift::Rift>,
    /// Sites and spells still to draw for the `draw-card` whose split was declared.
    draw_split: Option<(u8, u8)>,
    /// Squares whose sites a `replace-sites` still has to replace, the next one first.
    replacing: Option<std::collections::VecDeque<Cell>>,
    pub(super) magic: Option<CardInstance>,
    pending_settlement: Option<EffectSettlement>,
    /// Thresholds of the cards banished to pay for the ability, in canonical element order.
    pub(super) banished_thresholds: Option<[u64; 4]>,
}

impl EffectFrame {
    /// Settles everything the paid cost set off before the ability starts.
    pub(super) const fn settle_before_start(&mut self) {
        self.pending_settlement = Some(EffectSettlement::Consequences);
    }

    /// Declining the declared target skipped every operation before the frame started.
    pub(super) const fn declined(&self) -> bool {
        !self.started && self.cursor > 0
    }
}

impl CardInstance {
    pub(super) fn enter_realm(&mut self) -> Result<(), GameError> {
        // A physical card may return, but references to its previous realm object expire.
        self.realm_entry = self
            .realm_entry
            .checked_add(1)
            .ok_or(GameError::IllegalAction)?;
        Ok(())
    }
}

impl Game {
    pub(super) fn effect_anchor(
        &self,
        source: &EffectSource,
    ) -> Result<(Region, Vec<Cell>), GameError> {
        if let Some(reference) = &source.realm {
            if !self.realm_reference_exists(reference) {
                return Err(GameError::UnsupportedMechanic(
                    "source location after realm departure is unresolved".to_owned(),
                ));
            }
            return self.referenced_geometry(reference);
        }
        if let Some(actor) = &source.actor {
            if self.referenced_unit(actor).is_none() {
                return Err(GameError::UnsupportedMechanic(
                    "casting location after spellcaster departure is unresolved".to_owned(),
                ));
            }
            let geometry = self.referenced_geometry(actor)?;
            if geometry.0 != source.region || geometry.1 != source.cells {
                return Err(GameError::UnsupportedMechanic(
                    "casting location after spellcaster movement is unresolved".to_owned(),
                ));
            }
        }
        Ok((source.region, source.cells.clone()))
    }

    pub(super) fn compiled_ability(
        &self,
        card_id: CardId,
        entry: AbilityEntry,
    ) -> Option<&std::sync::Arc<AbilityProgram>> {
        let abilities = &self.rules.cards[usize::from(card_id.0)].abilities;
        match entry {
            AbilityEntry::Magic => &abilities.magic,
            AbilityEntry::Genesis => &abilities.genesis,
            AbilityEntry::Entry => &abilities.entry,
            AbilityEntry::Activated => &abilities.activated,
            AbilityEntry::EndOfControllerTurn => &abilities.end_of_controller_turn,
            AbilityEntry::StartOfControllerTurn => &abilities.start_of_controller_turn,
            AbilityEntry::Deathrite => &abilities.deathrite,
            AbilityEntry::EntersPlace => &abilities.enters_place,
            AbilityEntry::Moment => &abilities.moment,
            AbilityEntry::Lent => &abilities.lent,
        }
        .as_ref()
    }

    pub(super) fn referenced_unit(&self, reference: &RealmReference) -> Option<(UnitKind, Seat)> {
        for seat in [Seat::North, Seat::South] {
            if reference.matches(&self.position.players[seat_index(seat)].avatar.card) {
                return Some((UnitKind::Avatar, seat));
            }
        }
        self.position
            .units
            .iter()
            .find(|unit| reference.matches(&unit.card))
            .map(|unit| (UnitKind::Minion, unit.controller))
    }

    pub(super) fn realm_reference_exists(&self, reference: &RealmReference) -> bool {
        self.referenced_unit(reference).is_some()
            || self
                .position
                .artifacts
                .iter()
                .any(|artifact| reference.matches(&artifact.card))
            || self
                .position
                .sites
                .iter()
                .flatten()
                .any(|site| reference.matches(&site.card))
            || self
                .position
                .auras
                .iter()
                .any(|aura| reference.matches(&aura.card))
    }

    pub(super) fn referenced_geometry(
        &self,
        reference: &RealmReference,
    ) -> Result<(Region, Vec<Cell>), GameError> {
        for player in &self.position.players {
            if reference.matches(&player.avatar.card) {
                return Ok((Region::Surface, vec![player.avatar.location]));
            }
        }
        if let Some(unit) = self
            .position
            .units
            .iter()
            .find(|unit| reference.matches(&unit.card))
        {
            return Ok((unit.region, Self::unit_occupied_cells(unit).to_vec()));
        }
        if let Some(artifact) = self
            .position
            .artifacts
            .iter()
            .find(|artifact| reference.matches(&artifact.card))
        {
            let location = self.artifact_location(artifact)?;
            let cells = match artifact.bearer() {
                Some(bearer) => self.unit_target_occupied_cells(bearer)?.to_vec(),
                None => vec![location.cell],
            };
            return Ok((location.region, cells));
        }
        if let Some(cell) = self.referenced_site_cell(reference) {
            return Ok((Region::Surface, vec![cell]));
        }
        self.position
            .auras
            .iter()
            .find(|aura| reference.matches(&aura.card))
            .map(|aura| (Region::Surface, aura.cells.clone()))
            .ok_or(GameError::IllegalAction)
    }

    pub(super) fn unit_reference(&self, target: &UnitTarget) -> Result<RealmReference, GameError> {
        let card = match target {
            UnitTarget::Avatar { seat, instance_id } => {
                let card = &self.position.players[seat_index(*seat)].avatar.card;
                if card.instance_id != *instance_id {
                    return Err(GameError::IllegalAction);
                }
                card
            }
            UnitTarget::Minion { instance_id, seat } => {
                &self
                    .position
                    .units
                    .iter()
                    .find(|unit| unit.card.instance_id == *instance_id && unit.controller == *seat)
                    .ok_or(GameError::IllegalAction)?
                    .card
            }
        };
        Ok(RealmReference::from_card(card))
    }

    pub(super) fn unit_effect_source(
        &self,
        target: &UnitTarget,
    ) -> Result<EffectSource, GameError> {
        let reference = self.unit_reference(target)?;
        let (kind, controller) = self
            .referenced_unit(&reference)
            .ok_or(GameError::IllegalAction)?;
        let (card, region, cells) = match kind {
            UnitKind::Avatar => {
                let avatar = &self.position.players[seat_index(controller)].avatar;
                (&avatar.card, Region::Surface, vec![avatar.location])
            }
            UnitKind::Minion => {
                let unit = self
                    .position
                    .units
                    .iter()
                    .find(|unit| reference.matches(&unit.card))
                    .ok_or(GameError::IllegalAction)?;
                (
                    &unit.card,
                    unit.region,
                    Self::unit_occupied_cells(unit).to_vec(),
                )
            }
        };
        let (_, damage) = self.combatant_damage_stats(kind, controller, &reference.instance_id)?;
        Ok(EffectSource {
            instance_id: card.instance_id.clone(),
            owner: card.owner,
            controller,
            realm: Some(reference.clone()),
            actor: Some(reference),
            region,
            cells,
            damage,
        })
    }

    pub(super) fn effect_frame(
        &self,
        card_id: CardId,
        entry: AbilityEntry,
        source: EffectSource,
        target: Option<&UnitTarget>,
        location: Option<Location>,
        magic: Option<CardInstance>,
    ) -> Result<EffectFrame, GameError> {
        if self.compiled_ability(card_id, entry).is_none() {
            return Err(GameError::IllegalAction);
        }
        Ok(EffectFrame {
            card_id,
            entry,
            cursor: 0,
            started: false,
            declaration_pending: self
                .compiled_ability(card_id, entry)
                .is_some_and(|ability| ability.selection.is_some())
                && target.is_none()
                && location.is_none(),
            source,
            chosen: None,
            chosen_location: None,
            chosen_card: None,
            chosen_card_place: None,
            chosen_site: None,
            token_location: None,
            site_tokens: None,
            target: target
                .map(|target| {
                    self.unit_reference(target).map(|reference| UnitBinding {
                        reference,
                        state: BindingState::Active,
                    })
                })
                .transpose()?,
            bound_sets: Vec::new(),
            location: location.map(|location| self.location_binding(location)),
            shot: None,
            used_directions: Vec::new(),
            rearrangement: None,
            snow: None,
            rift: None,
            site_sacrificed: false,
            held_site: None,
            held_card: None,
            held_unit: None,
            looked: Vec::new(),
            taken_names: Vec::new(),
            card_cemetery: None,
            flight: None,
            impact: None,
            surfaced: false,
            entered_cells: Vec::new(),
            pull: None,
            draw_split: None,
            replacing: None,
            magic,
            pending_settlement: None,
            banished_thresholds: None,
        })
    }

    /// Target protection is decided once for the whole ability, separately from damage prevention.
    fn start_effect_frame(&mut self, frame: &mut EffectFrame, outcomes: &mut OutcomeLog<'_>) {
        frame.started = true;
        let selection = self
            .compiled_ability(frame.card_id, frame.entry)
            .and_then(|ability| ability.selection);
        let mut ward_broken = false;
        if let Some(binding) = &mut frame.target {
            let selected = match selection {
                Some(SelectionSpec::Unit {
                    kind,
                    relation,
                    power,
                    controller,
                    exclude_source,
                    disabled,
                    or_immobile,
                    subtype,
                }) => self
                    .selected_units(
                        UnitQuery {
                            region: Some(frame.source.region),
                            cells: Some(&frame.source.cells),
                            kind,
                            controller: controller.map(|who| who.seat(frame.source.controller)),
                            exclude: exclude_source.then_some(&frame.source.instance_id),
                        },
                        relation,
                        Some(frame.source.controller),
                    )
                    .iter()
                    .any(|target| {
                        target.instance_id() == &binding.reference.instance_id
                            && self.target_power_matches(
                                target,
                                power,
                                Some(&frame.source.instance_id),
                            )
                            && self.target_condition_matches(
                                target.instance_id(),
                                disabled,
                                or_immobile,
                            )
                            && self.target_subtype_matches(target.instance_id(), subtype)
                    }),
                Some(SelectionSpec::MinionOrArtifact { .. }) => self
                    .selection_choices(
                        frame.source.controller,
                        Some(&frame.source.instance_id),
                        (frame.source.region, &frame.source.cells),
                        selection,
                    )
                    .iter()
                    .any(|choice| {
                        choice.target.as_ref().map(UnitTarget::instance_id)
                            == Some(&binding.reference.instance_id)
                            || choice.target_artifact_instance_id.as_ref()
                                == Some(&binding.reference.instance_id)
                    }),
                _ => false,
            };
            if !selected {
                binding.state = BindingState::Invalid;
            }
            match self.referenced_unit(&binding.reference) {
                _ if binding.state == BindingState::Invalid => {}
                // An artifact has no Ward of its own, and its bearer's does not cover it.
                None if self
                    .position
                    .artifacts
                    .iter()
                    .any(|artifact| binding.reference.matches(&artifact.card)) => {}
                None => binding.state = BindingState::Invalid,
                Some((UnitKind::Minion, seat)) if seat != frame.source.controller => {
                    let unit = self
                        .position
                        .units
                        .iter_mut()
                        .find(|unit| binding.reference.matches(&unit.card))
                        .expect("resolved target");
                    if unit.warded {
                        unit.warded = false;
                        // Power that depended on the Ward is gone before the first operation.
                        ward_broken = true;
                        binding.state = BindingState::Protected;
                        outcomes.push(
                            "ward-broken",
                            || json!({ "instanceId": unit.card.instance_id, "seat": seat }),
                        );
                    }
                }
                Some(_) => {}
            }
        }
        if ward_broken {
            frame.pending_settlement = Some(EffectSettlement::StaticPower);
        }
        if let Some(binding) = &mut frame.location {
            let selected = match selection {
                // Fallible anchor reach was checked by prepare_effect_source before this frame.
                Some(SelectionSpec::Location {
                    or_near: Some(_), ..
                }) => binding.state != BindingState::Invalid,
                Some(SelectionSpec::Location {
                    relation,
                    or_near: None,
                }) => self
                    .selected_locations(frame.source.region, &frame.source.cells, relation)
                    .contains(&binding.location),
                Some(SelectionSpec::Site { relation, terrain }) => self
                    .selected_sites(frame.source.region, &frame.source.cells, relation, terrain)
                    .contains(&binding.location),
                _ => false,
            };
            if !selected {
                binding.state = BindingState::Invalid;
            }
            let site = self.position.sites[binding.location.cell.index()].as_mut();
            match (&binding.site, site) {
                _ if binding.state == BindingState::Invalid => {}
                (Some(reference), Some(site)) if reference.matches(&site.card) => {
                    if self.protect_warded_location(
                        binding.location,
                        frame.source.controller,
                        outcomes,
                    ) {
                        binding.state = BindingState::Protected;
                    }
                }
                (None, None) => {}
                _ => binding.state = BindingState::Invalid,
            }
        }
    }

    /// The declared location while it is still a legal target: not protected, and with the same
    /// site as when it was declared.
    pub(super) fn live_target_location(&self, frame: &EffectFrame) -> Option<Location> {
        let binding = frame
            .location
            .as_ref()
            .filter(|binding| binding.state == BindingState::Active)?;
        let site = self.position.sites[binding.location.cell.index()].as_ref();
        match (&binding.site, site) {
            (Some(reference), Some(site)) => reference.matches(&site.card),
            (None, None) => true,
            _ => false,
        }
        .then_some(binding.location)
    }

    /// The units of a set that the program's card can affect. What a unit carries always can.
    pub(super) fn effect_recipients(
        &self,
        frame: &EffectFrame,
        set: UnitSet,
    ) -> Result<Vec<(IdentityHash, UnitKind, Seat)>, GameError> {
        let mut units = self.listed_units(frame, set)?;
        if !matches!(set, UnitSet::Bearer | UnitSet::Source) {
            units.retain(|(id, kind, seat)| {
                !self.unit_shielded_from(frame.card_id, *kind, *seat, id)
                    && !(set == UnitSet::Target && self.minion_shuns(frame.card_id, id))
            });
        }
        Ok(units)
    }

    /// Every unit of a set, for whatever only looks at them.
    pub(super) fn listed_units(
        &self,
        frame: &EffectFrame,
        set: UnitSet,
    ) -> Result<Vec<(IdentityHash, UnitKind, Seat)>, GameError> {
        match set {
            UnitSet::Chosen => Ok(frame
                .chosen
                .as_ref()
                .and_then(|reference| {
                    self.referenced_unit(reference)
                        .map(|(kind, seat)| (reference.instance_id.clone(), kind, seat))
                })
                .into_iter()
                .collect()),
            UnitSet::Target => {
                let binding = frame.target.as_ref().ok_or(GameError::IllegalAction)?;
                Ok(if binding.state == BindingState::Active {
                    self.referenced_unit(&binding.reference)
                        .map(|(kind, seat)| (binding.reference.instance_id.clone(), kind, seat))
                        .into_iter()
                        .collect()
                } else {
                    Vec::new()
                })
            }
            UnitSet::Source => Ok(frame
                .source
                .realm
                .as_ref()
                .and_then(|reference| {
                    self.referenced_unit(reference)
                        .map(|(kind, seat)| (reference.instance_id.clone(), kind, seat))
                })
                .into_iter()
                .collect()),
            UnitSet::Bearer => Ok(frame
                .source
                .realm
                .as_ref()
                .filter(|reference| self.realm_reference_exists(reference))
                .and_then(|reference| {
                    self.position
                        .artifacts
                        .iter()
                        .find(|artifact| artifact.card.instance_id == reference.instance_id)
                })
                .and_then(super::ArtifactPosition::bearer)
                .map(|bearer| {
                    (
                        bearer.instance_id().clone(),
                        super::unit_target_kind(bearer),
                        bearer.seat(),
                    )
                })
                .into_iter()
                .collect()),
            UnitSet::Bound(id) => {
                let references = frame
                    .bound_sets
                    .iter()
                    .find(|(binding_id, _)| *binding_id == id)
                    .map(|(_, references)| references)
                    .ok_or(GameError::IllegalAction)?;
                Ok(references
                    .iter()
                    .filter_map(|reference| {
                        self.referenced_unit(reference)
                            .map(|(kind, seat)| (reference.instance_id.clone(), kind, seat))
                    })
                    .collect())
            }
            UnitSet::Query(cohort) => {
                let caster = if cohort.exclude_caster {
                    if frame.entry != AbilityEntry::Magic || cohort.exclude_source {
                        return Err(GameError::IllegalAction);
                    }
                    Some(
                        frame
                            .source
                            .actor
                            .as_ref()
                            .ok_or(GameError::IllegalAction)?,
                    )
                } else {
                    None
                };
                let anchor = matches!(
                    cohort.area,
                    super::ability::UnitArea::Source
                        | super::ability::UnitArea::SourceBodyOfWater
                        | super::ability::UnitArea::SitesNearSource
                )
                .then(|| self.effect_anchor(&frame.source))
                .transpose()?;
                let chosen_site_cell;
                let impact_cell;
                let water;
                let nearby;
                let (region, cells) = match cohort.area {
                    super::ability::UnitArea::AboveSource => {
                        return Err(GameError::IllegalAction);
                    }
                    super::ability::UnitArea::Realm { region } => (region, None),
                    super::ability::UnitArea::Source => {
                        let (region, cells) = anchor.as_ref().ok_or(GameError::IllegalAction)?;
                        (Some(*region), Some(cells.as_slice()))
                    }
                    super::ability::UnitArea::SourceBodyOfWater => {
                        let (_, cells) = anchor.as_ref().ok_or(GameError::IllegalAction)?;
                        water = self
                            .body_of_water_under(cells)?
                            .into_iter()
                            .collect::<Vec<_>>();
                        (None, Some(water.as_slice()))
                    }
                    super::ability::UnitArea::SitesNearSource => {
                        let (_, cells) = anchor.as_ref().ok_or(GameError::IllegalAction)?;
                        nearby = self.sites_near(cells);
                        (None, Some(nearby.as_slice()))
                    }
                    super::ability::UnitArea::OthersNearChosen => {
                        let Some(chosen) = frame
                            .chosen
                            .as_ref()
                            .filter(|chosen| self.referenced_unit(chosen).is_some())
                        else {
                            return Ok(Vec::new());
                        };
                        nearby = self.sites_near(&self.referenced_geometry(chosen)?.1);
                        (None, Some(nearby.as_slice()))
                    }
                    super::ability::UnitArea::ChosenSite => {
                        let Some(cell) = frame
                            .chosen_site
                            .as_ref()
                            .and_then(|site| self.site_destination_cell(site))
                        else {
                            return Ok(Vec::new());
                        };
                        chosen_site_cell = [cell];
                        (None, Some(chosen_site_cell.as_slice()))
                    }
                    super::ability::UnitArea::Impact => {
                        let Some(impact) = frame.impact else {
                            return Ok(Vec::new());
                        };
                        impact_cell = [impact.cell];
                        (Some(impact.region), Some(impact_cell.as_slice()))
                    }
                    super::ability::UnitArea::Location => {
                        let binding = frame.location.as_ref().ok_or(GameError::IllegalAction)?;
                        if binding.state != BindingState::Active {
                            return Ok(Vec::new());
                        }
                        (
                            Some(binding.location.region),
                            Some(std::slice::from_ref(&binding.location.cell)),
                        )
                    }
                };
                let controller = match cohort.controller {
                    super::ability::ControllerRelation::Any => None,
                    super::ability::ControllerRelation::Allied => Some(frame.source.controller),
                    super::ability::ControllerRelation::Enemy => {
                        Some(super::other_seat(frame.source.controller))
                    }
                };
                let expanded = match (cohort.relation, region, cells) {
                    (Some(relation), Some(region), Some(anchor)) => {
                        self.selection_cells(region, anchor, relation)
                    }
                    (Some(_), _, _) => return Err(GameError::IllegalAction),
                    (None, _, _) => None,
                };
                // The levels of a site are one place to what reaches adjacent sites.
                let region = region.filter(|_| {
                    !cohort
                        .relation
                        .is_some_and(crate::ability::SpatialRelation::reaches_every_level)
                });
                let units = self.query_units(UnitQuery {
                    region,
                    cells: if cohort.relation.is_some() {
                        expanded.as_deref()
                    } else {
                        cells
                    },
                    kind: cohort.kind,
                    controller,
                    exclude: caster
                        .or_else(|| {
                            (cohort.area == super::ability::UnitArea::OthersNearChosen)
                                .then_some(frame.chosen.as_ref())
                                .flatten()
                        })
                        .or_else(|| {
                            cohort
                                .exclude_source
                                .then_some(frame.source.realm.as_ref())
                                .flatten()
                        })
                        .filter(|reference| self.realm_reference_exists(reference))
                        .map(|reference| &reference.instance_id),
                });
                let mut units = units;
                if let Some(keyword) = cohort.without_keyword {
                    units.retain(|(id, _, _)| !self.minion_answers_keyword(id, keyword));
                }
                if cohort.disabled {
                    units.retain(|(id, _, _)| self.is_disabled_minion(id));
                }
                if cohort.untapped {
                    units.retain(|(id, kind, seat)| match kind {
                        UnitKind::Avatar => !self.position.players[seat_index(*seat)].avatar.tapped,
                        UnitKind::Minion => self
                            .position
                            .units
                            .iter()
                            .any(|unit| unit.card.instance_id == *id && !unit.tapped),
                    });
                }
                let Some(subtype) = cohort.subtype else {
                    return Ok(units);
                };
                let mut matching = Vec::with_capacity(units.len());
                for (id, kind, seat) in units {
                    let unit = self
                        .position
                        .units
                        .iter()
                        .find(|unit| unit.card.instance_id == id)
                        .ok_or(GameError::IllegalAction)?;
                    // Both memberships are read, so unknown metadata is never short-circuited.
                    let legacy = cohort.legacy_subtype_flags;
                    let first = self.minion_subtype_membership(unit, subtype.as_str(), legacy)?;
                    let second = match cohort.or_subtype {
                        Some(other) => {
                            self.minion_subtype_membership(unit, other.as_str(), legacy)?
                        }
                        None => false,
                    };
                    if first || second {
                        matching.push((id, kind, seat));
                    }
                }
                Ok(matching)
            }
        }
    }

    /// Whether the minion has `keyword` now. No effect grants any keyword a query can ask about.
    fn minion_answers_keyword(
        &self,
        instance_id: &IdentityHash,
        keyword: crate::ability::QueryKeyword,
    ) -> bool {
        self.position.units.iter().any(|unit| {
            unit.card.instance_id == *instance_id
                && matches!(
                    (&self.rules.cards[usize::from(unit.card.card_id.0)].facts, keyword),
                    (CardFacts::Minion(facts), crate::ability::QueryKeyword::Submerge)
                        if self.minion_has_region_keyword(
                            unit,
                            facts.submerge,
                            crate::ability::StaticKeyword::Submerge,
                        )
                )
        })
    }

    fn prepare_effect_source(&self, frame: &mut EffectFrame) -> Result<bool, GameError> {
        if frame
            .source
            .realm
            .as_ref()
            .is_some_and(|reference| !self.realm_reference_exists(reference))
            || (frame.entry == AbilityEntry::Magic
                && frame
                    .source
                    .actor
                    .as_ref()
                    .is_some_and(|reference| self.referenced_unit(reference).is_none()))
        {
            // Gone before the start, so nothing happens (Codex 081fc13c).
            return Ok(false);
        }
        if frame.entry == AbilityEntry::Magic {
            // Caster identity is separate from Magic's damage source. Its chosen casting
            // location versus later movement needs a ruling before spatial revalidation.
            if self
                .compiled_ability(frame.card_id, frame.entry)
                .is_some_and(|ability| ability.selection.is_some())
                && let Some(caster) = &frame.source.actor
            {
                let (region, cells) = self.referenced_geometry(caster)?;
                if region != frame.source.region || cells != frame.source.cells {
                    return Err(GameError::UnsupportedMechanic(
                        "spellcaster moved before target resolution; casting-origin ruling unresolved"
                            .to_owned(),
                    ));
                }
            }
            if let Some(SelectionSpec::Location {
                relation,
                or_near: Some(filter),
            }) = self
                .compiled_ability(frame.card_id, frame.entry)
                .and_then(|program| program.selection)
            {
                if frame
                    .source
                    .actor
                    .as_ref()
                    .and_then(|actor| self.referenced_unit(actor))
                    .is_some_and(|(_, controller)| controller != frame.source.controller)
                {
                    return Err(GameError::UnsupportedMechanic(
                        "spellcaster changed controller before orNear resolution; ruling unresolved"
                            .to_owned(),
                    ));
                }
                // Inferred, not settled by text: any currently qualifying anchor suffices,
                // including one that did not qualify when this location was declared.
                let reachable = self.anchored_locations(
                    frame.source.controller,
                    frame.source.region,
                    &frame.source.cells,
                    relation,
                    Some(filter),
                )?;
                if let Some(binding) = &mut frame.location
                    && !reachable.contains(&binding.location)
                {
                    binding.state = BindingState::Invalid;
                }
            }
        } else if let Some(reference) = &frame.source.realm {
            (frame.source.region, frame.source.cells) = self.referenced_geometry(reference)?;
        }
        Ok(true)
    }

    pub(super) fn run_effect_frame(
        &mut self,
        frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let interrupted = outcomes.enter_step(|| self.authoritative_state_without_cards(), || None);
        let result = self.run_effect_steps(frame, outcomes);
        outcomes.enter_step(|| self.authoritative_state_without_cards(), || interrupted);
        result
    }

    /// Runs one round of what the realm owes. Returns whether deaths suspend the program.
    fn settle_effect_step(
        &mut self,
        frame: &mut EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<bool, GameError> {
        let Some(settlement) = frame.pending_settlement else {
            return Ok(false);
        };
        let units_before = self.realm_units();
        frame.pending_settlement = match settlement {
            EffectSettlement::Region => {
                self.settle_region_occupancy(outcomes)?;
                if self.position.pending_deathrites.is_some() || self.realm_units() != units_before
                {
                    Some(EffectSettlement::Region)
                } else {
                    Some(EffectSettlement::StaticPower)
                }
            }
            EffectSettlement::StaticPower => {
                self.settle_static_power_deaths(outcomes)?;
                (self.position.pending_deathrites.is_some() || self.realm_units() != units_before)
                    .then_some(EffectSettlement::Region)
            }
            EffectSettlement::Consequences => self
                .settle_consequences(outcomes)?
                .then_some(EffectSettlement::Consequences),
        };
        Ok(self.position.pending_deathrites.is_some())
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one ordered operation dispatch owns suspension and settlement"
    )]
    fn run_effect_steps(
        &mut self,
        mut frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        // The death chain's own program runs now, whatever decision the deaths interrupted.
        if !self.owns_resolving_deathrite(&frame)
            && (self.position.pending_damage_order.is_some()
                || self.position.pending_deathrites.is_some()
                || self.position.pending_trigger_order.is_some()
                || self.position.pending_ability_choice.is_some())
        {
            return self
                .continue_resolution(ResolutionContinuation::Effect(Box::new(frame)), outcomes);
        }
        if !frame.started {
            if frame.declaration_pending {
                return Err(GameError::IllegalAction);
            }
            // What the cost set off resolves before the ability starts.
            while frame.pending_settlement.is_some() && self.position.terminal.is_none() {
                if self.settle_effect_step(&mut frame, outcomes)? {
                    return self.continue_resolution(
                        ResolutionContinuation::Effect(Box::new(frame)),
                        outcomes,
                    );
                }
            }
            if self.position.terminal.is_some() || !self.prepare_effect_source(&mut frame)? {
                self.finish_effect_frame(frame, outcomes);
                return Ok(());
            }
            self.start_effect_frame(&mut frame, outcomes);
        }
        // Hold immutable code outside the mutable game borrow; string operands are never
        // cloned per operation or per token.
        let program = std::sync::Arc::clone(
            self.compiled_ability(frame.card_id, frame.entry)
                .ok_or(GameError::IllegalAction)?,
        );
        while self.position.terminal.is_none() {
            self.reject_late_turn_triggers()?;
            if frame.pending_settlement.is_some() {
                if self.settle_effect_step(&mut frame, outcomes)? {
                    return self.continue_resolution(
                        ResolutionContinuation::Effect(Box::new(frame)),
                        outcomes,
                    );
                }
                continue;
            }
            // Arriving somewhere because of this program resolves before its next operation.
            self.release_fire_trails()?;
            if self.entries_wait_for(&frame) {
                if self.begin_waiting_entries(outcomes)? {
                    return self.continue_resolution(
                        ResolutionContinuation::Effect(Box::new(frame)),
                        outcomes,
                    );
                }
                continue;
            }
            // Cleanup and later triggers read the realm this operation leaves behind. Entry
            // equipment is part of arriving, so its whole group finishes before anything settles.
            if frame.entry != AbilityEntry::Entry
                && frame.cursor > 0
                && self.settle_within_turn_programs(outcomes)?
            {
                return self.continue_resolution(
                    ResolutionContinuation::Effect(Box::new(frame)),
                    outcomes,
                );
            }
            // Whoever walks step by step does nothing more once a step took it out of the realm.
            if frame.cursor < program.effects.len()
                && frame
                    .source
                    .realm
                    .as_ref()
                    .is_some_and(|source| !self.realm_reference_exists(source))
                && program.effects[..frame.cursor].iter().any(|effect| {
                    matches!(
                        effect,
                        Effect::Special {
                            what: crate::ability::Special::Advance
                        }
                    )
                })
            {
                frame.cursor = program.effects.len();
            }
            let effect = program.effects.get(frame.cursor);
            let Some(effect) = effect else {
                // The cursor stands one past the end once the activation itself is over.
                if matches!(frame.entry, AbilityEntry::Activated | AbilityEntry::Lent)
                    && frame.cursor == program.effects.len()
                {
                    frame.cursor += 1;
                    if self.end_activation_stealth(&frame, outcomes)? {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                    if self.bury_sacrificed_site(&frame, outcomes)? {
                        frame.pending_settlement = Some(EffectSettlement::Region);
                    }
                    continue;
                }
                break;
            };
            outcomes.enter_step(
                || self.authoritative_state_without_cards(),
                || {
                    Some(ProgramStep {
                        ability: frame.entry.as_str().to_owned(),
                        card_id: self.rules.cards[usize::from(frame.card_id.0)].id.clone(),
                        instance_id: frame.source.instance_id.clone(),
                        operation: effect_name(effect),
                        position: frame.cursor,
                    })
                },
            );
            frame.cursor += 1;
            match *effect {
                Effect::SummonToken {
                    ref token,
                    destination: TokenDestination::InsteadOfTarget,
                    ..
                } => self.turn_target_into(&mut frame, token, outcomes)?,
                Effect::SummonToken {
                    ref token,
                    count,
                    destination,
                    ..
                }
                | Effect::ConjureToken {
                    ref token,
                    count,
                    destination,
                    ..
                } => {
                    // Summoned tokens belong to the named player; conjured artifacts keep
                    // their own ownership rules.
                    let token_seat = match *effect {
                        Effect::SummonToken { controller, .. } => {
                            Self::referenced_player(&frame, controller)
                        }
                        _ => frame.source.controller,
                    };
                    if matches!(
                        destination,
                        TokenDestination::EachAdjacentToSource
                            | TokenDestination::EachBorderingSource
                    ) {
                        let (region, cells) = self.effect_anchor(&frame.source)?;
                        let mut adjacent = std::collections::BTreeSet::new();
                        for cell in &cells {
                            adjacent.insert(*cell);
                            adjacent.extend(cell.bordering(crate::board::JoinedEdges::default()));
                        }
                        if destination == TokenDestination::EachBorderingSource {
                            adjacent.retain(|cell| !cells.contains(cell));
                        }
                        // Preflight every location before constructing or entering any member.
                        let mut locations = Vec::new();
                        for cell in adjacent {
                            let location = Location { cell, region };
                            if self.location_exists_in_region(cell, region)
                                && self.token_may_enter_location(token_seat, token, location)?
                            {
                                locations.push(location);
                            }
                        }
                        let origin_state_version = self.position.state_version;
                        let entries = locations
                            .into_iter()
                            .enumerate()
                            .map(|(index, location)| {
                                Ok(super::TokenEntryContinuation {
                                    seat: token_seat,
                                    token: self.create_token_unit(
                                        token_seat,
                                        token,
                                        &frame.source.instance_id,
                                        location,
                                        frame.entry.token_ordinal_base()
                                            + 2048
                                            + (frame.cursor - 1) * 640
                                            + index * 32,
                                        origin_state_version,
                                    )?,
                                    source_instance_id: frame.source.instance_id.clone(),
                                    mana_paid: 0,
                                })
                            })
                            .collect::<Result<Vec<_>, GameError>>()?;
                        if frame.entry == AbilityEntry::Deathrite {
                            self.enter_deathrite_tokens(&frame, entries, outcomes)?;
                            continue;
                        }
                        self.finish_token_entries(entries, outcomes)?;
                        if self.position.terminal.is_some()
                            || self.position.pending_deathrites.is_some()
                            || self.position.pending_damage_order.is_some()
                            || self.position.pending_trigger_order.is_some()
                            || self.position.pending_ability_choice.is_some()
                        {
                            return self.continue_resolution(
                                ResolutionContinuation::Effect(Box::new(frame)),
                                outcomes,
                            );
                        }
                        continue;
                    }
                    if let TokenDestination::ChooseSite(query) | TokenDestination::EachSite(query) =
                        destination
                    {
                        if count > 1 && !matches!(destination, TokenDestination::ChooseSite(_)) {
                            return Err(GameError::UnsupportedMechanic(
                                "multi-token site layer assignment is unresolved".to_owned(),
                            ));
                        }
                        if frame.site_tokens.is_none() {
                            let sites = if matches!(destination, TokenDestination::EachSite(_)) {
                                self.site_destination_cells(query, frame.source.controller)
                                    .into_iter()
                                    .map(|cell| self.capture_site_destination(cell))
                                    .collect::<Result<Vec<_>, _>>()?
                                    .into_iter()
                                    .flatten()
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            let locations = vec![None; sites.len()];
                            frame.site_tokens = Some(SiteTokenPlacement {
                                sites,
                                locations,
                                next: 0,
                                origin_state_version: self.position.state_version,
                            });
                        }
                        let plan = frame.site_tokens.as_ref().expect("site placement");
                        if plan.next < plan.sites.len()
                            || (matches!(destination, TokenDestination::ChooseSite(_))
                                && plan.next == 0)
                        {
                            frame.cursor -= 1;
                            return self.begin_ability_location_choice(
                                frame,
                                super::choices::AbilityChoiceSpec::SiteTokenLocation,
                                outcomes,
                            );
                        }
                        let plan = frame.site_tokens.take().expect("completed site placement");
                        // Preflight the complete live plan before constructing or entering any member.
                        let locations = plan
                            .sites
                            .iter()
                            .zip(&plan.locations)
                            .map(|(site, location)| {
                                let location = location.filter(|location| {
                                    self.site_destination_cell(site) == Some(location.cell)
                                        && self.location_exists_in_region(
                                            location.cell,
                                            location.region,
                                        )
                                });
                                location
                                    .map(|location| {
                                        self.token_may_enter_location(token_seat, token, location)
                                            .map(|allowed| allowed.then_some(location))
                                    })
                                    .transpose()
                                    .map(Option::flatten)
                            })
                            .collect::<Result<Vec<_>, GameError>>()?;
                        let entries = locations
                            .into_iter()
                            .enumerate()
                            .filter_map(|(index, location)| {
                                location.map(|location| (index, location))
                            })
                            // Several on one chosen site all enter at the same level.
                            .flat_map(|(index, location)| {
                                (0..usize::from(count)).map(move |copy| (index + copy, location))
                            })
                            .map(|(index, location)| {
                                Ok(super::TokenEntryContinuation {
                                    seat: token_seat,
                                    token: self.create_token_unit(
                                        token_seat,
                                        token,
                                        &frame.source.instance_id,
                                        location,
                                        frame.entry.token_ordinal_base()
                                            + 2048
                                            + (frame.cursor - 1) * 640
                                            + index * 32,
                                        plan.origin_state_version,
                                    )?,
                                    source_instance_id: frame.source.instance_id.clone(),
                                    mana_paid: 0,
                                })
                            })
                            .collect::<Result<Vec<_>, GameError>>()?;
                        self.finish_token_entries(entries, outcomes)?;
                        if self.position.terminal.is_some()
                            || self.position.pending_deathrites.is_some()
                            || self.position.pending_damage_order.is_some()
                            || self.position.pending_trigger_order.is_some()
                            || self.position.pending_ability_choice.is_some()
                        {
                            return self.continue_resolution(
                                ResolutionContinuation::Effect(Box::new(frame)),
                                outcomes,
                            );
                        }
                        continue;
                    }
                    // Carried entry requires the same live bearer incarnation, even when
                    // a departed source retains last-known multi-cell geometry.
                    if matches!(
                        effect,
                        Effect::ConjureToken {
                            placement: ArtifactTokenPlacement::Carried,
                            ..
                        }
                    ) && Self::token_destination_reference(&frame, destination)
                        .and_then(|reference| self.referenced_unit(reference))
                        .is_none()
                    {
                        frame.token_location = None;
                        continue;
                    }
                    if destination == TokenDestination::Source && frame.token_location.is_none() {
                        self.effect_anchor(&frame.source)?;
                    }
                    if frame.token_location.is_none()
                        && let Some(reference) =
                            Self::token_destination_reference(&frame, destination)
                        && self.realm_reference_exists(reference)
                        && self.referenced_geometry(reference)?.1.len() > 1
                    {
                        let reference = reference.clone();
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::TokenLocation(reference),
                            outcomes,
                        );
                    }
                    let location = match frame.token_location.take() {
                        Some(choice) => choice.location,
                        None => self.token_effect_location(&frame, destination)?,
                    };
                    if let Some(location) = location {
                        if let Effect::ConjureToken { placement, .. } = effect {
                            if let Some(placement) = self.token_artifact_placement(
                                &frame,
                                destination,
                                *placement,
                                location,
                            )? {
                                self.conjure_token_artifacts(
                                    &frame, token, count, &placement, outcomes,
                                )?;
                            }
                        } else if self.token_may_enter_location(token_seat, token, location)? {
                            let entries = (0..usize::from(count))
                                .map(|ordinal| {
                                    Ok(super::TokenEntryContinuation {
                                        seat: token_seat,
                                        token: self.create_token_unit(
                                            token_seat,
                                            token,
                                            &frame.source.instance_id,
                                            location,
                                            frame.entry.token_ordinal_base()
                                                + (frame.cursor - 1) * 32
                                                + ordinal,
                                            self.position.state_version,
                                        )?,
                                        source_instance_id: frame.source.instance_id.clone(),
                                        mana_paid: 0,
                                    })
                                })
                                .collect::<Result<Vec<_>, GameError>>()?;
                            if frame.entry == AbilityEntry::Deathrite {
                                self.enter_deathrite_tokens(&frame, entries, outcomes)?;
                                continue;
                            }
                            self.finish_token_entries(entries, outcomes)?;
                            if self.position.terminal.is_some()
                                || self.position.pending_deathrites.is_some()
                                || self.position.pending_damage_order.is_some()
                                || self.position.pending_trigger_order.is_some()
                                || self.position.pending_ability_choice.is_some()
                            {
                                return self.continue_resolution(
                                    ResolutionContinuation::Effect(Box::new(frame)),
                                    outcomes,
                                );
                            }
                            // Synchronous entry needs no boxed continuation or recursive restart.
                        }
                    }
                }
                Effect::ChooseLocation { relation } => {
                    return self.begin_ability_location_choice(
                        frame,
                        super::choices::AbilityChoiceSpec::Location(relation),
                        outcomes,
                    );
                }
                Effect::ChooseSite { area } => {
                    return self.begin_ability_location_choice(
                        frame,
                        super::choices::AbilityChoiceSpec::Site(area),
                        outcomes,
                    );
                }
                Effect::FloodSite {
                    site: ChosenSite::Chosen,
                    duration,
                } => {
                    let source = frame.source.realm.clone().ok_or(GameError::IllegalAction)?;
                    if self.flood_site(frame.chosen_site.as_ref(), &source, duration, outcomes) {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::FloodSites { sites, duration } => {
                    let sites = self
                        .site_destination_cells(sites.query, frame.source.controller)
                        .into_iter()
                        .filter_map(|cell| self.capture_site_destination(cell).transpose())
                        .collect::<Result<Vec<_>, _>>()?;
                    let source = frame
                        .source
                        .realm
                        .clone()
                        .unwrap_or_else(|| RealmReference::outside(&frame.source.instance_id));
                    if self.flood_sites(sites, &source, duration, outcomes) {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::RaiseDamageNearby { amount } => {
                    let (_, cells) = self.effect_anchor(&frame.source)?;
                    for cell in cells {
                        outcomes.push("nearby-damage-raised", || {
                            json!({
                                "amount": amount,
                                "cell": cell,
                                "sourceInstanceId": frame.source.instance_id,
                            })
                        });
                        self.position.damage_raises.push(super::DamageRaise {
                            cell,
                            amount,
                            source_instance_id: frame.source.instance_id.clone(),
                        });
                    }
                }
                Effect::RaiseCostsNextTurn { amount } => {
                    let seat = super::other_seat(frame.source.controller);
                    let turn = self.position.turn_number
                        + if self.position.active_seat == seat {
                            2
                        } else {
                            1
                        };
                    outcomes.push("costs-raised", || {
                        json!({
                            "amount": amount,
                            "seat": seat,
                            "sourceInstanceId": frame.source.instance_id,
                            "turnNumber": turn,
                        })
                    });
                    self.position
                        .dearer_turns
                        .push(super::DearerTurn { seat, turn, amount });
                }
                Effect::DamageSourceSite { amount } => {
                    let (_, cells) = self.effect_anchor(&frame.source)?;
                    let &[cell] = &cells[..] else {
                        return Err(GameError::UnsupportedMechanic(
                            "damage to the site of a large unit is unresolved".to_owned(),
                        ));
                    };
                    self.damage_site(&frame.source.instance_id, amount.into(), cell, outcomes)?;
                }
                Effect::ProvideAffinity { ref elements } => {
                    outcomes.push("affinity-provided", || {
                        json!({
                            "elements": elements,
                            "siteInstanceId": frame.source.instance_id,
                        })
                    });
                    self.position.affinity_grants.push(super::AffinityGrant {
                        site_instance_id: frame.source.instance_id.clone(),
                        elements: elements.clone(),
                    });
                }
                Effect::LinkSites { sites, controller } => {
                    self.op_link_sites(&frame, sites, controller, outcomes);
                }
                Effect::DrawHeldSpell {} => self.op_draw_held_spell(&frame, outcomes)?,
                Effect::DrawOrPlaySite {} => {
                    if self.can_draw_or_play_site(frame.source.controller)? {
                        self.begin_draw_or_play_site(frame);
                        return Ok(());
                    }
                }
                Effect::Special { what } if what.counts_draws() => {
                    let count = self.counted_draws(&frame, what)?;
                    if let Some((zone, left)) = Self::single_deck_left(&mut frame) {
                        let (seat, source) = (frame.source.controller, &frame.source.instance_id);
                        self.apply_genesis_draws(seat, source, zone, left, outcomes);
                        continue;
                    }
                    if count > 0 || frame.has_draw_split() {
                        self.begin_ability_draw_choice(frame, count);
                        return Ok(());
                    }
                }
                Effect::Special {
                    what: crate::ability::Special::DrawShownForPain,
                } => {
                    let amount = self.draw_shown_spell(&frame, outcomes)?;
                    let casualties = self.damage_source(&mut frame, amount, outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::Special { what } => {
                    let destroyed = self.op_special(&mut frame, what, outcomes)?;
                    if !destroyed.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &destroyed,
                            &[],
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                    if what == crate::ability::Special::RaiseBoth
                        && (self.position.terminal.is_some()
                            || self.position.pending_deathrites.is_some()
                            || self.position.pending_damage_order.is_some()
                            || self.position.pending_trigger_order.is_some()
                            || self.position.pending_ability_choice.is_some())
                    {
                        return self.continue_resolution(
                            ResolutionContinuation::Effect(Box::new(frame)),
                            outcomes,
                        );
                    }
                }
                Effect::BreakWardsNearby {} => self.op_break_wards_nearby(&frame, outcomes)?,
                Effect::SuppressSites {
                    sites,
                    how,
                    duration,
                } => {
                    self.op_suppress_sites(&frame, sites, how, duration, outcomes)?;
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                }
                Effect::TransformSelf { ref form } => {
                    self.op_transform_self(&frame, form, outcomes)?;
                }
                Effect::PlaceRubble {
                    at: SourceWord,
                    flooded,
                } => {
                    if self.op_place_rubble(&frame, flooded, outcomes)? {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::Submerge { recipients } => {
                    if self.op_submerge(&frame, recipients, outcomes)? {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::ReturnSourceToHand {} => {
                    let source = frame.source.realm.as_ref();
                    if let Some(aura) = self
                        .position
                        .auras
                        .iter()
                        .find(|aura| source.is_some_and(|source| source.matches(&aura.card)))
                    {
                        let instance_id = aura.card.instance_id.clone();
                        self.apply_return_target_aura_to_owner_hand(
                            &instance_id,
                            &instance_id,
                            outcomes,
                        )?;
                    }
                }
                Effect::Surface { .. } => {
                    frame.surfaced = self.op_surface(&frame, outcomes)?;
                    if frame.surfaced {
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::May { .. } => return self.begin_may_choice(frame, outcomes),
                Effect::Teleport { .. } => {
                    if self.op_teleport(&mut frame, outcomes)? {
                        return self.begin_teleport_choice(frame, outcomes);
                    }
                }
                Effect::TeleportSource { to } => {
                    if !self.source_teleport_places(&frame, to)?.is_empty() {
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::TeleportSource(to),
                            outcomes,
                        );
                    }
                }
                Effect::ChooseUnit(spec) => {
                    return self.begin_ability_unit_choice(frame, spec, outcomes);
                }
                Effect::BindUnitSet { id, query } => {
                    if frame.bound_sets.iter().any(|(bound_id, _)| *bound_id == id) {
                        return Err(GameError::IllegalAction);
                    }
                    let references = self
                        .listed_units(&frame, UnitSet::Query(query))?
                        .into_iter()
                        .map(|(instance_id, kind, seat)| {
                            self.unit_reference(&match kind {
                                UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
                                UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    frame.bound_sets.push((id, references));
                }
                Effect::Damage {
                    recipients,
                    amount,
                    disables,
                } => {
                    // A disabled minion deals no damage, even through an ability it had already
                    // started. What the players or the game do in later operations goes on.
                    if frame.source.realm.as_ref().is_some_and(|reference| {
                        self.position.units.iter().any(|unit| {
                            reference.matches(&unit.card) && self.minion_is_disabled(unit)
                        })
                    }) {
                        continue;
                    }
                    if let Some(reference) = &frame.source.realm
                        && let Some((kind, seat)) = self.referenced_unit(reference)
                    {
                        frame.source.damage = self
                            .combatant_damage_stats(kind, seat, &reference.instance_id)?
                            .1;
                    }
                    let amount = self.effect_quantity(&frame, amount, frame.source.controller)?;
                    if amount == 0 {
                        continue;
                    }
                    let targets = self.effect_recipients(&frame, recipients)?;
                    let allocated = match frame.entry {
                        AbilityEntry::Entry | AbilityEntry::EntersPlace => {
                            return Err(GameError::IllegalAction);
                        }
                        AbilityEntry::Moment => "trigger-damage-allocated",
                        AbilityEntry::Magic => "magic-damage-allocated",
                        AbilityEntry::Genesis => "genesis-damage-allocated",
                        AbilityEntry::Activated
                            if matches!(
                                self.rules.cards[usize::from(frame.card_id.0)].facts,
                                CardFacts::Artifact(_)
                            ) =>
                        {
                            "artifact-damage-allocated"
                        }
                        AbilityEntry::Activated | AbilityEntry::Lent => "area-damage-allocated",
                        AbilityEntry::EndOfControllerTurn => "end-turn-damage-allocated",
                        AbilityEntry::StartOfControllerTurn => "start-turn-damage-allocated",
                        AbilityEntry::Deathrite => "deathrite-damage-allocated",
                    };
                    let any_recipient = !targets.is_empty();
                    let disabled = targets.clone();
                    let casualties = self.apply_area_damage(
                        targets,
                        amount,
                        frame.source.damage,
                        (allocated, &frame.source.instance_id),
                        outcomes,
                    )?;
                    // Damage is an interaction of its source, even when all of it is prevented:
                    // it ends Stealth before any Deathrite, and the source cannot drop artifacts
                    // this turn. A dying source is not marked.
                    self.disable_with_damage(&frame, &disabled, disables, outcomes)?;
                    if any_recipient && frame.entry != AbilityEntry::Deathrite {
                        self.end_stealth_after_damage(&mut frame, outcomes)?;
                    }
                    // Minions that went home took their power bonuses with them.
                    let casualties =
                        self.finish_damage_group(casualties.minions, casualties.avatars, outcomes)?;
                    if frame.entry == AbilityEntry::Deathrite {
                        self.record_deathrite_casualties(&frame, &casualties, outcomes)?;
                    } else if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &casualties.minions,
                            &casualties.avatars,
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                }
                Effect::Throw { recipients, .. } => {
                    self.op_throw(&mut frame, recipients, outcomes)?
                }
                Effect::Emerge {} => match self.emerging_places(&frame)?[..] {
                    [] => {}
                    [place] => self.emerge_at(&mut frame, place, outcomes)?,
                    _ => {
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::EmergePlace,
                            outcomes,
                        );
                    }
                },
                Effect::FireTrail { amount, .. } => self.op_fire_trail(&frame, amount)?,
                Effect::RearrangeArea {} => {
                    if self.op_rearrange_area(&mut frame, outcomes)? {
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::Rearrange,
                            outcomes,
                        );
                    }
                }
                Effect::BurrowArea {} => {
                    if let Some(plan) = &frame.rearrangement {
                        self.burrow_everything_at(
                            &plan.area,
                            (frame.card_id, &frame.source.instance_id),
                            outcomes,
                        )?;
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::ScorchSurface { here, elsewhere } => {
                    let casualties =
                        self.op_scorch_surface(&mut frame, (here, elsewhere), outcomes)?;
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &casualties.minions,
                            &casualties.avatars,
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                }
                Effect::MoveSourceWest {} => self.op_move_source_west(&frame, outcomes)?,
                Effect::DestroySource { here } => {
                    let destroyed = self.op_destroy_source(&frame, here, outcomes)?;
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    if !destroyed.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &destroyed,
                            &[],
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                }
                Effect::StrikeOwnSite { .. } => self.op_strike_own_site(&mut frame, outcomes)?,
                Effect::Slide { .. } => self.op_slide(&mut frame, outcomes)?,
                Effect::Push { .. } => match self.push_landings(&frame)?[..] {
                    [] => {}
                    [only] => self.answer_push(&mut frame, only, outcomes)?,
                    _ => {
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::PushLanding,
                            outcomes,
                        );
                    }
                },
                Effect::SwapSites { .. } => self.op_swap_sites(&mut frame, outcomes)?,
                Effect::CarryForward { disables } => {
                    self.op_carry_forward(&mut frame, disables, outcomes)?;
                }
                Effect::ShiftRows {} => self.op_shift_rows(&mut frame, outcomes)?,
                Effect::Snowfall { amount, disables } => {
                    if !self.snow_choices(&frame).is_empty() {
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::SnowStart,
                            outcomes,
                        );
                    }
                    let casualties = self.op_snowfall(&mut frame, (amount, disables), outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::Snowball {} => {
                    let casualties = self.op_snowball(&mut frame, outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::DamageWave { ref amounts } => {
                    let casualties = self.op_damage_wave(&mut frame, amounts, outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::SacrificeSource {} => {
                    if !self.op_sacrifice_source(&frame, outcomes)? {
                        frame.cursor = program.effects.len();
                        continue;
                    }
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                }
                Effect::ShieldNearby {} => self.op_shield_nearby(&frame, outcomes)?,
                Effect::UseTrapAgain { discount } => self.op_reuse_trap(&frame, discount)?,
                Effect::ReactivateGenesis { ref subtype } => {
                    self.op_reactivate_genesis(&frame.source, subtype)?;
                }
                Effect::CastFromCollection { ref card, requires } => {
                    self.op_cast_from_collection(&frame, card, requires)?;
                }
                Effect::ChooseCard { .. } => match self.begin_card_choice(frame)? {
                    Some(back) => frame = back,
                    None => return Ok(()),
                },
                Effect::BringInCard { at } => {
                    if !self.op_bring_in_card(&mut frame, at, outcomes)? {
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::CardPlace(at),
                            outcomes,
                        );
                    }
                    if self.position.terminal.is_some()
                        || self.position.pending_deathrites.is_some()
                            && frame.entry != AbilityEntry::Deathrite
                        || self.position.pending_damage_order.is_some()
                        || self.position.pending_trigger_order.is_some()
                        || self.position.pending_ability_choice.is_some()
                            && frame.entry != AbilityEntry::Deathrite
                    {
                        return self.continue_resolution(
                            ResolutionContinuation::Effect(Box::new(frame)),
                            outcomes,
                        );
                    }
                }
                Effect::MoveCard { to } => self.op_move_card(&mut frame, to, outcomes),
                Effect::CastCard {
                    from,
                    ref cards,
                    by_source,
                    at_source,
                    then_banished,
                } => {
                    self.op_cast_card(&frame, (from, cards), (by_source, at_source, then_banished))?
                }
                Effect::CastMarkedFromCollection { ref subtype } => {
                    self.op_cast_marked_from_collection(&frame, subtype)?;
                }
                Effect::PullApart { rubble_damage } => {
                    if !self.rift_choices(frame.rift).is_empty() {
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::RiftPlace,
                            outcomes,
                        );
                    }
                    let casualties = self.op_pull_apart(&mut frame, rubble_damage, outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::RollFromCollection { ref card } => {
                    let casualties = self.op_roll_from_collection(&frame, card, outcomes)?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::ChooseDirection {
                    another,
                    sideways,
                    lengthways,
                } => {
                    if another {
                        let shot = frame.shot.ok_or(GameError::IllegalAction)?;
                        frame.used_directions.push(shot.direction);
                    } else {
                        frame.used_directions.clear();
                        if lengthways {
                            frame.used_directions.extend([
                                crate::action::ProjectileDirection::East,
                                crate::action::ProjectileDirection::West,
                            ]);
                        }
                    }
                    return self.begin_projectile_choice(
                        frame,
                        super::choices::AbilityChoiceSpec::Direction(sideways),
                    );
                }
                Effect::Projectile { .. } => match self.op_projectile(&mut frame, outcomes)? {
                    ProjectileStep::ChooseHit => {
                        return self.begin_projectile_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::ProjectileHit,
                        );
                    }
                    ProjectileStep::Landed(casualties)
                        if !casualties.minions.is_empty() || !casualties.avatars.is_empty() =>
                    {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                    ProjectileStep::Landed(_) => {}
                },
                Effect::Strike { recipients, .. } if frame.entry == AbilityEntry::Deathrite => {
                    self.op_dying_strike(&frame, recipients, outcomes)?;
                }
                Effect::Strike {
                    striker,
                    recipients,
                    die,
                } => {
                    if self.op_strike(&mut frame, striker, recipients, die, outcomes)? {
                        // A damage-order choice or deaths may be open; the program follows them.
                        return self.continue_resolution(
                            ResolutionContinuation::Effect(Box::new(frame)),
                            outcomes,
                        );
                    }
                }
                Effect::Pull {
                    recipients,
                    toward,
                    through: PullRoute::Region,
                } => {
                    if self.op_pull(&mut frame, recipients, toward, outcomes)? {
                        frame.cursor -= 1;
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::PullLanding,
                            outcomes,
                        );
                    }
                }
                Effect::Step {
                    within: crate::ability::StepWithin::OntoTarget,
                    ..
                } => self.op_step_onto_target(&mut frame, outcomes)?,
                Effect::Step {
                    recipients,
                    within,
                    layer,
                } => {
                    let rule = StepRule {
                        recipients,
                        within,
                        layer,
                    };
                    let flies = within == crate::ability::StepWithin::FlyToTarget;
                    // It goes on flying until it has arrived or nothing leads closer.
                    if flies && !self.step_destinations(&frame, rule)?.is_empty() {
                        frame.cursor -= 1;
                    }
                    if self.op_step(&mut frame, rule, outcomes)? {
                        return self.begin_ability_location_choice(
                            frame,
                            super::choices::AbilityChoiceSpec::StepLanding(rule),
                            outcomes,
                        );
                    }
                }
                Effect::DamageGrid {
                    anchor,
                    ref squares,
                    disables,
                    at_sites,
                    exclude_caster,
                    one_sided: _,
                } => {
                    let casualties = self.op_damage_grid(
                        &mut frame,
                        anchor,
                        squares,
                        (disables, at_sites, exclude_caster),
                        outcomes,
                    )?;
                    if !casualties.minions.is_empty() || !casualties.avatars.is_empty() {
                        return self.settle_operation_deaths(frame, &casualties, outcomes);
                    }
                }
                Effect::Untap { recipients } => {
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        match kind {
                            UnitKind::Avatar => {
                                self.apply_untap_avatar(seat, &frame.source.instance_id, outcomes);
                            }
                            UnitKind::Minion => self.apply_untap_minion(
                                &id,
                                seat,
                                &frame.source.instance_id,
                                outcomes,
                            )?,
                        }
                    }
                }
                Effect::Tap { recipients } => {
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        if kind == UnitKind::Avatar {
                            let avatar = &mut self.position.players[seat_index(seat)].avatar;
                            if !avatar.tapped {
                                avatar.tapped = true;
                                outcomes.push("avatar-tapped", || {
                                    json!({"instanceId": id, "seat": seat,
                                        "sourceInstanceId": frame.source.instance_id})
                                });
                            }
                            continue;
                        }
                        self.apply_tap_minion(
                            &id,
                            seat,
                            frame.source.controller,
                            &frame.source.instance_id,
                            outcomes,
                        )?;
                    }
                }
                Effect::SkipNextUntap { recipients } => {
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        if kind != UnitKind::Minion {
                            return Err(GameError::IllegalAction);
                        }
                        self.skip_next_untap(&id, seat, &frame.source.instance_id, outcomes)?;
                    }
                }
                Effect::LoseLife { who, amount } => {
                    let controller = frame.source.controller;
                    let seats: &[Seat] = match who {
                        crate::ability::PlayerSet::Controller => &[controller],
                        crate::ability::PlayerSet::Opponent => &[super::other_seat(controller)],
                        crate::ability::PlayerSet::Each => &[Seat::North, Seat::South],
                    };
                    // Every amount is read before any life changes.
                    let losses = seats
                        .iter()
                        .map(|seat| Ok((*seat, self.effect_quantity(&frame, amount, *seat)?)))
                        .collect::<Result<Vec<_>, GameError>>()?;
                    for (seat, amount) in losses {
                        self.apply_avatar_life_loss(
                            seat,
                            amount,
                            &frame.source.instance_id,
                            outcomes,
                        );
                    }
                }
                Effect::Heal { who, amount } => {
                    self.heal_avatar(
                        Self::referenced_player(&frame, who),
                        u64::from(amount),
                        &frame.source.instance_id,
                        outcomes,
                    )?;
                }
                Effect::HealUnits { recipients, amount } => {
                    self.op_heal_units(&frame, recipients, amount, outcomes)?;
                }
                Effect::Mill { who, zone, count } => {
                    self.apply_mill_library(
                        Self::referenced_player(&frame, who),
                        zone,
                        count,
                        &frame.source.instance_id,
                        outcomes,
                    );
                }
                Effect::Banish { recipients } => {
                    let mut victims = Vec::new();
                    for (id, kind, _) in self.effect_recipients(&frame, recipients)? {
                        if kind != UnitKind::Minion {
                            return Err(GameError::IllegalAction);
                        }
                        victims.push(id);
                    }
                    victims.sort_unstable();
                    if !victims.is_empty() {
                        self.banish_units(&victims, outcomes)?;
                        frame.pending_settlement = Some(EffectSettlement::Region);
                    }
                }
                Effect::Destroy { recipients } => {
                    let mut minions = Vec::new();
                    for (id, kind, _) in self.effect_recipients(&frame, recipients)? {
                        if kind != UnitKind::Minion {
                            return Err(GameError::IllegalAction);
                        }
                        minions.push(id);
                    }
                    let destroyed =
                        self.destroy_minions(minions, &frame.source.instance_id, outcomes)?;
                    if !destroyed.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &destroyed,
                            &[],
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                }
                Effect::ReturnToHand { recipients } => {
                    let recipients = self.effect_recipients(&frame, recipients)?;
                    self.op_return_to_hand(&recipients, &frame.source.instance_id, outcomes)?;
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                }
                Effect::SacrificeSite { site } => {
                    let cell = match site {
                        crate::ability::SacrificedSite::Chosen => self.chosen_site_cell(&frame),
                        crate::ability::SacrificedSite::Source => {
                            match self.effect_anchor(&frame.source)?.1[..] {
                                [cell] => Some(cell),
                                _ => {
                                    return Err(GameError::UnsupportedMechanic(
                                        "sacrificing the site of a large source is unresolved"
                                            .to_owned(),
                                    ));
                                }
                            }
                        }
                    };
                    frame.site_sacrificed = false;
                    if let Some(cell) = cell
                        && self.op_sacrifice_site(&frame, cell, outcomes)?
                    {
                        frame.site_sacrificed = site == crate::ability::SacrificedSite::Source;
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                    }
                }
                Effect::ReplaceSites { .. } => {
                    if frame.replacing.is_none() {
                        frame.replacing = Some(self.column_forward(&frame)?.into());
                    }
                    let next = frame
                        .replacing
                        .as_mut()
                        .and_then(std::collections::VecDeque::pop_front);
                    let Some(cell) = next else {
                        frame.replacing = None;
                        continue;
                    };
                    // The same operation again for the next square, once all this has settled.
                    frame.cursor -= 1;
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    self.replace_site(&frame, cell, outcomes)?;
                    return self.continue_after_site(frame, outcomes);
                }
                Effect::PlayTopSite { .. } => {
                    let seat = frame.source.controller;
                    if let Some(cell) = self.chosen_site_cell(&frame)
                        && let Some(rubble) = self.position.rubble[cell.index()].clone()
                        && !self.position.players[super::seat_index(seat)]
                            .atlas
                            .is_empty()
                    {
                        // Always the last operation, so nothing of this program waits for it.
                        self.finish_effect_frame(frame, outcomes);
                        let version = self.position.state_version;
                        return self
                            .play_top_site_on_rubble(seat, cell, &rubble, version, outcomes);
                    }
                }
                Effect::DestroyCards { recipients } => {
                    let destroyed = self.op_destroy_cards(&frame, recipients, outcomes)?;
                    // A lost artifact can also take power, control or terrain with it.
                    frame.pending_settlement = Some(EffectSettlement::Consequences);
                    if !destroyed.is_empty() {
                        return self.begin_minion_deaths_with_continuation(
                            &destroyed,
                            &[],
                            self.position.phase,
                            self.position.active_seat,
                            Some(ResolutionContinuation::Effect(Box::new(frame))),
                            outcomes,
                            None,
                        );
                    }
                }
                Effect::GiveStealth { recipients } => {
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        if kind != UnitKind::Minion {
                            return Err(GameError::IllegalAction);
                        }
                        self.apply_grant_stealth_minion(
                            &id,
                            seat,
                            &frame.source.instance_id,
                            outcomes,
                        )?;
                    }
                }
                Effect::GiveWard { recipients } => {
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        if kind != UnitKind::Minion {
                            return Err(GameError::IllegalAction);
                        }
                        self.apply_grant_ward_minion(
                            &id,
                            seat,
                            &frame.source.instance_id,
                            outcomes,
                        )?;
                    }
                }
                Effect::WardSourceSite {} => {
                    let (_, cells) = self.effect_anchor(&frame.source)?;
                    for cell in cells {
                        let Some(site) = &self.position.sites[cell.index()] else {
                            continue;
                        };
                        let site = site.card.instance_id.clone();
                        self.apply_grant_ward_site(
                            cell,
                            &site,
                            &frame.source.instance_id,
                            outcomes,
                        )?;
                    }
                }
                Effect::Disable {
                    recipients,
                    duration,
                    swallows,
                } => {
                    // An effect never disables an Avatar unless it names Avatars, and none
                    // does (Codex 30561063).
                    let mut recipients = self.effect_recipients(&frame, recipients)?;
                    recipients.retain(|(_, kind, _)| *kind == UnitKind::Minion);
                    if duration == EffectDuration::WhileSourceInRealm {
                        self.hold_minions(&frame, &recipients, swallows, outcomes)?;
                        frame.pending_settlement = Some(EffectSettlement::Consequences);
                        continue;
                    }
                    self.apply_disable_minions_until_next_turn(
                        &recipients,
                        frame.source.controller,
                        &frame.source.instance_id,
                        outcomes,
                    )?;
                    frame.pending_settlement = Some(EffectSettlement::Region);
                }
                Effect::DrawCard { count } => {
                    if let Some((zone, left)) = Self::single_deck_left(&mut frame) {
                        let (seat, source) = (frame.source.controller, &frame.source.instance_id);
                        self.apply_genesis_draws(seat, source, zone, left, outcomes);
                        self.record_deathrite_deck_loss(&frame)?;
                        continue;
                    }
                    self.begin_ability_draw_choice(frame, count);
                    return Ok(());
                }
                Effect::If { condition, then } => {
                    let met = match condition {
                        crate::ability::Condition::Exists { query, at_least } => {
                            self.listed_units(&frame, UnitSet::Query(query))?.len()
                                >= usize::from(at_least)
                        }
                        crate::ability::Condition::TotalPower { query, at_least } => {
                            let mut total = 0_u32;
                            for (instance_id, _, _) in
                                self.listed_units(&frame, UnitSet::Query(query))?
                            {
                                total += u32::from(self.minion_power_now(&instance_id)?);
                            }
                            total >= u32::from(at_least)
                        }
                        crate::ability::Condition::TargetDeclared(declared) => {
                            frame.target.is_some() == declared
                        }
                        crate::ability::Condition::SourceSurfaced(surfaced) => {
                            frame.surfaced == surfaced
                        }
                        crate::ability::Condition::OpponentHoldsMoreCards(wanted) => {
                            let cards = |seat| {
                                let player = &self.position.players[seat_index(seat)];
                                player.hand_atlas.len() + player.hand_spellbook.len()
                            };
                            let seat = frame.source.controller;
                            (cards(super::other_seat(seat)) > cards(seat)) == wanted
                        }
                        crate::ability::Condition::FewerSitesThanOpponent(wanted) => {
                            let seat = frame.source.controller;
                            let (own, other) = self.position.sites.iter().flatten().fold(
                                (0, 0),
                                |(own, other), site| {
                                    if site.controller == seat {
                                        (own + 1, other)
                                    } else {
                                        (own, other + 1)
                                    }
                                },
                            );
                            (own < other) == wanted
                        }
                        crate::ability::Condition::SourceCarriesArtifact(wanted) => {
                            self.position.artifacts.iter().any(|artifact| {
                                artifact.bearer().is_some_and(|bearer| {
                                    *bearer.instance_id() == frame.source.instance_id
                                })
                            }) == wanted
                        }
                        crate::ability::Condition::SiteSacrificed(sacrificed) => {
                            frame.site_sacrificed == sacrificed
                        }
                        crate::ability::Condition::SiteChosen(chosen) => {
                            frame.chosen_site.is_some() == chosen
                        }
                    };
                    if !met {
                        frame.cursor += usize::from(then);
                    }
                }
                Effect::Grant {
                    recipients,
                    modifier,
                    amount,
                    duration,
                } => {
                    let expires_at_seat = match duration {
                        crate::ability::EffectDuration::ThisTurn
                        | crate::ability::EffectDuration::NoEnd => None,
                        crate::ability::EffectDuration::UntilYourNextTurn => {
                            Some(frame.source.controller)
                        }
                        crate::ability::EffectDuration::WhileSourceInRealm => {
                            return Err(GameError::IllegalAction);
                        }
                    };
                    for (id, kind, seat) in self.effect_recipients(&frame, recipients)? {
                        self.grant_unit_modifier(
                            (id, kind, seat),
                            modifier,
                            amount,
                            &frame.source.instance_id,
                            expires_at_seat,
                            outcomes,
                        )?;
                    }
                }
                Effect::Draw { zone, count, from } => {
                    self.apply_draws_from(
                        frame.source.controller,
                        &frame.source.instance_id,
                        (zone, from),
                        count,
                        outcomes,
                    );
                    self.record_deathrite_deck_loss(&frame)?;
                }
            }
        }
        self.reject_late_turn_triggers()?;
        self.finish_effect_frame(frame, outcomes);
        Ok(())
    }

    /// The number of site cards at or near any of `cells`, in every region, that stand in
    /// `query.controller` relation to `side`. Rubble is not a site.
    pub(super) fn sites_near_cells(
        &self,
        cells: &[Cell],
        query: SiteDestinationQuery,
        side: Seat,
    ) -> usize {
        let mut nearby = std::collections::BTreeSet::new();
        for cell in cells {
            nearby.insert(*cell);
            nearby.extend(cell.bordering(crate::board::JoinedEdges::default()));
            nearby.extend(cell.diagonals(crate::board::JoinedEdges::default()));
        }
        nearby
            .into_iter()
            .filter(|cell| self.site_destination_filter_matches(query, *cell))
            .filter(|cell| {
                self.position.sites[cell.index()]
                    .as_ref()
                    .is_some_and(|site| match query.controller {
                        ControllerRelation::Any => true,
                        ControllerRelation::Allied => site.controller == side,
                        ControllerRelation::Enemy => site.controller != side,
                    })
            })
            .count()
    }

    /// Reads an amount. Sites are counted from `side`: its allied sites are the ones that
    /// player controls. Units are always counted from the source controller's side.
    fn effect_quantity(
        &self,
        frame: &EffectFrame,
        amount: crate::ability::Quantity,
        side: Seat,
    ) -> Result<u16, GameError> {
        let count = match amount {
            crate::ability::Quantity::Fixed(amount) => return Ok(amount),
            crate::ability::Quantity::Banished { banished_threshold } => {
                let thresholds = frame.banished_thresholds.ok_or(GameError::IllegalAction)?;
                return u16::try_from(thresholds[banished_threshold.index()])
                    .map_err(|_| GameError::IllegalAction);
            }
            crate::ability::Quantity::Count { count } => {
                self.listed_units(frame, UnitSet::Query(count))?.len()
            }
            crate::ability::Quantity::Sites { sites }
                if sites.area == SiteDestinationArea::NearSource =>
            {
                // A site is counted wherever it is nearby, whatever region the source is in.
                let (_, cells) = self.effect_anchor(&frame.source)?;
                self.sites_near_cells(&cells, sites, side)
            }
            crate::ability::Quantity::Sites { sites } => self
                .site_destination_cells(sites, side)
                .into_iter()
                .filter(|cell| self.position.sites[cell.index()].is_some())
                .count(),
        };
        u16::try_from(count).map_err(|_| GameError::IllegalAction)
    }

    fn referenced_player(frame: &EffectFrame, who: crate::ability::PlayerRef) -> Seat {
        match who {
            crate::ability::PlayerRef::Controller => frame.source.controller,
            crate::ability::PlayerRef::Opponent => super::other_seat(frame.source.controller),
        }
    }

    fn token_artifact_placement(
        &self,
        frame: &EffectFrame,
        destination: TokenDestination,
        placement: ArtifactTokenPlacement,
        location: Location,
    ) -> Result<Option<super::ArtifactPlacement>, GameError> {
        if placement == ArtifactTokenPlacement::Loose {
            return Ok(Some(super::ArtifactPlacement::Loose {
                location: location.cell,
                region: location.region,
            }));
        }
        let Some(reference) = Self::token_destination_reference(frame, destination) else {
            return Ok(None);
        };
        let Some((kind, seat)) = self.referenced_unit(reference) else {
            return Ok(None);
        };
        let instance_id = reference.instance_id.clone();
        let bearer = match kind {
            UnitKind::Avatar => UnitTarget::Avatar { instance_id, seat },
            UnitKind::Minion => UnitTarget::Minion { instance_id, seat },
        };
        let cells = self.unit_target_occupied_cells(&bearer)?;
        if self.unit_target_location(&bearer)?.region != location.region
            || !cells.contains(&location.cell)
        {
            return Ok(None);
        }
        let cell = (cells.len() > 1).then_some(location.cell);
        Ok(Some(super::ArtifactPlacement::Carried { bearer, cell }))
    }

    fn conjure_token_artifacts(
        &mut self,
        frame: &EffectFrame,
        token: &str,
        count: u8,
        placement: &super::ArtifactPlacement,
        outcomes: &mut OutcomeLog<'_>,
    ) -> Result<(), GameError> {
        let location = self.artifact_placement_location(placement)?;
        if self
            .position
            .artifacts
            .len()
            .saturating_add(usize::from(count))
            > 4096
        {
            return Err(GameError::UnsupportedMechanic(
                "token entry exceeds the supported realm artifact capacity".to_owned(),
            ));
        }
        // Entry equipment and Genesis can conjure the same token in the same action.
        // Separate their identity domains while retaining the real source in events.
        let entry_source = (frame.entry == AbilityEntry::Entry)
            .then(|| {
                crate::canonical::identity_hash(&json!({
                    "entryEquipment": frame.source.realm.as_ref().map(RealmReference::value),
                }))
            })
            .transpose()?;
        let entries = (0..usize::from(count))
            .map(|ordinal| {
                let mut card = self.create_token_card(
                    frame.source.controller,
                    token,
                    entry_source.as_ref().unwrap_or(&frame.source.instance_id),
                    location.cell,
                    frame.entry.token_ordinal_base() + (frame.cursor - 1) * 32 + ordinal,
                    self.position.state_version,
                )?;
                if !matches!(
                    self.rules.cards[usize::from(card.card_id.0)].facts,
                    CardFacts::Artifact(_)
                ) {
                    return Err(GameError::IllegalAction);
                }
                card.enter_realm()?;
                Ok(card)
            })
            .collect::<Result<Vec<_>, GameError>>()?;
        for card in entries {
            outcomes.push("artifact-conjured", || {
                let mut event = json!({
                    "cardId": token, "instanceId": card.instance_id, "owner": card.owner,
                    "seat": frame.source.controller, "sourceInstanceId": frame.source.instance_id,
                    "cell": location.cell, "region": location.region, "manaPaid": 0, "token": true,
                });
                if let super::ArtifactPlacement::Carried { bearer, .. } = placement {
                    event["bearer"] = json!(bearer);
                }
                event
            });
            self.position.artifacts.push(super::ArtifactPosition {
                card,
                placement: placement.clone(),
            });
        }
        Ok(())
    }

    fn token_destination_reference(
        frame: &EffectFrame,
        destination: TokenDestination,
    ) -> Option<&RealmReference> {
        match destination {
            TokenDestination::Source => frame.source.realm.as_ref().or(frame.source.actor.as_ref()),
            TokenDestination::Chosen => frame.chosen.as_ref(),
            TokenDestination::Target => frame
                .target
                .as_ref()
                .filter(|binding| binding.state == BindingState::Active)
                .map(|binding| &binding.reference),
            TokenDestination::Location
            | TokenDestination::ChosenLocation
            | TokenDestination::ChooseSite(_)
            | TokenDestination::EachSite(_)
            | TokenDestination::EachAdjacentToSource
            | TokenDestination::EachBorderingSource
            | TokenDestination::InsteadOfTarget => None,
        }
    }

    fn token_effect_location(
        &self,
        frame: &EffectFrame,
        destination: TokenDestination,
    ) -> Result<Option<Location>, GameError> {
        let (region, cells) = match destination {
            TokenDestination::ChooseSite(_)
            | TokenDestination::EachSite(_)
            | TokenDestination::EachAdjacentToSource
            | TokenDestination::EachBorderingSource
            | TokenDestination::InsteadOfTarget => {
                return Err(GameError::IllegalAction);
            }
            TokenDestination::Source => self.effect_anchor(&frame.source)?,
            TokenDestination::Chosen | TokenDestination::Target => {
                let reference = if destination == TokenDestination::Chosen {
                    frame.chosen.as_ref()
                } else {
                    frame
                        .target
                        .as_ref()
                        .filter(|binding| binding.state == BindingState::Active)
                        .map(|binding| &binding.reference)
                };
                let Some(reference) = reference.filter(|r| self.realm_reference_exists(r)) else {
                    return Ok(None);
                };
                self.referenced_geometry(reference)?
            }
            TokenDestination::ChosenLocation => {
                return Ok(frame.chosen_location.filter(|location| {
                    self.location_exists_in_region(location.cell, location.region)
                }));
            }
            TokenDestination::Location => {
                return Ok(frame
                    .location
                    .as_ref()
                    .filter(|binding| binding.state == BindingState::Active)
                    .map(|binding| binding.location));
            }
        };
        if cells.len() != 1 {
            return Err(GameError::UnsupportedMechanic(
                "token destination on a multiple-location unit requires a location choice"
                    .to_owned(),
            ));
        }
        Ok(Some(Location {
            cell: cells[0],
            region,
        }))
    }

    pub(super) fn finish_effect_frame(
        &mut self,
        frame: EffectFrame,
        outcomes: &mut OutcomeLog<'_>,
    ) {
        if let Some(card) = frame.magic {
            self.finish_magic_resolution(
                &DeferredMagicResolved {
                    card_id: card.card_id,
                    instance_id: card.instance_id.clone(),
                    owner: card.owner,
                },
                Some(card),
                outcomes,
            );
        }
    }

    fn location_binding(&self, location: Location) -> LocationBinding {
        LocationBinding {
            location,
            site: self.position.sites[location.cell.index()]
                .as_ref()
                .map(|site| RealmReference::from_card(&site.card)),
            state: BindingState::Active,
        }
    }

    /// Declares the artifact a cast targets.
    pub(super) fn declare_effect_artifact(
        &self,
        frame: &mut EffectFrame,
        instance_id: &IdentityHash,
    ) -> Result<(), GameError> {
        if !frame.declaration_pending {
            return Err(GameError::IllegalAction);
        }
        let artifact = self
            .position
            .artifacts
            .iter()
            .find(|artifact| artifact.card.instance_id == *instance_id)
            .ok_or(GameError::IllegalAction)?;
        frame.target = Some(UnitBinding {
            reference: RealmReference::from_card(&artifact.card),
            state: BindingState::Active,
        });
        frame.declaration_pending = false;
        Ok(())
    }

    /// Declares the location or site a waiting trigger targets.
    pub(super) fn declare_effect_location(
        &self,
        frame: &mut EffectFrame,
        location: Location,
    ) -> Result<(), GameError> {
        if !frame.declaration_pending {
            return Err(GameError::IllegalAction);
        }
        frame.location = Some(self.location_binding(location));
        frame.declaration_pending = false;
        Ok(())
    }

    pub(super) fn declare_effect_target(
        &self,
        frame: &mut EffectFrame,
        target: Option<&UnitTarget>,
    ) -> Result<(), GameError> {
        let ability = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?;
        if !frame.declaration_pending || (target.is_none() && !ability.optional_selection) {
            return Err(GameError::IllegalAction);
        }
        frame.target = target
            .map(|target| {
                self.unit_reference(target).map(|reference| UnitBinding {
                    reference,
                    state: BindingState::Active,
                })
            })
            .transpose()?;
        if target.is_none() && !ability.asks_whether_declared() {
            frame.cursor = ability.effects.len();
        }
        frame.declaration_pending = false;
        Ok(())
    }

    pub(super) fn select_effect_unit(
        &self,
        frame: &mut EffectFrame,
        unit: Option<&UnitTarget>,
    ) -> Result<(), GameError> {
        frame.chosen = unit.map(|unit| self.unit_reference(unit)).transpose()?;
        Ok(())
    }

    /// Reads only current terrain: matched neighbours never become water anchors.
    fn site_destination_filter_matches(&self, query: SiteDestinationQuery, cell: Cell) -> bool {
        match query.adjacent_to {
            None => true,
            Some(crate::ability::SiteTerrain::Water) => {
                self.surface_location_exists(cell)
                    && (self.is_water_site(cell)
                        || cell
                            .bordering(crate::board::JoinedEdges::default())
                            .into_iter()
                            .any(|neighbour| self.is_water_site(neighbour)))
            }
        }
    }

    pub(super) fn site_destination_cells(
        &self,
        query: SiteDestinationQuery,
        controller: Seat,
    ) -> Vec<Cell> {
        let anchor = self.position.players[seat_index(controller)]
            .avatar
            .location;
        let scope = match query.area {
            SiteDestinationArea::Realm => super::SiteCountScope::Realm,
            SiteDestinationArea::NearControllerAvatar => super::SiteCountScope::Nearby,
            // Validation admits this area only in a counted amount, read by `effect_quantity`.
            SiteDestinationArea::NearSource => return Vec::new(),
        };
        Cell::ALL
            .into_iter()
            .filter(|cell| {
                self.surface_location_exists(*cell)
                    && self.site_destination_filter_matches(query, *cell)
                    && Self::site_scope_contains(scope, anchor, *cell)
                    && match query.controller {
                        ControllerRelation::Any => true,
                        ControllerRelation::Allied => self.position.sites[cell.index()]
                            .as_ref()
                            .is_some_and(|site| site.controller == controller),
                        ControllerRelation::Enemy => self.position.sites[cell.index()]
                            .as_ref()
                            .is_some_and(|site| site.controller != controller),
                    }
            })
            .collect()
    }

    pub(super) fn capture_site_destination(
        &self,
        cell: Cell,
    ) -> Result<Option<SiteDestinationReference>, GameError> {
        match (
            &self.position.sites[cell.index()],
            &self.position.rubble[cell.index()],
        ) {
            (Some(_), Some(_)) => Err(GameError::IllegalAction),
            (Some(site), None) => Ok(Some(SiteDestinationReference::Card(
                RealmReference::from_card(&site.card),
            ))),
            (None, Some(instance_id)) => Ok(Some(SiteDestinationReference::Rubble {
                cell,
                instance_id: instance_id.clone(),
            })),
            (None, None) => Ok(None),
        }
    }

    pub(super) fn site_destination_cell(
        &self,
        reference: &SiteDestinationReference,
    ) -> Option<Cell> {
        match reference {
            SiteDestinationReference::Card(reference) => Cell::ALL.into_iter().find(|cell| {
                self.position.rubble[cell.index()].is_none()
                    && self.position.sites[cell.index()]
                        .as_ref()
                        .is_some_and(|site| reference.matches(&site.card))
            }),
            SiteDestinationReference::Rubble { cell, instance_id } => {
                (self.position.sites[cell.index()].is_none()
                    && self.position.rubble[cell.index()].as_ref() == Some(instance_id))
                .then_some(*cell)
            }
        }
    }

    pub(super) fn site_token_location_choices(
        &self,
        frame: &EffectFrame,
    ) -> Result<Vec<Location>, GameError> {
        let plan = frame.site_tokens.as_ref().ok_or(GameError::IllegalAction)?;
        let program = self
            .compiled_ability(frame.card_id, frame.entry)
            .ok_or(GameError::IllegalAction)?;
        let Some(Effect::SummonToken { destination, .. }) = program.effects.get(frame.cursor)
        else {
            return Err(GameError::IllegalAction);
        };
        let cells = if let TokenDestination::ChooseSite(query) = destination {
            if plan.next != 0 {
                return Ok(Vec::new());
            }
            self.site_destination_cells(*query, frame.source.controller)
        } else {
            plan.sites
                .get(plan.next)
                .and_then(|site| self.site_destination_cell(site))
                .into_iter()
                .collect()
        };
        Ok(cells
            .into_iter()
            .flat_map(|cell| {
                [Region::Surface, Region::Underground, Region::Underwater]
                    .into_iter()
                    .filter(move |region| self.location_exists_in_region(cell, *region))
                    .map(move |region| Location { cell, region })
            })
            .collect())
    }

    pub(super) fn resume_site_token_placement(
        &self,
        frame: &mut EffectFrame,
        location: Option<Location>,
    ) -> Result<(), GameError> {
        let plan = frame.site_tokens.as_mut().ok_or(GameError::IllegalAction)?;
        if plan.sites.is_empty() {
            if let Some(location) = location {
                let site = self
                    .capture_site_destination(location.cell)?
                    .ok_or(GameError::IllegalAction)?;
                plan.sites.push(site);
                plan.locations.push(Some(location));
            }
        } else {
            *plan
                .locations
                .get_mut(plan.next)
                .ok_or(GameError::IllegalAction)? = location;
        }
        plan.next += 1;
        Ok(())
    }

    pub(super) fn effect_frame_value(&self, frame: &EffectFrame) -> Value {
        let mut value = json!({
            "kind": "effect", "cardId": self.rules.cards[usize::from(frame.card_id.0)].id,
            "entry": match frame.entry { AbilityEntry::Magic => "magic", AbilityEntry::Genesis => "genesis", AbilityEntry::Entry => "entry", AbilityEntry::Activated => "activated", AbilityEntry::Deathrite => "deathrite", AbilityEntry::EntersPlace => "enters-place", AbilityEntry::Moment => "moment", AbilityEntry::Lent => "lent", AbilityEntry::EndOfControllerTurn => "end-of-controller-turn", AbilityEntry::StartOfControllerTurn => "start-of-controller-turn" },
            "cursor": frame.cursor, "started": frame.started,
            "declarationPending": frame.declaration_pending,
            "source": frame.source.value(),
            "chosen": frame.chosen.as_ref().map(RealmReference::value),
            "chosenLocation": frame.chosen_location,
            "tokenLocation": frame.token_location.as_ref().and_then(|choice| choice.location),
            "tokenLocationResolved": frame.token_location.is_some(),
            "target": frame.target.as_ref().map(|binding| json!({ "object": binding.reference.value(), "state": binding.state.as_str() })),
            "location": frame.location.as_ref().map(|binding| json!({ "location": binding.location, "site": binding.site.as_ref().map(RealmReference::value), "state": binding.state.as_str() })),
            "magic": frame.magic.as_ref().map(|card| self.card_value(card)),
        });
        if let Some(thresholds) = frame.banished_thresholds {
            value["banishedThresholds"] = json!(thresholds);
        }
        if let Some(card) = &frame.chosen_card {
            value["chosenCard"] = json!(card);
        }
        if let Some(site) = &frame.chosen_site {
            value["chosenSite"] = site.value();
        }
        if let Some(site) = &frame.held_site {
            value["heldSite"] = site.value();
        }
        if let Some(card) = &frame.held_card {
            value["heldCard"] = json!(card);
        }
        if let Some(seat) = frame.card_cemetery {
            value["cardCemetery"] = json!(seat);
        }
        if let Some(plan) = &frame.site_tokens {
            value["siteTokens"] = json!({"sites": plan.sites.iter().map(SiteDestinationReference::value).collect::<Vec<_>>(),
                "locations": plan.locations, "next": plan.next, "originStateVersion": plan.origin_state_version});
        }
        if let Some(shot) = frame.shot {
            value["shot"] = shot.value();
        }
        if let Some(rift) = frame.rift {
            value["rift"] = rift.value();
        }
        if let Some(snow) = &frame.snow {
            value["snow"] = snow.value();
        }
        if let Some(plan) = &frame.rearrangement {
            value["rearrangement"] = plan.value();
        }
        if !frame.used_directions.is_empty() {
            value["usedDirections"] = json!(frame.used_directions);
        }
        if let Some(flight) = &frame.flight {
            value["flight"] = flight.value();
        }
        if let Some(impact) = frame.impact {
            value["impact"] = json!(impact);
        }
        if frame.site_sacrificed {
            value["siteSacrificed"] = json!(true);
        }
        if frame.surfaced {
            value["surfaced"] = json!(true);
        }
        if !frame.entered_cells.is_empty() {
            value["enteredCells"] = json!(frame.entered_cells);
        }
        if let Some(pull) = &frame.pull {
            value["pull"] = pull.value();
        }
        if let Some((sites, spells)) = frame.draw_split {
            value["drawSplit"] = json!({"sites": sites, "spells": spells});
        }
        if let Some(cells) = &frame.replacing {
            value["replacing"] = json!(cells);
        }
        if !frame.bound_sets.is_empty() {
            value["boundUnitSets"] = json!(frame.bound_sets.iter().map(|(id, references)| json!({
                "id": id, "objects": references.iter().map(RealmReference::value).collect::<Vec<_>>()
            })).collect::<Vec<_>>());
        }
        if let Some(settlement) = frame.pending_settlement {
            value["pendingSettlement"] = json!(settlement.as_str());
        }
        value
    }
}
