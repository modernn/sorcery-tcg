//! Compact game setup and opening-hand decisions.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::ability::UnitKind;
use crate::action::{
    ActionDescriptor, CombatTarget, DeckZone, GenesisSpellChoice, GenesisTokenChoice,
    ProjectileDirection, RangedStepChoice, SummonPaymentMode, UnitTarget, compare_canonical,
    location_label,
};
use crate::board::{
    Cell, JoinedEdges, Location, LowerRegion, Region, SquareArea, translated_square_connecting,
};
use crate::canonical::{
    CanonicalError, IdentityHash, canonical_json, identity_hash, identity_hash_with_object_field,
};
use crate::contract::{LegalAction, Seat, opaque_action_id};
use crate::facts::{
    AlternativeSummonPayment, ArtifactEffect, ArtifactFacts, AuraEffect, AuraFacts, AvatarFacts,
    BasicMovementRestriction, CardFacts, DamagePrevention, DamageSourceFilter, Element, ElementSet,
    EndTurnStealth, FactError, MagicEffect, MagicFacts, MinionFacts, RequiredCastRegion,
    SiteCountController, SiteCountOccupant, SiteCountQuery, SiteCountScope, SiteEntryEffect,
    SiteEntryUsage, SiteFacts, Thresholds, parse_card_definition, validate_identifier,
};
use crate::prng::PrngState;

mod ability;
mod activated;
mod apply;
mod auras;
#[cfg(test)]
mod bearer_strike_tests;
mod choices;
mod collection;
mod combat;
mod continuous;
mod control;
mod damage;
mod damage_order;
#[cfg(test)]
mod damage_order_tests;
#[cfg(test)]
mod damage_replacement_tests;
mod deaths;
mod effect;
mod effect_strikes;
#[cfg(test)]
mod elemental_spellcaster_tests;
mod entering;
#[cfg(test)]
mod entry_equipment_tests;
mod fire_trails;
mod floods;
mod from_hand;
mod gaze;
mod held_spells;
mod legal_actions;
mod lent_abilities;
mod magic;
mod magic_choices;
mod modifiers;
mod moments;
mod movement;
mod one_card_rules;
mod outcome_log;
#[cfg(test)]
mod own_prevention_tests;
mod placement;
#[cfg(test)]
mod prevention_tests;
mod random_outcomes;
mod resolution;
#[cfg(test)]
mod resolution_tests;
mod riders;
mod routes;
mod selection;
mod shield;
#[cfg(test)]
mod site_affinity_tests;
#[cfg(test)]
mod site_entry_tests;
mod site_programs;
#[cfg(test)]
mod site_programs_tests;
mod site_transition;
mod sites;
mod spell_deals;
mod spellcast;
mod state_view;
mod static_suppression;
mod statics;
mod summon;
mod suppression;
#[expect(
    clippy::large_enum_variant,
    reason = "bounded in-flight site placements stay in the approved effect frame; trigger ownership is unchanged"
)]
mod trap_reuse;
mod trigger_order;
#[cfg(test)]
mod trigger_tests;
mod triggers;
mod turn_end;
#[cfg(test)]
mod turn_program_tests;
mod turn_programs;
mod turn_triggers;
mod units;
mod untap;
mod waters;
use ability::{CompiledAbilities, SelectionSpec, SpatialRelation};
use choices::PendingAbilityChoice;
use damage_order::{FightDamage, PendingDamageOrder, RangedDamage};
use effect::{AbilityEntry, EffectFrame, RealmReference};
use effect_strikes::EffectStrikes;
use modifiers::{TemporaryModifierKind, TemporaryModifiers};
pub(crate) use outcome_log::AppliedMove;
use outcome_log::{CauseTrace, OutcomeLog};
pub use outcome_log::{EventSource, MoveCauses, ProgramStep, StateChange};
use resolution::{SiteGenesisTail, TokenEntryContinuation};
use routes::PendingRoute;
use site_transition::SiteTransition;
use trigger_order::{TriggerBatch, TriggerIdentity, TriggerOrderStage, TriggerSource};
use triggers::{GenesisTrigger, PendingTriggerOrder};

/// Frozen public engine version bound into every admitted manifest.
pub const ENGINE_VERSION: &str = "sorcery-core-v1";
/// The most cards a collection may hold.
const MAX_COLLECTION_CARDS: usize = 10;
const MAX_DECK_CARDS: usize = 200;
const CHAIN_MAGIC_DAMAGE: u16 = 2;
const CHAIN_MAGIC_EXTRA_TARGET_MANA: u64 = 2;
const ARTIFACT_ROLL_DAMAGE_AMOUNT: u8 = 4;
/// The one air affinity `flyToNearbyVoidOncePerTurnAtAirThreshold` is admitted with.
const SITE_FLIGHT_AIR_THRESHOLD: u64 = 3;
/// Controller turns a conjured Aura survives before it is dispelled.
const AURA_CONTROLLER_TURNS: u8 = 3;

/// Immutable manifest facts shared by cloned game positions.
#[derive(Debug)]
pub struct RulesContext {
    authority_hash: IdentityHash,
    cards: Box<[CardDefinition]>,
    canonical_cards_json: String,
    /// Whether any card controls minions continuously, so arrivals are kept in order.
    has_continuous_control: bool,
    /// Whether any minion floods the site it is at, so their ages are kept.
    has_affinity_suppression: bool,
    /// Whether any continuous effect silences or disables minions, or sites, or strips a mark.
    suppressors: static_suppression::Suppressors,
    has_continuous_flood: bool,
    has_nearby_damage_prevention: bool,
    has_place_entry: bool,
    /// Whether any card has an ability that triggers when something happens.
    has_moments: bool,
    /// Whether any card lends units an ability.
    has_lent_abilities: bool,
    has_site_entry_effects: bool,
    first_seat: Seat,
    manifest_id: IdentityHash,
    seed: u32,
}

/// Cloneable dynamic game data used by speculative branches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    active_seat: Seat,
    /// Every minion in the realm in the order it entered, kept only for continuous control.
    arrivals: Vec<control::Arrival>,
    flood_sources: Vec<floods::FloodSource>,
    artifacts: Vec<ArtifactPosition>,
    auras: Vec<AuraPosition>,
    /// Minions with an ability for surviving it that the open group of damage has hurt. Empty
    /// between groups, so no pause ever sees it filled.
    damage_to_recover: Vec<IdentityHash>,
    decision_seat: Seat,
    immobile_areas: Vec<ImmobileArea>,
    pending_basic_movement: PendingField<PendingBasicMovement>,
    pending_cemetery_summon: Option<PendingCemeterySummon>,
    pending_discard_cards: Option<PendingDiscardCards>,
    pending_filtered_site_play: Option<PendingFilteredSitePlay>,
    /// Minions that lose Stealth once the spells they cast have resolved.
    unresolved_casters: Vec<effect::RealmReference>,
    pending_artifact_entry: Option<Box<PendingArtifactEntry>>,
    pending_chain_magic: PendingField<PendingChainMagic>,
    pending_combat: Option<PendingCombat>,
    pending_deathrites: Option<PendingDeathrites>,
    pending_trigger_order: Option<Box<PendingTriggerOrder>>,
    pending_ability_choice: Option<Box<PendingAbilityChoice>>,
    pending_damage_order: Option<Box<PendingDamageOrder>>,
    pending_genesis_spell: PendingField<PendingGenesisSpell>,
    pending_genesis_spell_order: PendingField<PendingGenesisSpellOrder>,
    pending_genesis_token: PendingField<PendingGenesisToken>,
    /// A program that goes on once a site it played has its Genesis answer.
    after_genesis_answer: Option<Box<ResolutionContinuation>>,
    pending_end_turn_aura: Option<PendingEndTurnAura>,
    /// Set while start- or end-of-turn triggers resolve, when any card has an authored one.
    turn_programs: Option<TurnPrograms>,
    pending_player_controllers: [Option<PendingPlayerControl>; 2],
    pending_random_outcome: Option<PendingRandomOutcome>,
    pending_ranged_step: PendingField<PendingRangedStep>,
    pending_route: Option<PendingRoute>,
    pending_start_turn: Option<PendingStartTurn>,
    phase: Phase,
    /// Places that a minion with an ability for entering them has entered.
    place_entries: Vec<entering::PlaceEntry>,
    players: [PlayerPosition; 2],
    prng: PrngState,
    rubble: [Option<IdentityHash>; 20],
    /// Sites that used their once-per-turn ability this turn.
    site_activations: Vec<RealmReference>,
    /// Traps that were sprung and lie face up since.
    sprung_traps: Vec<RealmReference>,
    /// Units that burn what they leave behind this turn.
    fire_trails: Vec<fire_trails::FireTrail>,
    /// Sites with a minion form that entered this turn: that form will have summoning sickness.
    new_form_sites: Vec<RealmReference>,
    site_entry_uses: Vec<RealmReference>,
    site_floods: Vec<floods::SiteFlood>,
    /// Squares near which units are dealt more damage this turn.
    damage_raises: Vec<DamageRaise>,
    /// Sites units move between this turn as if they were adjacent.
    site_links: Vec<SiteLink>,
    affinity_grants: Vec<AffinityGrant>,
    dearer_turns: Vec<DearerTurn>,
    /// Sites an ability silenced or disabled.
    site_marks: Vec<suppression::SiteMark>,
    /// Who is at rest and who is disabled by a gaze, in games that have one.
    gazes: Option<gaze::Gazes>,
    /// Sites near which a player's units are affected only by units.
    unit_shields: Vec<shield::UnitShield>,
    /// Minions disabled while another card is in the realm.
    held_minions: Vec<suppression::HeldMinion>,
    /// Units carried by other units.
    riders: Vec<riders::Rider>,
    /// Spells that wait for the one minion that may cast them.
    held_spells: Vec<held_spells::HeldSpell>,
    /// Triggers that go once the action that set them off is over.
    waiting_moments: Vec<effect::EffectFrame>,
    /// Who drew a card whose triggers could not be worked out yet.
    drawn_by: Vec<Seat>,
    /// What happened on which turn, kept only while some card asks.
    moments: statics::Moments,
    /// Magic that is banished as soon as it reaches a cemetery.
    banished_when_spent: Vec<IdentityHash>,
    /// The cast from the collection offered now, or on its way.
    collection_cast: Option<collection::CollectionCast>,
    trap_reuse: Option<trap_reuse::TrapReuse>,
    sites: [Option<SitePosition>; 20],
    state_version: u64,
    temporary_controls: Vec<TemporaryControl>,
    terminal: Option<TerminalResult>,
    turn_controller: Option<Seat>,
    turn_number: u64,
    units: Vec<UnitPosition>,
    /// Triggers of the last step that have not started yet.
    waiting_entries: Vec<triggers::GenesisTrigger>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingPlayerControl {
    controller: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TemporaryControl {
    expiry: TemporaryControlExpiry,
    instance_id: IdentityHash,
    revert_to: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TemporaryControlExpiry {
    EndPhase,
    UntilSourceLeaves,
    UntilStealthLost,
}

/// Public information required by a deterministic policy for one acting seat.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SeatObservation {
    air_thresholds_cast_this_turn: u16,
    atlas_remaining: usize,
    enemy_avatar: Location,
    /// Observer-controlled Avatar and minion identities that currently have a
    /// temporary power source. Identities are public realm objects.
    powered_unit_instance_ids: Vec<IdentityHash>,
    seat: Seat,
    spellbook_remaining: usize,
}

impl SeatObservation {
    /// Returns the public Air-threshold count available to Sparkmage this turn.
    #[must_use]
    pub const fn air_thresholds_cast_this_turn(&self) -> u16 {
        self.air_thresholds_cast_this_turn
    }

    /// Returns the observing seat.
    #[must_use]
    pub const fn seat(&self) -> Seat {
        self.seat
    }

    /// Returns the observing player's remaining Atlas count.
    #[must_use]
    pub const fn atlas_remaining(&self) -> usize {
        self.atlas_remaining
    }

    /// Returns the observing player's remaining Spellbook count.
    #[must_use]
    pub const fn spellbook_remaining(&self) -> usize {
        self.spellbook_remaining
    }

    /// Returns the opposing Avatar's public surface location.
    #[must_use]
    pub const fn enemy_avatar(&self) -> Location {
        self.enemy_avatar
    }

    /// Returns observer-controlled units that currently have temporary power.
    #[must_use]
    pub fn powered_unit_instance_ids(&self) -> &[IdentityHash] {
        &self.powered_unit_instance_ids
    }
}

#[cfg(test)]
impl SeatObservation {
    pub(crate) fn for_test(
        seat: Seat,
        enemy_avatar: Location,
        powered_unit_instance_ids: Vec<IdentityHash>,
        air_thresholds_cast_this_turn: u16,
    ) -> Self {
        Self {
            air_thresholds_cast_this_turn,
            atlas_remaining: 0,
            enemy_avatar,
            powered_unit_instance_ids,
            seat,
            spellbook_remaining: 0,
        }
    }
}

/// A game with immutable rules and independently cloneable dynamic state.
#[derive(Clone, Debug)]
pub struct Game {
    initial_random_draws: Arc<[EngineRandomDraw]>,
    rules: Arc<RulesContext>,
    position: Position,
    /// Random draws of programs in the action being applied, until it records them.
    program_draws: Vec<EngineRandomDraw>,
}

/// One authoritative setup PRNG draw with its accepted domain and state hashes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineRandomDraw {
    domain: RandomDomain,
    draw_sequence: u64,
    post_prng_state_hash: IdentityHash,
    pre_prng_state_hash: IdentityHash,
    purpose: String,
    result: u32,
}

impl EngineRandomDraw {
    const fn sequence(&self) -> u64 {
        self.draw_sequence
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RandomDomain {
    accepted: bool,
    exclusive_maximum: usize,
    kind: &'static str,
}

/// A typed action issued for one exact game position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IssuedAction {
    descriptor: ActionDescriptor,
    label: String,
    seat: Seat,
    state_version: u64,
}

/// The setup or opening-hand request was invalid.
#[derive(Debug)]
pub enum GameError {
    /// Canonical serialization or hashing failed.
    Canonical(CanonicalError),
    /// JSON could not be decoded.
    Json(serde_json::Error),
    /// A card rule fact violated the supported contract.
    Fact(FactError),
    /// The manifest violated the frozen game contract.
    InvalidManifest(String),
    /// A known rule fact has not yet been admitted by this Rust slice.
    UnsupportedManifestFact(String),
    /// A legal action exercises a rule interaction the engine cannot yet resolve.
    UnsupportedMechanic(String),
    /// The action was not issued for the current position.
    IllegalAction,
}

impl fmt::Display for GameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canonical(error) => error.fmt(formatter),
            Self::Json(error) => error.fmt(formatter),
            Self::Fact(error) => error.fmt(formatter),
            Self::InvalidManifest(message) => formatter.write_str(message),
            Self::UnsupportedManifestFact(field) => {
                write!(
                    formatter,
                    "manifest fact is not yet supported by Rust: {field}"
                )
            }
            Self::UnsupportedMechanic(mechanic) => {
                write!(
                    formatter,
                    "exercised rule mechanic is not yet supported: {mechanic}"
                )
            }
            Self::IllegalAction => formatter.write_str("action is not legal here"),
        }
    }
}

impl Error for GameError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Canonical(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Fact(error) => Some(error),
            Self::InvalidManifest(_)
            | Self::UnsupportedManifestFact(_)
            | Self::UnsupportedMechanic(_)
            | Self::IllegalAction => None,
        }
    }
}

impl From<CanonicalError> for GameError {
    fn from(error: CanonicalError) -> Self {
        Self::Canonical(error)
    }
}

impl From<serde_json::Error> for GameError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<FactError> for GameError {
    fn from(error: FactError) -> Self {
        Self::Fact(error)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    authority: Authority,
    cards: BTreeMap<String, Value>,
    decks: Decks,
    engine_version: String,
    first_seat: Seat,
    #[serde(rename = "manifestId")]
    identity: IdentityHash,
    schema_version: u8,
    seed: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Authority {
    content_hash: IdentityHash,
    mode: AuthorityMode,
    revision_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum AuthorityMode {
    PrivateLocal,
    Synthetic,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decks {
    north: Deck,
    south: Deck,
}

impl Decks {
    fn get(&self, seat: Seat) -> &Deck {
        match seat {
            Seat::North => &self.north,
            Seat::South => &self.south,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Deck {
    atlas: Vec<String>,
    avatar: String,
    /// Spells outside the decks, which only a card can reach.
    #[serde(default)]
    collection: Vec<String>,
    spellbook: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CardId(u16);

#[derive(Debug)]
struct CardDefinition {
    abilities: CompiledAbilities,
    definition_hash: IdentityHash,
    facts: CardFacts,
    id: String,
    value: Value,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CardKind {
    Artifact,
    Aura,
    Avatar,
    Magic,
    Minion,
    Site,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CardSource {
    Atlas,
    Avatar,
    Collection,
    Spellbook,
    Token,
}

impl CardSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Atlas => "atlas",
            Self::Avatar => "avatar",
            Self::Collection => "collection",
            Self::Spellbook => "spellbook",
            Self::Token => "token",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CardInstance {
    card_id: CardId,
    instance_id: IdentityHash,
    owner: Seat,
    realm_entry: u64,
    source: CardSource,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AvatarPosition {
    card: CardInstance,
    death_door_turn: Option<u64>,
    last_activated_turn: Option<u64>,
    last_dropped_artifacts_turn: Option<u64>,
    last_interacted_turn: Option<u64>,
    last_picked_up_artifacts_turn: Option<u64>,
    life: u16,
    /// Its most life, once something other than the card says so.
    life_limit: Option<u16>,
    /// Power it has gained for good.
    lasting_power: u16,
    location: Cell,
    tapped: bool,
    temporary_modifiers: TemporaryModifiers,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PlayerPosition {
    air_thresholds_cast_this_turn: Option<u16>,
    cast_minions_up_to_power_two_to_any_site_turn: Option<u64>,
    atlas: Vec<CardInstance>,
    avatar: AvatarPosition,
    cemetery: Vec<CardInstance>,
    /// What is left of the collection, in the order of the deck list.
    collection: Vec<CardInstance>,
    domain_established: bool,
    hand_atlas: Vec<CardInstance>,
    hand_spellbook: Vec<CardInstance>,
    mana: u16,
    /// Mana already spent this turn beyond what the player still has available, after a
    /// site that supplied it left their control. New mana pays this off first.
    mana_deficit: u16,
    /// Mana this turn that units and artifacts provide, already part of what is available.
    provided_mana: u16,
    mulligan_complete: bool,
    spellbook: Vec<CardInstance>,
}

impl PlayerPosition {
    /// Adds mana, paying off any deficit first.
    ///
    /// Mana is what the player has available now against what they have spent this turn
    /// (October 2026 rulebook, pp. 17 and 34), so mana gained after a loss first covers what
    /// was already spent.
    fn gain_mana(&mut self, amount: u16) -> Result<(), GameError> {
        let repaid = amount.min(self.mana_deficit);
        self.mana_deficit -= repaid;
        self.mana = self
            .mana
            .checked_add(amount - repaid)
            .ok_or(GameError::IllegalAction)?;
        Ok(())
    }

    /// Removes mana that a departed source was supplying this turn. Whatever was already
    /// spent becomes a deficit.
    fn lose_mana(&mut self, amount: u16) -> Result<(), GameError> {
        let taken = amount.min(self.mana);
        self.mana -= taken;
        self.mana_deficit = self
            .mana_deficit
            .checked_add(amount - taken)
            .ok_or(GameError::IllegalAction)?;
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SitePosition {
    card: CardInstance,
    controller: Seat,
    /// Turn on which this site last flew, so flight stays once per turn.
    last_flight_turn: Option<u64>,
    /// One-shot Ward: the next targeted destroy or return consumes this mark.
    warded: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "named dynamic flags preserve distinct authoritative unit state"
)]
struct UnitPosition {
    card: CardInstance,
    carried_lance_count: u8,
    controller: Seat,
    damage: u16,
    death_marked: bool,
    disable_effects: Vec<DisableEffect>,
    disabled_until_damaged: bool,
    last_activated_turn: Option<u64>,
    /// The last turn this was dealt damage or would have been, if its card asks.
    last_damaged_turn: Option<u64>,
    last_dropped_artifacts_turn: Option<u64>,
    last_interacted_turn: Option<u64>,
    last_picked_up_artifacts_turn: Option<u64>,
    location: Cell,
    occupied_cells: Option<SquareArea>,
    /// It covers every outer square, whatever `location` says.
    rings_realm: bool,
    /// Voidwalk borrowed from a Planar Gate, kept only while the unit stays in the void.
    planar_gate_voidwalk: bool,
    region: Region,
    skips_next_untap: bool,
    stealthed: bool,
    summoning_sickness: bool,
    tapped: bool,
    temporary_modifiers: TemporaryModifiers,
    warded: bool,
}

/// The card-derived facts a freshly summoned minion needs before it becomes a realm unit.
struct SummonPlacement {
    card: CardInstance,
    controller: Seat,
    lance_count: u8,
    location: Cell,
    occupied_cells: Option<SquareArea>,
    region: Region,
    stealthed: bool,
    warded: bool,
}

impl SummonPlacement {
    fn into_unit(self) -> UnitPosition {
        UnitPosition {
            card: self.card,
            carried_lance_count: self.lance_count,
            controller: self.controller,
            damage: 0,
            death_marked: false,
            disable_effects: Vec::new(),
            disabled_until_damaged: false,
            last_activated_turn: None,
            last_damaged_turn: None,
            last_dropped_artifacts_turn: None,
            last_interacted_turn: None,
            last_picked_up_artifacts_turn: None,
            location: self.location,
            occupied_cells: self.occupied_cells,
            rings_realm: false,
            planar_gate_voidwalk: false,
            region: self.region,
            skips_next_untap: false,
            stealthed: self.stealthed,
            summoning_sickness: true,
            tapped: false,
            temporary_modifiers: TemporaryModifiers::new(),
            warded: self.warded,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DisableEffect {
    expires_at_seat: Seat,
    /// It has run out and lasts only because of the site the minion is on.
    overstayed: bool,
    source_instance_id: IdentityHash,
}

/// Where a realm Artifact currently sits: carried by one unit, or loose in the realm.
///
/// An oversized bearer carries the Artifact at one exact cell of its footprint.
#[derive(Clone, Debug, Eq, PartialEq)]
enum ArtifactPlacement {
    Carried {
        bearer: UnitTarget,
        cell: Option<Cell>,
    },
    Loose {
        location: Cell,
        region: Region,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ArtifactPosition {
    card: CardInstance,
    placement: ArtifactPlacement,
}

impl ArtifactPosition {
    /// The bearer carrying this Artifact, when it is not lying loose in the realm.
    const fn bearer(&self) -> Option<&UnitTarget> {
        match &self.placement {
            ArtifactPlacement::Carried { bearer, .. } => Some(bearer),
            ArtifactPlacement::Loose { .. } => None,
        }
    }

    fn carried_by(&self, kind: UnitKind, seat: Seat, instance_id: &IdentityHash) -> bool {
        self.bearer().is_some_and(|bearer| {
            unit_target_kind(bearer) == kind
                && bearer.seat() == seat
                && bearer.instance_id() == instance_id
        })
    }
}

/// The turns a unit last used its once-per-turn Artifact interactions on.
#[derive(Clone, Copy)]
struct UnitTurns {
    dropped_artifacts: Option<u64>,
    interacted: Option<u64>,
    picked_up_artifacts: Option<u64>,
}

const fn unit_target_kind(target: &UnitTarget) -> UnitKind {
    match target {
        UnitTarget::Avatar { .. } => UnitKind::Avatar,
        UnitTarget::Minion { .. } => UnitKind::Minion,
    }
}

/// The damage a card discarded as payload deals: its printed mana cost, and nothing for a site.
///
/// Authority mana costs are far below the damage width, and a cost that did reach it would already
/// exceed every printed defense, so the saturating conversion cannot change an outcome.
fn payload_damage_amount(card: &CardDefinition) -> Result<u16, GameError> {
    let mana_cost = match &card.facts {
        CardFacts::Artifact(facts) => facts.mana_cost.ok_or(GameError::IllegalAction)?,
        CardFacts::Aura(facts) => facts.mana_cost,
        CardFacts::Magic(facts) => facts.mana_cost,
        CardFacts::Minion(facts) => facts.mana_cost.ok_or(GameError::IllegalAction)?,
        CardFacts::Site(_) => 0,
        CardFacts::Avatar(_) => return Err(GameError::IllegalAction),
    };
    Ok(u16::try_from(mana_cost).unwrap_or(u16::MAX))
}

/// A realm area whose occupants cannot depart while it stands.
///
/// A seated expiry lifts the area at the start of that seat's next turn; an area without one is
/// lifted by whatever conjured it, and is dispelled with that source.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ImmobileArea {
    cells: BTreeSet<Cell>,
    expires_at_seat: Option<Seat>,
    /// Whether the area holds only minions standing on a site outside the void.
    minions_at_sites_only: bool,
    source_instance_id: IdentityHash,
    /// Whether the area also grounds the Airborne minions it holds.
    suppresses_airborne: bool,
}

/// Squares whose sites count as adjacent this turn when a unit moves.
#[derive(Clone, Debug, Eq, PartialEq)]
struct SiteLink {
    cells: Vec<Cell>,
    /// Whose units, or everyone's.
    seat: Option<Seat>,
    source_instance_id: IdentityHash,
}

/// On this turn this player's spells cost more.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DearerTurn {
    seat: Seat,
    turn: u64,
    amount: u8,
}

/// Thresholds a site also provides until the turn ends.
#[derive(Clone, Debug, Eq, PartialEq)]
struct AffinityGrant {
    site_instance_id: IdentityHash,
    elements: Box<[crate::facts::Element]>,
}

/// Each damage dealt this turn to a unit nearby this square is raised.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DamageRaise {
    cell: Cell,
    amount: u8,
    source_instance_id: IdentityHash,
}

/// One conjured Aura, the canonical area it covers, and the controller turns it has survived.
#[derive(Clone, Debug, Eq, PartialEq)]
struct AuraPosition {
    card: CardInstance,
    cells: Vec<Cell>,
    controller: Seat,
    turn_counters: u8,
    visited_cells: BTreeSet<Cell>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OwnCemeteryReturn {
    Artifact,
    Aura,
    Magic,
    Minion,
    Site,
}

impl OwnCemeteryReturn {
    const fn event(self) -> &'static str {
        match self {
            Self::Artifact => "artifact-returned-to-hand",
            Self::Aura => "aura-returned-to-hand",
            Self::Magic => "magic-returned-to-hand",
            Self::Minion => "minion-returned-to-hand",
            Self::Site => "site-returned-to-hand",
        }
    }

    const fn matches(self, facts: &CardFacts) -> bool {
        matches!(
            (self, facts),
            (Self::Artifact, CardFacts::Artifact(_))
                | (Self::Aura, CardFacts::Aura(_))
                | (Self::Magic, CardFacts::Magic(_))
                | (Self::Minion, CardFacts::Minion(_))
                | (Self::Site, CardFacts::Site(_))
        )
    }

    const fn zone(self) -> DeckZone {
        match self {
            Self::Site => DeckZone::Atlas,
            Self::Artifact | Self::Aura | Self::Magic | Self::Minion => DeckZone::Spellbook,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct MagicChoice {
    ally: Option<UnitTarget>,
    ally_destination: Option<Location>,
    ally_destination_cells: Option<SquareArea>,
    ally_strike_location: Option<Location>,
    cemetery_minion_instance_id: Option<IdentityHash>,
    cemetery_card_instance_ids: Vec<IdentityHash>,
    discard_card_instance_id: Option<IdentityHash>,
    discard_site_instance_id: Option<IdentityHash>,
    draw_zone: Option<DeckZone>,
    target: Option<UnitTarget>,
    target_artifact_instance_id: Option<IdentityHash>,
    target_aura_instance_id: Option<IdentityHash>,
    target_location: Option<Location>,
    target_site_instance_id: Option<IdentityHash>,
    tempted_destination: Option<Location>,
    tempted_enemy: Option<UnitTarget>,
}

/// A spatial cohort, independent of whether an ability explicitly targets its members.
#[derive(Clone, Copy)]
struct UnitQuery<'a> {
    region: Option<Region>,
    cells: Option<&'a [Cell]>,
    kind: Option<UnitKind>,
    controller: Option<Seat>,
    exclude: Option<&'a IdentityHash>,
}

/// What started a fight. Only an attack makes one side the attacker and the other its defenders,
/// for abilities that work while attacking or defending.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FightOrigin {
    Attack,
    Effect,
    Intercept,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingCombat {
    allocations: Vec<StrikeAllocation>,
    attacker_instance_id: IdentityHash,
    attacker_kind: UnitKind,
    attacking_seat: Seat,
    cell: Cell,
    combatants: Vec<UnitTarget>,
    defenders: Vec<UnitTarget>,
    origin: FightOrigin,
    original_target: Option<CombatTarget>,
    region: Region,
    /// Opponents that already struck first, once that window is over.
    struck_first: Vec<IdentityHash>,
    target_removed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BasicMovementPurpose {
    Defend,
    MoveAndAttack,
}

impl BasicMovementPurpose {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Defend => "defend",
            Self::MoveAndAttack => "move-and-attack",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingBasicMovement {
    path: Vec<Location>,
    path_index: usize,
    purpose: BasicMovementPurpose,
    ranged_strike_used: bool,
    seat: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingRangedStep {
    seat: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingChainMagic {
    card_id: CardId,
    card_instance_id: IdentityHash,
    caster_instance_id: IdentityHash,
    discard_card_instance_id: Option<IdentityHash>,
    seat: Seat,
    targets: Vec<UnitTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingDeathriteSource {
    controller: Seat,
    current_power: u16,
    instance_id: IdentityHash,
    lethal: bool,
    unit: UnitPosition,
}

type PendingDeathriteBatch = TriggerBatch<PendingDeathriteSource>;

impl TriggerSource for PendingDeathriteSource {
    fn identity(&self) -> TriggerIdentity<'_> {
        TriggerIdentity {
            controller: self.controller,
            trigger_instance_id: &self.instance_id,
            source_instance_id: &self.instance_id,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingDeathrites {
    /// Source of the one Deathrite program now resolving, which may be paused on a choice.
    resolving: Option<RealmReference>,
    batches: Vec<PendingDeathriteBatch>,
    continuation: Option<ResolutionContinuation>,
    marked: Vec<RealmReference>,
    deck_losers: Vec<Seat>,
    deferred_magic_resolved: Option<DeferredMagicResolved>,
    defeated_avatars: Vec<Seat>,
    return_decision_seat: Seat,
    return_phase: Phase,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DeferredMagicResolved {
    card_id: CardId,
    instance_id: IdentityHash,
    owner: Seat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingRandomOutcome {
    action: ActionDescriptor,
    outcome_instance_ids: Vec<IdentityHash>,
    seat: Seat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EndTurnAuraStage {
    Move,
    Random,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingEndTurnAura {
    aura_instance_id: IdentityHash,
    ending_seat: Seat,
    outcome_instance_ids: Option<Vec<IdentityHash>>,
    remaining_aura_instance_ids: Vec<IdentityHash>,
    seat: Seat,
    stage: EndTurnAuraStage,
    /// Whether the Aura resolves from the ordered end-of-turn batch.
    batched: bool,
    /// The rest of that batch, resumed after the move.
    after: Option<ResolutionContinuation>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingStartTurn {
    remaining_trigger_instance_ids: Vec<IdentityHash>,
    seat: Seat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RandomSiteOrVoidDestination {
    location: Location,
    cells: Option<SquareArea>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LuckyRandomRequest {
    candidate_instance_ids: Vec<IdentityHash>,
    domain_kind: &'static str,
    purpose: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EndTurnContinuation {
    remaining_instance_ids: Vec<IdentityHash>,
    seat: Seat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TurnBoundary {
    Start,
    End,
}

impl TurnBoundary {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    const fn entry(self) -> AbilityEntry {
        match self {
            Self::Start => AbilityEntry::StartOfControllerTurn,
            Self::End => AbilityEntry::EndOfControllerTurn,
        }
    }
}

/// What a wandering Aura does once its damage and the deaths it caused finish: it moves, or is
/// dispelled with nowhere left to go.
#[derive(Clone, Debug, Eq, PartialEq)]
struct EndTurnAuraDispel {
    aura_instance_id: IdentityHash,
    ending_seat: Seat,
    remaining_aura_instance_ids: Vec<IdentityHash>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TurnPrograms {
    boundary: TurnBoundary,
    /// Sources whose authored ability was live when the turn reached the boundary.
    sources: Vec<RealmReference>,
    /// Whether an authored batch is resolving, so an uncompiled trigger cannot join.
    batched: bool,
    /// Whether every program on the batch comes from older card facts. Triggers that are not
    /// programs yet then keep their fixed slots around the batch.
    fixed_slots: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EndTurnStartContinuation {
    expired_disable_effects: Vec<(IdentityHash, Seat, IdentityHash)>,
    seat: Seat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SiteGenesisContinuation {
    card_id: CardId,
    card_instance_id: IdentityHash,
    cell: Cell,
    create_rubble_at: Option<Cell>,
    defer_token: bool,
    from_top_atlas: bool,
    genesis_gain_mana: Option<u8>,
    genesis_spell_draw_count: usize,
    genesis_token_choice: Option<GenesisTokenChoice>,
    origin_state_version: u64,
    seat: Seat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PaidSummonContinuation {
    caster: UnitTarget,
    mana_paid: u16,
    sacrificed_minion_instance_ids: Vec<IdentityHash>,
    unit: UnitPosition,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ResolutionContinuation {
    Blink(BlinkContinuation),
    DragProjectile(DragProjectileContinuation),
    EndTurn(EndTurnContinuation),
    /// Every end-of-turn program of the ending turn has resolved.
    EndTurnProgramsComplete {
        seat: Seat,
    },
    EndTurnAuraDispel(EndTurnAuraDispel),
    EndTurnStart(EndTurnStartContinuation),
    /// Every start-of-turn program of the starting turn has resolved.
    StartTurnProgramsComplete,
    Effect(Box<EffectFrame>),
    FirstStrike(FirstStrikeContinuation),
    LeapAttack(LeapAttackContinuation),
    PaidSummon(PaidSummonContinuation),
    Sequence(Vec<Self>),
    TriggerBatch(Box<PendingTriggerOrder>),
    Genesis(GenesisTrigger),
    LegacyGenesisTail {
        source: RealmReference,
        card_id: CardId,
        seat: Seat,
    },
    SiteGenesis(SiteGenesisContinuation),
    SiteGenesisTail(SiteGenesisTail),
    StartTurnTriggerComplete {
        source_instance_id: IdentityHash,
    },
    TokenEntries(Vec<TokenEntryContinuation>),
    EntryGenesis {
        sources: Vec<(Seat, effect::RealmReference, CardId)>,
        settle_regions: bool,
    },
    MagicResolved {
        resolution: DeferredMagicResolved,
        held_card: Option<CardInstance>,
    },
}

/// The private draw Blink still owes its caster once interrupting Deathrites finish.
#[derive(Clone, Debug, Eq, PartialEq)]
struct BlinkContinuation {
    card_id: String,
    instance_id: IdentityHash,
    owner: Seat,
    seat: Seat,
    zone: DeckZone,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DragProjectileContinuation {
    fight_on_arrival: bool,
    path: Vec<Location>,
    path_index: usize,
    shooter: UnitTarget,
    target: UnitTarget,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LeapAttackContinuation {
    ally: UnitTarget,
    card_id: String,
    instance_id: IdentityHash,
    owner: Seat,
    strike_location: Location,
}

#[derive(Clone, Copy)]
struct LeapAttackRequest<'a> {
    ally: &'a UnitTarget,
    card_id: &'a str,
    card_instance_id: &'a IdentityHash,
    destination: Location,
    owner: Seat,
    seat: Seat,
    strike_location: Option<Location>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FirstStrikeContinuation {
    attacker_struck: bool,
    first_combatant_instance_ids: Vec<IdentityHash>,
    pending: PendingCombat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StrikeAllocation {
    amount: u16,
    target_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingGenesisToken {
    cell: Cell,
    seat: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingGenesisSpell {
    seat: Seat,
    source_instance_id: IdentityHash,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingGenesisSpellOrder {
    count: u8,
    seat: Seat,
    source_instance_id: IdentityHash,
}

/// The targeted player's remaining Storyline discards after a Magic pays and announces.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingDiscardCards {
    remaining: u8,
    seat: Seat,
    source_card_id: String,
    source_instance_id: IdentityHash,
    source_owner: Seat,
}

/// Extra land or water site play after a successful Atlas draw.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingFilteredSitePlay {
    seat: Seat,
    source_card_id: CardId,
    source_instance_id: IdentityHash,
    source_owner: Seat,
    water: bool,
}

/// An Artifact being cast, unpaid until the opponent says where it enters.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingArtifactEntry {
    seat: Seat,
    cast: ActionDescriptor,
}

/// The free placement a cemetery summon owes after its public random selection.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingCemeterySummon {
    card_instance_id: IdentityHash,
    card_owner: Seat,
    caster_instance_id: IdentityHash,
    seat: Seat,
    source_magic_card_id: CardId,
    source_magic_instance_id: IdentityHash,
    source_magic_owner: Seat,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PendingField<T> {
    Absent,
    Pending(T),
    Resolved,
}

impl<T> PendingField<T> {
    const fn as_pending(&self) -> Option<&T> {
        match self {
            Self::Pending(value) => Some(value),
            Self::Absent | Self::Resolved => None,
        }
    }

    fn as_pending_mut(&mut self) -> Option<&mut T> {
        match self {
            Self::Pending(value) => Some(value),
            Self::Absent | Self::Resolved => None,
        }
    }

    const fn is_pending(&self) -> bool {
        matches!(self, Self::Pending(_))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    AbilityChoice,
    DamageOrder,
    Allocate,
    Attack,
    CemeterySummon,
    ChainMagic,
    TriggerOrder,
    Defend,
    DiscardCard,
    Draw,
    EndTurnAura,
    FilteredSitePlay,
    ArtifactEntry,
    Genesis,
    Intercept,
    Main,
    Movement,
    Mulligan,
    RandomChoice,
    RangedStep,
    Route,
    StartTurn,
    Terminal,
}

/// Later-timestamp Flood / Drought / Fate overlay on one played site.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SiteWaterOverlay {
    Drought,
    Fate,
    Flooded,
    None,
    Printed,
}

enum FateSubmerge {
    Artifact {
        cell: Cell,
        instance_id: IdentityHash,
        owner: Seat,
    },
    Minion {
        cell: Cell,
        instance_id: IdentityHash,
        seat: Seat,
    },
}

impl Phase {
    const fn as_str(self) -> &'static str {
        match self {
            Self::AbilityChoice => "ability-choice",
            Self::DamageOrder => "damage-order",
            Self::Allocate => "allocate",
            Self::Attack => "attack",
            Self::CemeterySummon => "cemetery-summon",
            Self::ChainMagic => "chain-magic",
            Self::TriggerOrder => "trigger-order",
            Self::Defend => "defend",
            Self::DiscardCard => "discard-card",
            Self::Draw => "draw",
            Self::EndTurnAura => "end-turn-aura",
            Self::FilteredSitePlay => "filtered-site-play",
            Self::ArtifactEntry => "artifact-entry",
            Self::Genesis => "genesis",
            Self::Intercept => "intercept",
            Self::Main => "main",
            Self::Movement => "movement",
            Self::Mulligan => "mulligan",
            Self::RandomChoice => "random-choice",
            Self::RangedStep => "ranged-step",
            Self::Route => "route",
            Self::StartTurn => "start-turn",
            Self::Terminal => "terminal",
        }
    }
}

/// The public result of a finished authoritative game.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GameOutcome {
    /// Both Avatars were defeated by one simultaneous damage batch.
    Draw,
    /// Exactly one seat won the game.
    Win { loser: Seat, winner: Seat },
}

/// Why an authoritative game finished.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GameEndReason {
    /// Exactly one Avatar was defeated.
    AvatarDefeated,
    /// A player attempted to draw from an empty deck.
    DeckEmpty,
    /// Both Avatars were defeated by one simultaneous damage batch.
    SimultaneousAvatarDefeat,
    /// Both players lost through a combined Avatar/deck defeat batch.
    SimultaneousDefeat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalResult {
    Draw {
        reason: DrawReason,
    },
    Win {
        loser: Seat,
        reason: WinReason,
        winner: Seat,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DrawReason {
    SimultaneousAvatarDefeat,
    SimultaneousDefeat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WinReason {
    AvatarDefeated,
    DeckEmpty,
}

struct DamageResult {
    lethal_damage_dealt: bool,
    avatar_defeated: bool,
    dealt_by_source: Vec<u16>,
}

#[derive(Default)]
struct DamageCasualties {
    minions: Vec<IdentityHash>,
    avatars: Vec<Seat>,
}

#[derive(Clone, Copy, Default)]
struct DamagePreventionSnapshot {
    reduction: u16,
    power_threshold: Option<u8>,
    ranged: bool,
    magic: bool,
    magic_elements: ElementSet,
    /// Damage dealt by sites that print this subtype.
    site_subtype: Option<crate::ability::SubtypeName>,
    /// All damage of this one moment.
    everything: bool,
    /// Damage of this element becomes this much power, once for each source.
    replaced: Option<(Element, u8)>,
}

impl DamagePreventionSnapshot {
    fn add(&mut self, prevention: DamagePrevention) -> Result<(), GameError> {
        match prevention {
            DamagePrevention::TakesLessDamage(amount) => {
                self.reduction = self
                    .reduction
                    .checked_add(u16::from(amount))
                    .ok_or(GameError::IllegalAction)?;
            }
            DamagePrevention::PreventsDamageFromUnitsWithPowerAtLeast(threshold) => {
                self.power_threshold = Some(
                    self.power_threshold
                        .map_or(threshold, |previous| previous.min(threshold)),
                );
            }
            DamagePrevention::PreventsDamageFrom(DamageSourceFilter::RangedStrikes) => {
                self.ranged = true;
            }
            DamagePrevention::PreventsDamageFrom(DamageSourceFilter::Magic(None)) => {
                self.magic = true;
            }
            DamagePrevention::PreventsDamageFrom(DamageSourceFilter::Magic(Some(element))) => {
                self.magic_elements = self.magic_elements.with(element);
            }
            DamagePrevention::Ward => {}
        }
        Ok(())
    }

    fn prevents(self, source: UnitDamageSource) -> bool {
        self.power_threshold
            .is_some_and(|power| source.current_power >= u16::from(power))
            || match source.origin {
                // Only Magic of an element is ever prevented by element.
                // The transaction asks about sites, whose subtypes only the rules know.
                DamageOrigin::Other | DamageOrigin::Ability(_) | DamageOrigin::Site(_) => false,
                DamageOrigin::RangedStrike => self.ranged,
                DamageOrigin::Magic(elements) => {
                    self.magic || self.magic_elements.intersects(elements)
                }
            }
    }
}

#[derive(Clone, Copy)]
struct UnitDamageStatus {
    prevention: DamagePreventionSnapshot,
    minion: Option<usize>,
    /// Whether it had an ability for surviving damage before any unit of the group was hurt.
    recovers: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DamageOrigin {
    Other,
    RangedStrike,
    Magic(ElementSet),
    /// An ability that is not Magic but names the element of its damage.
    Ability(ElementSet),
    /// A site itself, through its Genesis or another ability.
    Site(CardId),
}

impl DamageOrigin {
    fn magic(thresholds: Thresholds) -> Self {
        Self::Magic(
            [Element::Earth, Element::Fire, Element::Water, Element::Air]
                .into_iter()
                .filter(|element| thresholds.get(*element) > 0)
                .fold(ElementSet::empty(), ElementSet::with),
        )
    }

    fn value(self) -> Value {
        match self {
            Self::Other => json!({"kind":"other"}),
            Self::RangedStrike => json!({"kind":"ranged-strike"}),
            Self::Site(_) => json!({"kind":"site"}),
            Self::Magic(elements) | Self::Ability(elements) => json!({
                "kind": if matches!(self, Self::Magic(_)) { "magic" } else { "ability" }, "elements": (
                [(Element::Earth,"earth"),(Element::Fire,"fire"),(Element::Water,"water"),(Element::Air,"air")]
                .into_iter().filter_map(|(element,name)| elements.contains(element).then_some(name)).collect::<Vec<_>>()) }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UnitDamageSource {
    /// The card that deals the damage, whose elements the damage has.
    card: CardId,
    origin: DamageOrigin,
    current_power: u16,
    lethal: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StrikeStats {
    amount: u16,
    additive_bonus: u16,
    /// The striking card.
    card: CardId,
    consumed_artifacts: Vec<effect::RealmReference>,
    current_power: u16,
    lance_count: u8,
    lethal: bool,
    heals_controller_for_strike_damage: bool,
}

#[derive(Clone, Copy)]
struct SummonDestination {
    cell: Cell,
    cells: Option<SquareArea>,
    mana_cost: u64,
    region: Option<LowerRegion>,
}

#[derive(Clone, Copy)]
struct CemeterySummonRequest<'a> {
    card_instance_id: &'a IdentityHash,
    caster_instance_id: &'a IdentityHash,
    seat: Seat,
    source_magic_card_id: CardId,
    source_magic_owner: Seat,
}

fn minimum_cardinal_distance(source: &[Cell], target: &[Cell]) -> u8 {
    source
        .iter()
        .flat_map(|left| {
            target.iter().map(move |right| {
                left.file_index().abs_diff(right.file_index())
                    + left.rank_index().abs_diff(right.rank_index())
            })
        })
        .min()
        .unwrap_or(u8::MAX)
}

fn nonempty_identity_combinations(
    instance_ids: &[IdentityHash],
    maximum_count: usize,
) -> Vec<Vec<IdentityHash>> {
    fn choose(
        instance_ids: &[IdentityHash],
        start: usize,
        remaining: usize,
        chosen: &mut Vec<IdentityHash>,
        combinations: &mut Vec<Vec<IdentityHash>>,
    ) {
        if remaining == 0 {
            combinations.push(chosen.clone());
            return;
        }
        for index in start..=instance_ids.len() - remaining {
            chosen.push(instance_ids[index].clone());
            choose(instance_ids, index + 1, remaining - 1, chosen, combinations);
            chosen.pop();
        }
    }

    let mut combinations = Vec::new();
    let mut chosen = Vec::with_capacity(maximum_count);
    for count in 1..=maximum_count.min(instance_ids.len()) {
        choose(instance_ids, 0, count, &mut chosen, &mut combinations);
    }
    combinations
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MovementCause {
    BasicMovement,
    CardEffect,
}

/// One thing a Cave-In sent underground, kept so minions and Artifacts report in one sorted pass.
enum BurrowOutcome {
    Minion {
        instance_id: IdentityHash,
        seat: Seat,
    },
    Artifact {
        instance_id: IdentityHash,
        owner: Seat,
    },
}

/// What settling realm occupancy does to a unit that its own region stopped holding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RegionDisposition {
    Banished,
    Dies,
    Survives,
}

/// The lower realm layers a mover may enter and cross under its own power.
#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "region abilities combine printed traits with borrowed Planar Gate Voidwalk"
)]
struct RegionAbilities {
    burrowing: bool,
    /// The mover floods the site it is at or switches its affinity off, so its path carries
    /// that along.
    changes_own_terrain: bool,
    /// Voidwalk the mover already borrowed from a Planar Gate before this path began.
    planar_gate_voidwalk: bool,
    submerge: bool,
    voidwalk: bool,
}

impl RegionAbilities {
    fn of_unit(minion: &MinionFacts, planar_gate_voidwalk: bool) -> Self {
        Self {
            burrowing: minion.burrowing,
            changes_own_terrain: floods::changes_own_terrain(minion),
            planar_gate_voidwalk,
            submerge: minion.submerge,
            voidwalk: minion.voidwalk,
        }
    }
}

#[derive(Clone, Copy)]
struct MovementProfile {
    airborne: bool,
    cause: MovementCause,
    joined_edges: JoinedEdges,
    maximum_cost: Option<usize>,
    moving_minion: bool,
    occupied_cells: Option<SquareArea>,
    power: u8,
    regions: RegionAbilities,
    restriction: Option<BasicMovementRestriction>,
    seat: Seat,
}

struct ProjectileOption {
    direction: ProjectileDirection,
    hit: Option<UnitTarget>,
    path: Vec<Location>,
}

fn invalid(message: impl Into<String>) -> GameError {
    GameError::InvalidManifest(message.into())
}

const fn card_kind(facts: &CardFacts) -> CardKind {
    match facts {
        CardFacts::Artifact(_) => CardKind::Artifact,
        CardFacts::Aura(_) => CardKind::Aura,
        CardFacts::Avatar(_) => CardKind::Avatar,
        CardFacts::Magic(_) => CardKind::Magic,
        CardFacts::Minion(_) => CardKind::Minion,
        CardFacts::Site(_) => CardKind::Site,
    }
}

/// Every program a card's data carries, in a fixed order.
fn authored_programs(facts: &CardFacts) -> Vec<&crate::ability::AbilityProgram> {
    let mut programs = printed_programs(facts);
    programs.extend(facts.moment().map(|ability| &ability.program));
    programs.extend(facts.lent().map(|ability| &ability.program));
    programs
}

fn printed_programs(facts: &CardFacts) -> Vec<&crate::ability::AbilityProgram> {
    match facts {
        CardFacts::Magic(magic) => match &magic.effect {
            MagicEffect::Program(program) => vec![program],
            _ => Vec::new(),
        },
        CardFacts::Site(site) => site
            .genesis_program
            .iter()
            .chain(
                site.activated_program
                    .as_ref()
                    .map(|ability| &ability.program),
            )
            .map(std::sync::Arc::as_ref)
            .collect(),
        CardFacts::Avatar(avatar) => avatar
            .activated_program
            .iter()
            .map(|ability| ability.program.as_ref())
            .collect(),
        CardFacts::Minion(minion) => minion
            .genesis_program
            .iter()
            .chain(&minion.deathrite_program)
            .chain(
                minion
                    .activated_program
                    .as_ref()
                    .map(|ability| &ability.program),
            )
            .chain(&minion.at_end_of_controller_turn_program)
            .chain(&minion.at_start_of_controller_turn_program)
            .chain(&minion.after_surviving_damage_program)
            .map(std::sync::Arc::as_ref)
            .chain(minion.at_enters_place.as_ref().map(|entry| &entry.program))
            .collect(),
        _ => Vec::new(),
    }
}

fn token_references(facts: &CardFacts) -> Vec<(&str, crate::ability::TokenRequirement)> {
    let mut references: Vec<_> = authored_programs(facts)
        .into_iter()
        .flat_map(crate::ability::AbilityProgram::token_references)
        .collect();
    match facts {
        CardFacts::Site(site) => references.extend(
            site.genesis_pay_one_mana_to_summon_token
                .as_deref()
                .map(|id| (id, crate::ability::TokenRequirement::Minion)),
        ),
        CardFacts::Magic(magic) => {
            if let MagicEffect::SummonTokenToAlliedMinionThenDrawSpell(id)
            | MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(id) = &magic.effect
            {
                references.push((id, crate::ability::TokenRequirement::Minion));
            }
        }
        CardFacts::Minion(minion) => references.extend(minion.enters_carrying.iter().map(|id| {
            (
                id.as_str(),
                crate::ability::TokenRequirement::Artifact { carried: true },
            )
        })),
        _ => {}
    }
    references
}

fn unsupported_selfplay_fact(facts: &CardFacts) -> Option<&'static str> {
    match facts {
        CardFacts::Avatar(facts) => {
            account_for_selfplay_avatar_fields(facts);
            None
        }
        CardFacts::Artifact(facts) => unsupported_selfplay_artifact(facts),
        CardFacts::Aura(facts) => unsupported_selfplay_aura(facts),
        CardFacts::Magic(facts) => unsupported_selfplay_magic(facts),
        CardFacts::Minion(facts) => unsupported_selfplay_minion(facts),
        CardFacts::Site(facts) => unsupported_selfplay_site(facts),
    }
}

fn unsupported_selfplay_aura(facts: &AuraFacts) -> Option<&'static str> {
    match facts.effect {
        AuraEffect::SilenceMinionsAtAffectedSites
        | AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites
        | AuraEffect::SilenceAffectedSitesAndArtifactsThere
        | AuraEffect::AffectedSitesAreFlooded
        | AuraEffect::Continuous
        | AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
        | AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
        | AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns
        | AuraEffect::AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree
        | AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree
        | AuraEffect::ShelterAffectedSitesUntilControllerTurn
        | AuraEffect::AtStartOfControllerTurnErupt(_)
        | AuraEffect::AtEndOfEachTurnScorchThenMoveWest(_)
        | AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf
        | AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf => None,
    }
}

fn unsupported_selfplay_magic(facts: &MagicFacts) -> Option<&'static str> {
    unsupported_magic_effect(&facts.effect)
}

fn unsupported_selfplay_artifact(facts: &ArtifactFacts) -> Option<&'static str> {
    unsupported_artifact_effect(facts.effect)
}

/// A Genesis that can happen again must be a program, on a site whose subtypes are known.
fn ensure_reactivated_genesis_supported(cards: &[CardDefinition]) -> Result<(), GameError> {
    let sites = || {
        cards.iter().filter_map(|card| match &card.facts {
            CardFacts::Site(facts) => Some((card, facts)),
            _ => None,
        })
    };
    for (again, subtype) in
        sites().filter_map(
            |(card, facts)| match &facts.genesis_program.as_ref()?.effects[..] {
                [crate::ability::Effect::ReactivateGenesis { subtype }] => Some((card, subtype)),
                _ => None,
            },
        )
    {
        for (card, facts) in sites() {
            let unknown = facts.subtypes.is_none();
            let listed = facts
                .subtypes
                .as_deref()
                .is_some_and(|names| names.iter().any(|name| name == subtype));
            let fixed = card.value.as_object().is_some_and(|fields| {
                fields
                    .keys()
                    .any(|name| name.starts_with("genesis") && name != "genesisProgram")
            });
            if unknown || (listed && fixed) {
                return Err(GameError::UnsupportedMechanic(format!(
                    "{} cannot tell whether or how the Genesis of {} happens again",
                    again.id, card.id
                )));
            }
        }
    }
    Ok(())
}

/// The Artifact effects the realm cannot yet honor, named by their authoring field.
const fn unsupported_artifact_effect(effect: ArtifactEffect) -> Option<&'static str> {
    match effect {
        ArtifactEffect::PassiveModifiers
        | ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
        | ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(_)
        | ArtifactEffect::AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(_)
        | ArtifactEffect::GrantsBearerLethal
        | ArtifactEffect::GrantsBearerPowerTwo
        | ArtifactEffect::ReturnToOwnerHandAfterEachTurn
        | ArtifactEffect::NearbyMinionsMustAttackIfAble
        | ArtifactEffect::NearbyStrikesAgainstUnitsDealDoubleDamage
        | ArtifactEffect::SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves
            | ArtifactEffect::SacrificeToCastOrdinaryFromCollection
            | ArtifactEffect::SurfacedSacrificeToDraw(_)
        | ArtifactEffect::TapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
        | ArtifactEffect::TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree
        | ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour
        | ArtifactEffect::BearerControllerChoosesExtraRandomOutcome => None,
    }
}

/// Artifact effects the realm honors in full once the Artifact reaches play.
const fn artifact_effect_supported(effect: ArtifactEffect) -> bool {
    matches!(
        effect,
        ArtifactEffect::PassiveModifiers
            | ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies
            | ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(_)
            | ArtifactEffect::AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(_)
            | ArtifactEffect::GrantsBearerLethal
            | ArtifactEffect::GrantsBearerPowerTwo
            | ArtifactEffect::ReturnToOwnerHandAfterEachTurn
            | ArtifactEffect::NearbyMinionsMustAttackIfAble
            | ArtifactEffect::NearbyStrikesAgainstUnitsDealDoubleDamage
            | ArtifactEffect::SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves
            | ArtifactEffect::SacrificeToCastOrdinaryFromCollection
            | ArtifactEffect::SurfacedSacrificeToDraw(_)
            | ArtifactEffect::TapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
            | ArtifactEffect::TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree
            | ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour
            | ArtifactEffect::BearerControllerChoosesExtraRandomOutcome
    )
}

fn unsupported_magic_effect(effect: &MagicEffect) -> Option<&'static str> {
    match effect {
        MagicEffect::Program(_)
        | MagicEffect::HealController(_)
        | MagicEffect::HealTargetMinion(_)
        | MagicEffect::BurrowAllMinionsAndArtifactsAtTargetLandSite
        | MagicEffect::BurrowTargetAdjacentMinion
        | MagicEffect::BurrowTargetMinionOrArtifact
        | MagicEffect::DamageChainNearbyUnits
        | MagicEffect::DamageEachAbovegroundMinionOne
        | MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(_)
        | MagicEffect::DamageRandomUnitAtLocation(_)
        | MagicEffect::ReturnMinionFromOwnCemetery
        | MagicEffect::ReturnTargetArtifactFromOwnCemetery
        | MagicEffect::ReturnTargetAuraFromOwnCemetery
        | MagicEffect::ReturnTargetMagicFromOwnCemetery
        | MagicEffect::ReturnTargetSiteFromOwnCemetery
        | MagicEffect::DamageTargetUnit { .. }
        | MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps
        | MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps
        | MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(_)
        | MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
        | MagicEffect::DestroyTargetArtifact
        | MagicEffect::DestroyTargetAura
        | MagicEffect::DestroyTargetSite
        | MagicEffect::DestroyTargetSiteWithDamageGrid(_)
        | MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged
        | MagicEffect::DrawSites(_)
        | MagicEffect::DrawSiteThenMayPlayLandSite
        | MagicEffect::DrawSiteThenMayPlayWaterSite
        | MagicEffect::DrawSpells(_)
        | MagicEffect::FightAllyWithAdjacentEnemy
        | MagicEffect::LeapAttackAlly
        | MagicEffect::SummonTokenToAlliedMinionThenDrawSpell(_)
        | MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite(_)
        | MagicEffect::GrantAirborneToAllyThisTurn
        | MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell
        | MagicEffect::GrantChargeToAllyThisTurn
        | MagicEffect::GrantFirstStrikeToAllyThisTurn
        | MagicEffect::GrantLethalToAllyThisTurn
        | MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell
        | MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn
        | MagicEffect::GrantMovementOneToAllyThisTurnThenDrawSpell
        | MagicEffect::GrantPowerTwoToAllyThisTurn
        | MagicEffect::GrantPowerTwoToAllyThisTurnThenDrawSpell
        | MagicEffect::GrantRangedToAllyThisTurn
        | MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell
        | MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell
        | MagicEffect::GrantAirborneToTargetMinion
        | MagicEffect::GrantStealthToTargetMinion
        | MagicEffect::GrantWardToTargetMinion
        | MagicEffect::WardEachAlliedMinionAtTargetWaterSite
        | MagicEffect::WardNearbyMinionOrSite
        | MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell
        | MagicEffect::GainControlOfTargetEnemyMinionThisTurn
        | MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost
        | MagicEffect::GainControlOfTargetNearbyMinion
        | MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps
        | MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps
        | MagicEffect::KillTargetMinion
        | MagicEffect::KillTargetWoundedMinion
        | MagicEffect::LureEnemyMinionOneStepCloser
        | MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell
        | MagicEffect::MillSites(_)
        | MagicEffect::MillSpells(_)
        | MagicEffect::TargetPlayerDrawsSites(_)
        | MagicEffect::TargetPlayerDrawsSpells(_)
        | MagicEffect::ReturnTargetArtifactToOwnerHand
        | MagicEffect::ReturnTargetAuraToOwnerHand
        | MagicEffect::ReturnTargetMinionToOwnerHand
        | MagicEffect::ReturnTargetSiteToOwnerHand
        | MagicEffect::AllyStrikesEachEnemyAtItsLocation
        | MagicEffect::AllySubmergesTargetNearbyMinion
        | MagicEffect::AllyTakesUpToTwoSteps
        | MagicEffect::SubmergeTargetMinion
        | MagicEffect::SummonRandomMinionFromAnyCemetery
        | MagicEffect::TargetPlayerDiscardsCards(_)
        | MagicEffect::TargetPlayerGainsLife(_)
        | MagicEffect::TargetPlayerLosesLife(_)
        | MagicEffect::TapTargetMinion
        | MagicEffect::TeleportAllyToTargetSite
        | MagicEffect::TeleportNearbyAllyThenDrawCard
        | MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal
        | MagicEffect::UntapTargetMinion
        | MagicEffect::DisableTargetNearbyMinionUntilNextTurn => None,
    }
}

fn unsupported_selfplay_minion(facts: &MinionFacts) -> Option<&'static str> {
    account_for_selfplay_minion_fields(facts);
    None
}

fn unsupported_selfplay_site(facts: &SiteFacts) -> Option<&'static str> {
    account_for_selfplay_site_fields(facts);
    None
}

fn account_for_selfplay_avatar_fields(facts: &AvatarFacts) {
    let AvatarFacts {
        moment: _,
        static_program: _,
        activated_program: _,
        damage_prevention: _,
        attack: _,
        defense: _,
        draw_spell: _,
        earth_site_play_creates_adjacent_rubble: _,
        life: _,
        replace_adjacent_rubble_with_top_atlas_site: _,
        tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn: _,
    } = facts;
}

fn account_for_selfplay_site_fields(facts: &SiteFacts) {
    let SiteFacts {
        moment: _,
        lent: _,
        static_program: _,
        activated_program: _,
        subtypes: _,
        affinity: _,
        airborne_minions_atop_move_freely_away: _,
        blocks_ground_minion_entry_while_minion_atop: _,
        cannot_be_moved_destroyed_or_modified: _,
        connects_burrowed_allies: _,
        elements: _,
        fly_to_nearby_void_once_per_turn_at_air_threshold: _,
        genesis_discard_top_spells: _,
        genesis_draw_spell_per_adjacent_same_card: _,
        genesis_enemies_lose_stealth: _,
        genesis_gain_mana: _,
        genesis_gain_mana_per_site: _,
        genesis_gain_mana_if_only_controlled_copy: _,
        genesis_heal_nearby_avatars: _,
        genesis_immobilize_nearby_until_next_turn: _,
        genesis_cast_minions_up_to_power_two_to_any_site_this_turn: _,
        genesis_may_bottom_next_spell: _,
        genesis_pay_one_mana_to_summon_token: _,
        genesis_program: _,
        at_start_of_controller_turn_program: _,
        at_end_of_controller_turn_program: _,
        genesis_reorder_next_spells: _,
        is_river: _,
        is_tower: _,
        minions_here_gain_voidwalk_until_leaving_void: _,
        disabled_here_until_leaving: _,
        ordinary: _,
        ordinary_minion_mana_discount: _,
        playable_at_realm_corner: _,
        prevents_units_with_power_at_least_from_entering: _,
        ranged_units_here_range_bonus: _,
        evens_affinity: _,
        sacrifice_to_destroy_nearby_site: _,
        site_entry_effect: _,
        site_entry_usage: _,
        unique_or_legendary: _,
        rarity: _,
        trap: _,
        ward: _,
    } = facts;
}

fn account_for_selfplay_minion_fields(facts: &MinionFacts) {
    let MinionFacts {
        moment: _,
        lent: _,
        rarity: _,
        disabled_unless_adjacent_allied_spellcaster: _,
        airborne: _,
        alternative_summon_payment: _,
        at_end_of_controller_turn_controller_gains_life: _,
        at_end_of_controller_turn_controller_loses_life: _,
        at_end_of_controller_turn_damage_each_other_unit_here: _,
        at_end_of_controller_turn_program: _,
        at_start_of_controller_turn_program: _,
        at_enters_place: _,
        after_surviving_damage_program: _,
        at_start_of_controller_turn_controller_gains_life: _,
        at_start_of_controller_turn_controller_gains_mana: _,
        at_start_of_controller_turn_controller_loses_life: _,
        at_start_of_controller_turn_damage_each_other_unit_here: _,
        at_start_of_controller_turn_draw_sites: _,
        at_start_of_controller_turn_draw_spells: _,
        at_start_of_controller_turn_mill_sites: _,
        at_start_of_controller_turn_mill_spells: _,
        at_start_of_controller_turn_lure_nearby_enemy_minion: _,
        at_start_of_controller_turn_teleport_to_random_site_or_void: _,
        attack: _,
        burrowing: _,
        cannot_attack_sites: _,
        cannot_defend: _,
        cannot_defend_or_intercept: _,
        charge: _,
        joined_edges: _,
        projectiles_join_top_bottom: _,
        damage_prevention: _,
        deathrite_damage_each_unit_here: _,
        deathrite_draw_site: _,
        deathrite_draw_spells: _,
        deathrite_heal: _,
        deathrite_lose_life_per_nearby_site_controlled: _,
        deathrite_mill_sites: _,
        deathrite_mill_spells: _,
        activated_program: _,
        deathrite_program: _,
        defense: _,
        demon: _,
        elements: _,
        dies_at_end_of_controller_turn: _,
        does_not_untap_during_controllers_start_phase: _,
        enemies_must_attack_this_if_able: _,
        discard_spell_to_damage_random_other_unit_here: _,
        end_turn_stealth: _,
        gains_power_ranged_and_spellcaster_atop_tower: _,
        genesis_damage_each_other_unit_here: _,
        genesis_disable_self_until_damaged: _,
        genesis_draw_site: _,
        genesis_draw_spells: _,
        genesis_each_player_controlled_by_previous_player_next_turn: _,
        genesis_heal_controller: _,
        genesis_lose_controller_life: _,
        genesis_gain_control_of_tapped_minions_here_until_this_leaves: _,
        genesis_may_damage_target_adjacent_unit: _,
        genesis_program: _,
        enters_carrying: _,
        genesis_strike_each_enemy_here: _,
        genesis_untap_adjacent_allies: _,
        immobile: _,
        lance_count: _,
        landbound: _,
        outerbound: _,
        at_leaves_site_damage_each_unit_there: _,
        untaps_at_first_damage_each_turn: _,
        is_bear: _,
        cast_place: _,
        may_carry: _,
        steals_artifacts_costing: _,
        name_words: _,
        cast_from_cemetery: _,
        also_artifact: _,
        cannot_be_disabled: _,
        turns_from_hand: _,
        seals_realm_edges: _,
        collection_mark: _,
        excess_attack_damage_hits_site: _,
        disables_resting_minions_ahead: _,
        nearby_allies_unaffected_by_sites: _,
        cannot_be_forcibly_moved: _,
        cannot_be_immobilized: _,
        lethal: _,
        heals_controller_for_strike_damage: _,
        mana_cost: _,
        may_ranged_strike_once_during_basic_movement: _,
        may_step_after_ranged_strike: _,
        mortal: _,
        movement_bonus: _,
        movement_restriction: _,
        must_attack_a_unit_if_able: _,
        must_be_cast_to_outer_column: _,
        must_be_cast_away_from_allies: _,
        cannot_be_targeted_by_magic: _,
        must_be_cast_to_water_site: _,
        nearby_avatars_may_discard_card_to_gain_control_of_this: _,
        nearby_enemies_permanently_lose_stealth: _,
        occupies_outer_squares: _,
        occupies_square_area_two: _,
        ordinary: _,
        other_controlled_mortals_power_bonus: _,
        other_nearby_allies_power_bonus: _,
        static_program: _,
        nearby_damage_prevention: _,
        provides: _,
        ranged: _,
        ranged_steps: _,
        required_cast_region: _,
        shoots_drag_projectile: _,
        site_provides_no_threshold: _,
        spellcaster: _,
        spellcaster_elements: _,
        stealth: _,
        strikes_first_while_attacking: _,
        strikes_first_while_defending: _,
        submerge: _,
        subtypes: _,
        summon_to_any_site: _,
        tap_for_mana: _,
        tap_to_damage_each_unit_at_adjacent_location: _,
        tap_to_shoot_projectile_damage: _,
        thresholds: _,
        token: _,
        form: _,
        undead: _,
        untaps_at_end_of_controller_turn: _,
        voidwalk: _,
        waterbound: _,
    } = facts;
}

fn validate_deck(deck: &Deck, cards: &BTreeMap<String, CardFacts>) -> Result<(), GameError> {
    if cards.get(&deck.avatar).map(card_kind) != Some(CardKind::Avatar) {
        return Err(invalid("deck.avatar must reference an avatar"));
    }
    if deck.collection.len() > MAX_COLLECTION_CARDS {
        return Err(invalid("deck.collection must contain at most 10 cards"));
    }
    for zone in [&deck.atlas, &deck.spellbook] {
        if !(3..=MAX_DECK_CARDS).contains(&zone.len()) {
            return Err(invalid("deck zone must contain 3-200 cards"));
        }
    }
    for (zone, expected) in [
        (&deck.atlas, None),
        (&deck.spellbook, Some(false)),
        (&deck.collection, Some(true)),
    ] {
        for card_id in zone {
            let facts = cards
                .get(card_id)
                .ok_or_else(|| invalid("deck references a missing card"))?;
            let kind = card_kind(facts);
            if expected.is_none() && kind != CardKind::Site {
                return Err(invalid("atlas must contain only sites"));
            }
            if expected.is_some_and(|sites| !(sites && kind == CardKind::Site))
                && !matches!(
                    kind,
                    CardKind::Artifact | CardKind::Aura | CardKind::Magic | CardKind::Minion
                )
            {
                return Err(invalid("spellbook references an unsupported spell"));
            }
        }
    }
    Ok(())
}

fn seat_index(seat: Seat) -> usize {
    match seat {
        Seat::North => 0,
        Seat::South => 1,
    }
}

const fn other_seat(seat: Seat) -> Seat {
    match seat {
        Seat::North => Seat::South,
        Seat::South => Seat::North,
    }
}

fn pending_player_control_value(pending: Option<&PendingPlayerControl>) -> Value {
    pending.map_or(Value::Null, |pending| {
        json!({
            "controller": pending.controller,
            "sourceInstanceId": pending.source_instance_id,
        })
    })
}

impl Game {
    /// Validates a canonical manifest and creates its deterministic opening position.
    ///
    /// # Errors
    ///
    /// Returns [`GameError`] for malformed, noncanonical, or unsupported manifests.
    pub fn from_manifest_json(manifest_json: &str) -> Result<Self, GameError> {
        let raw: Value = serde_json::from_str(manifest_json)?;
        if crate::canonical::canonical_json(&raw)? != manifest_json.trim_end() {
            return Err(invalid("game manifest JSON is not canonical"));
        }
        let manifest: Manifest = serde_json::from_value(raw.clone())?;
        let mut parsed_facts = validate_manifest(&raw, &manifest)?;
        let mut cards = Vec::with_capacity(manifest.cards.len());
        let mut card_ids = BTreeMap::new();
        for (index, (id, value)) in manifest.cards.iter().enumerate() {
            let id_number = u16::try_from(index)
                .map_err(|_| invalid("manifest contains too many card definitions"))?;
            let facts = parsed_facts
                .remove(id)
                .ok_or_else(|| invalid("validated manifest lacks parsed card facts"))?;
            cards.push(CardDefinition {
                abilities: CompiledAbilities::from_facts(&facts),
                definition_hash: identity_hash(value)?,
                facts,
                id: id.clone(),
                value: value.clone(),
            });
            card_ids.insert(id.clone(), CardId(id_number));
        }
        continuous::ensure_suppression_context_supported(&cards)?;
        ensure_reactivated_genesis_supported(&cards)?;
        shield::ensure_shields_supported(&cards)?;
        gaze::ensure_gazes_supported(&cards)?;
        from_hand::ensure_large_minions_supported(&cards)?;
        let canonical_cards_json = canonical_json(&Value::Object(
            cards
                .iter()
                .map(|card| (card.id.clone(), card.value.clone()))
                .collect(),
        ))?;
        let gazes = gaze::has_gazes(&cards).then(Default::default);
        let suppressors = static_suppression::Suppressors::of(&cards)?;
        let rules = Arc::new(RulesContext {
            authority_hash: manifest.authority.content_hash.clone(),
            has_continuous_control: cards.iter().any(|card| continuous_control(&card.facts).is_some()),
            has_affinity_suppression: cards.iter().any(|card| {
                matches!(&card.facts, CardFacts::Minion(facts) if facts.site_provides_no_threshold)
            }) || suppressors.sites,
            suppressors,
            has_continuous_flood: cards.iter().any(|card| floods::floods_own_site(&card.facts)),
            has_nearby_damage_prevention: cards.iter().any(|card| matches!(&card.facts, CardFacts::Minion(facts) if facts.nearby_damage_prevention.is_some())),
            has_lent_abilities: cards.iter().any(|card| card.facts.lent().is_some()),
            has_moments: cards.iter().any(|card| card.facts.moment().is_some()),
            has_place_entry: cards.iter().any(|card| matches!(&card.facts, CardFacts::Minion(facts) if facts.at_enters_place.is_some()
                    || facts.at_leaves_site_damage_each_unit_there.is_some())
                    || matches!(&card.facts, CardFacts::Aura(facts) if facts.effect == AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf)
                    || matches!(&card.facts, CardFacts::Artifact(facts) if matches!(facts.effect, ArtifactEffect::SurfacedSacrificeToDraw(_)))),
            has_site_entry_effects: cards.iter().any(|card| matches!(&card.facts, CardFacts::Site(facts) if facts.site_entry_effect.is_some())),
            cards: cards.into_boxed_slice(),
            canonical_cards_json,
            first_seat: manifest.first_seat,
            manifest_id: manifest.identity,
            seed: manifest.seed,
        });

        let mut prng = PrngState::new(manifest.seed);
        let mut initial_random_draws = Vec::new();
        let north = create_player(
            &rules,
            manifest.decks.get(Seat::North),
            Seat::North,
            &card_ids,
            &mut prng,
            &mut initial_random_draws,
        )?;
        let south = create_player(
            &rules,
            manifest.decks.get(Seat::South),
            Seat::South,
            &card_ids,
            &mut prng,
            &mut initial_random_draws,
        )?;
        Ok(Self {
            initial_random_draws: initial_random_draws.into(),
            rules,
            program_draws: Vec::new(),
            position: Position {
                arrivals: Vec::new(),
                flood_sources: Vec::new(),
                damage_to_recover: Vec::new(),
                active_seat: Seat::North,
                artifacts: Vec::new(),
                auras: Vec::new(),
                decision_seat: Seat::North,
                immobile_areas: Vec::new(),
                pending_basic_movement: PendingField::Absent,
                pending_cemetery_summon: None,
                pending_discard_cards: None,
                pending_filtered_site_play: None,
                unresolved_casters: Vec::new(),
                pending_artifact_entry: None,
                pending_chain_magic: PendingField::Absent,
                pending_combat: None,
                pending_deathrites: None,
                pending_trigger_order: None,
                pending_ability_choice: None,
                pending_damage_order: None,
                pending_genesis_spell: PendingField::Absent,
                pending_genesis_spell_order: PendingField::Absent,
                pending_genesis_token: PendingField::Absent,
                after_genesis_answer: None,
                pending_end_turn_aura: None,
                turn_programs: None,
                pending_player_controllers: [None, None],
                pending_random_outcome: None,
                pending_ranged_step: PendingField::Absent,
                pending_route: None,
                pending_start_turn: None,
                phase: Phase::Mulligan,
                players: [north, south],
                prng,
                rubble: std::array::from_fn(|_| None),
                site_activations: Vec::new(),
                sprung_traps: Vec::new(),
                fire_trails: Vec::new(),
                new_form_sites: Vec::new(),
                site_entry_uses: Vec::new(),
                place_entries: Vec::new(),
                waiting_entries: Vec::new(),
                site_floods: Vec::new(),
                damage_raises: Vec::new(),
                site_links: Vec::new(),
                affinity_grants: Vec::new(),
                dearer_turns: Vec::new(),
                site_marks: Vec::new(),
                unit_shields: Vec::new(),
                gazes,
                held_minions: Vec::new(),
                riders: Vec::new(),
                held_spells: Vec::new(),
                collection_cast: None,
                banished_when_spent: Vec::new(),
                moments: statics::Moments::default(),
                waiting_moments: Vec::new(),
                drawn_by: Vec::new(),
                trap_reuse: None,
                sites: std::array::from_fn(|_| None),
                state_version: 0,
                temporary_controls: Vec::new(),
                terminal: None,
                turn_controller: None,
                turn_number: 0,
                units: Vec::new(),
            },
        })
    }

    /// Returns the shared immutable rule context.
    #[must_use]
    pub fn rules(&self) -> &Arc<RulesContext> {
        &self.rules
    }

    /// Returns the compact dynamic position.
    #[must_use]
    pub const fn position(&self) -> &Position {
        &self.position
    }

    /// Returns the seat that may submit the current decision.
    ///
    /// During a player's own turn this is [`Position::turn_controller`] when a
    /// previous-player control is active; combat respondents still act as themselves.
    #[must_use]
    pub fn acting_controller(&self) -> Seat {
        self.position.acting_controller()
    }

    pub(crate) fn into_position(self) -> Position {
        self.position
    }

    #[doc(hidden)]
    pub fn test_set_north_avatar_life(&mut self, life: u16) {
        self.position.players[0].avatar.life = life;
    }

    #[doc(hidden)]
    pub fn test_set_north_mana(&mut self, mana: u16) {
        self.position.players[0].mana = mana;
    }

    /// Scenario proof helper: drop one North hand card without cemetery routing.
    #[doc(hidden)]
    pub fn test_remove_north_hand_card(&mut self, zone: &str, instance_id: &str) -> bool {
        let player = &mut self.position.players[seat_index(Seat::North)];
        match zone {
            "atlas" => player
                .hand_atlas
                .iter()
                .position(|card| card.instance_id.as_str() == instance_id)
                .map(|index| {
                    player.hand_atlas.remove(index);
                }),
            "spellbook" => player
                .hand_spellbook
                .iter()
                .position(|card| card.instance_id.as_str() == instance_id)
                .map(|index| {
                    player.hand_spellbook.remove(index);
                }),
            _ => None,
        }
        .is_some()
    }

    /// Scenario proof helper: remove one Realm unit without death cleanup routing.
    #[doc(hidden)]
    pub fn test_remove_realm_unit(&mut self, instance_id: &str) -> bool {
        let index = self
            .position
            .units
            .iter()
            .position(|unit| unit.card.instance_id.as_str() == instance_id);
        if let Some(index) = index {
            self.position.units.remove(index);
            true
        } else {
            false
        }
    }

    pub(crate) fn ensure_selfplay_supported(&self) -> Result<(), GameError> {
        continuous::ensure_suppression_context_supported(&self.rules.cards)?;
        for card in &self.rules.cards {
            if let Some(field) = unsupported_selfplay_fact(&card.facts) {
                return Err(GameError::UnsupportedManifestFact(field.to_owned()));
            }
        }
        Ok(())
    }

    /// Builds the compact public policy view for `seat` without exposing hidden identities.
    ///
    /// When `seat` is controlling another player's current turn, the observation keeps
    /// that acting seat but reports the controlled player's public resources.
    #[must_use]
    pub fn observe(&self, seat: Seat) -> SeatObservation {
        let resource_seat = if self.position.turn_controller == Some(seat)
            && self.position.decision_seat == self.position.active_seat
        {
            self.position.active_seat
        } else {
            seat
        };
        let player = &self.position.players[seat_index(resource_seat)];
        let enemy = &self.position.players[seat_index(other_seat(resource_seat))];
        let mut powered_unit_instance_ids = Vec::new();
        if player
            .avatar
            .temporary_modifiers
            .has(TemporaryModifierKind::Power)
        {
            powered_unit_instance_ids.push(player.avatar.card.instance_id.clone());
        }
        for unit in &self.position.units {
            if unit.controller == resource_seat
                && unit.temporary_modifiers.has(TemporaryModifierKind::Power)
            {
                powered_unit_instance_ids.push(unit.card.instance_id.clone());
            }
        }
        powered_unit_instance_ids.sort();
        SeatObservation {
            air_thresholds_cast_this_turn: player.air_thresholds_cast_this_turn.unwrap_or(0),
            atlas_remaining: player.atlas.len(),
            enemy_avatar: Location {
                cell: enemy.avatar.location,
                region: Region::Surface,
            },
            powered_unit_instance_ids,
            seat,
            spellbook_remaining: player.spellbook.len(),
        }
    }

    /// Builds a seat-scoped public UI observation with opponent hands redacted to counts.
    ///
    /// # Errors
    ///
    /// Returns [`GameError`] when derived unit presentation stats cannot be materialized.
    #[expect(clippy::too_many_lines)]
    pub fn public_view(&self, viewer: Seat) -> Result<Value, GameError> {
        let artifacts = if self.position.artifacts.is_empty() {
            None
        } else {
            Some(
                self.position
                    .artifacts
                    .iter()
                    .map(|artifact| {
                        let mut value = json!({
                            "cardId": self.rules.cards[usize::from(artifact.card.card_id.0)].id,
                            "instanceId": artifact.card.instance_id,
                            "owner": artifact.card.owner,
                        });
                        match &artifact.placement {
                            ArtifactPlacement::Carried { bearer, .. } => {
                                let carried = self.artifact_location(artifact)?;
                                value["bearer"] = json!(bearer);
                                value["controller"] = json!(bearer.seat());
                                value["location"] = json!(carried.cell);
                                value["region"] = json!(carried.region);
                            }
                            ArtifactPlacement::Loose { location, region } => {
                                value["controller"] = Value::Null;
                                value["location"] = json!(location);
                                value["region"] = json!(region);
                            }
                        }
                        Ok(value)
                    })
                    .collect::<Result<Vec<_>, GameError>>()?,
            )
        };
        let auras = if self.position.auras.is_empty() {
            None
        } else {
            Some(
                self.position
                    .auras
                    .iter()
                    .map(|aura| self.aura_public_value(aura))
                    .collect::<Vec<_>>(),
            )
        };
        let immobile_areas = if self.position.immobile_areas.is_empty() {
            None
        } else {
            Some(
                self.position
                    .immobile_areas
                    .iter()
                    .map(|area| {
                        let mut entry = json!({
                            "cells": area.cells,
                            "sourceInstanceId": area.source_instance_id,
                        });
                        if let Some(expires_at_seat) = area.expires_at_seat {
                            entry["expiresAtSeat"] = json!(expires_at_seat);
                        }
                        if area.minions_at_sites_only {
                            entry["minionsAtSitesOnly"] = json!(true);
                        }
                        if area.suppresses_airborne {
                            entry["suppressesAirborne"] = json!(true);
                        }
                        entry
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let sites: Map<_, _> = Cell::ALL
            .into_iter()
            .filter_map(|cell| {
                if let Some(site) = self.position.sites[cell.index()].as_ref() {
                    let CardFacts::Site(facts) =
                        &self.rules.cards[usize::from(site.card.card_id.0)].facts
                    else {
                        return Some(Err(invalid("realm site lacks Site facts")));
                    };
                    let mut site_value = json!({
                        "cardId": self.rules.cards[usize::from(site.card.card_id.0)].id,
                        "controller": site.controller,
                        "elements": facts.elements.iter().map(|element| match element {
                            Element::Air => "air",
                            Element::Earth => "earth",
                            Element::Fire => "fire",
                            Element::Water => "water",
                        }).collect::<Vec<_>>(),
                        "instanceId": site.card.instance_id,
                        "owner": site.card.owner,
                        "water": self.is_water_site(cell),
                    });
                    if let Some(subtypes) = &facts.subtypes {
                        site_value["subtypes"] = json!(subtypes);
                    }
                    if self.trap_is_face_down(site, facts) {
                        site_value["faceDown"] = json!(true);
                        // Everyone knows that a Trap lies there, but not which one.
                        if site.controller != viewer {
                            site_value["cardId"] = json!("trap");
                        }
                    }
                    if self
                        .position
                        .site_activations
                        .iter()
                        .any(|used| used.matches(&site.card))
                    {
                        site_value["lastActivatedTurn"] = json!(self.position.turn_number);
                    }
                    if site.warded {
                        site_value["warded"] = json!(true);
                    }
                    if let Some(marks) = self.site_marks_public_value(cell) {
                        site_value["suppressed"] = marks;
                    }
                    if let Some(floods) = self.site_floods_public_value(cell) {
                        site_value["floods"] = floods;
                    }
                    return Some(Ok((cell.to_string(), site_value)));
                }
                self.position.rubble[cell.index()]
                    .as_ref()
                    .map(|instance_id| {
                        let mut rubble = json!({
                            "cardId": "rubble",
                            "controller": Value::Null,
                            "elements": [],
                            "instanceId": instance_id,
                            "rubble": true,
                            "water": self.is_water_site(cell),
                        });
                        if let Some(floods) = self.site_floods_public_value(cell) {
                            rubble["floods"] = floods;
                        }
                        Ok((cell.to_string(), rubble))
                    })
            })
            .collect::<Result<_, _>>()?;
        let units = self
            .position
            .units
            .iter()
            .map(|unit| {
                let CardFacts::Minion(facts) =
                    &self.rules.cards[usize::from(unit.card.card_id.0)].facts
                else {
                    return Err(invalid("unit lacks Minion facts"));
                };
                let (attack, defense, _) = self.minion_current_stats(unit)?;
                let location = Location {
                    cell: unit.location,
                    region: unit.region,
                };
                let disabled = self.minion_is_disabled(unit);
                let immobile = (!disabled && facts.immobile)
                    || self.footprint_is_immobilized(
                        unit.occupied_cells,
                        unit.location,
                        location,
                        true,
                        facts.joined_edges,
                    );
                let mut value = json!({
                    "airborne": self.minion_has_airborne(unit, facts),
                    "attack": attack,
                    "cardId": self.rules.cards[usize::from(unit.card.card_id.0)].id,
                    "controller": unit.controller,
                    "damage": unit.damage,
                    "defense": defense,
                    "disabled": disabled,
                    "immobile": immobile,
                    "instanceId": unit.card.instance_id,
                    "location": unit.location,
                    "owner": unit.card.owner,
                    "region": unit.region,
                    "stealthed": self.minion_has_active_stealth(unit),
                    "summoningSickness": unit.summoning_sickness,
                    "tapped": unit.tapped,
                    "warded": unit.warded,
                });
                if unit.death_marked {
                    value["deathMarked"] = json!(true);
                }
                if self.minion_is_silenced(unit) {
                    value["silenced"] = json!(true);
                }
                if let Some(turn) = unit.last_activated_turn {
                    value["lastActivatedTurn"] = json!(turn);
                }
                if let Some(turn) = unit.last_damaged_turn {
                    value["lastDamagedTurn"] = json!(turn);
                }
                if unit.skips_next_untap {
                    value["skipsNextUntap"] = json!(true);
                }
                if unit.carried_lance_count > 0 {
                    value["carriedLanceCount"] = json!(unit.carried_lance_count);
                }
                if let Some(cells) = unit.occupied_cells {
                    value["occupiedCells"] = json!(cells);
                }
                if facts.token {
                    value["token"] = json!(true);
                }
                if !unit.temporary_modifiers.is_empty() {
                    value["temporaryModifiers"] = json!(unit.temporary_modifiers);
                }
                Ok(value)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut realm = json!({ "sites": sites, "units": units });
        if let Some(artifacts) = artifacts {
            realm["artifacts"] = json!(artifacts);
        }
        if let Some(auras) = auras {
            realm["auras"] = json!(auras);
        }
        if let Some(immobile_areas) = immobile_areas {
            realm["immobileAreas"] = json!(immobile_areas);
        }
        let mut view = json!({
            "activeSeat": self.position.active_seat,
            "decisionSeat": self.position.decision_seat,
            "pendingCombat": self
                .position
                .pending_combat
                .as_ref()
                .map_or(Value::Null, Self::pending_combat_value),
            "phase": self.position.phase.as_str(),
            "players": {
                "north": self.observed_player(Seat::North, viewer)?,
                "south": self.observed_player(Seat::South, viewer)?,
            },
            "realm": realm,
            "schemaVersion": 1,
            "stateVersion": self.position.state_version,
            "terminal": self.terminal_value(),
            "turnNumber": self.position.turn_number,
            "viewer": viewer,
        });
        if let Some(pending) = &self.position.pending_damage_order {
            view["pendingDamageOrder"] = pending.value(self);
        }
        // The cast is announced, so both players know what is about to enter.
        if let Some(pending) = &self.position.pending_artifact_entry {
            view["pendingArtifactEntry"] = json!({"cast": pending.cast, "seat": pending.seat});
        }
        Ok(view)
    }

    fn observed_player(&self, owner: Seat, viewer: Seat) -> Result<Value, GameError> {
        let player = &self.position.players[seat_index(owner)];
        if !matches!(
            &self.rules.cards[usize::from(player.avatar.card.card_id.0)].facts,
            CardFacts::Avatar(_),
        ) {
            return Err(invalid("player Avatar lacks Avatar facts"));
        }
        let (attack, defense) = self.avatar_current_stats(owner)?;
        let immobile = self.location_is_immobilized(
            Location {
                cell: player.avatar.location,
                region: Region::Surface,
            },
            false,
        );
        let affinity = self.elemental_affinities(owner);
        let observed_card = |card: &CardInstance| {
            json!({
                "cardId": self.rules.cards[usize::from(card.card_id.0)].id,
                "instanceId": card.instance_id,
            })
        };
        let own = owner == viewer
            || (self.position.turn_controller == Some(viewer)
                && owner == self.position.active_seat);
        let mut value = json!({
            "affinity": {
                "air": affinity[3],
                "earth": affinity[0],
                "fire": affinity[1],
                "water": affinity[2],
            },
            "atlasCount": player.atlas.len(),
            "avatar": {
                "attack": attack,
                "cardId": self.rules.cards[usize::from(player.avatar.card.card_id.0)].id,
                "deathDoorTurn": player.avatar.death_door_turn,
                "defense": defense,
                "immobile": immobile,
                "instanceId": player.avatar.card.instance_id,
                "life": player.avatar.life,
                "location": player.avatar.location,
                "region": "surface",
                "tapped": player.avatar.tapped,
            },
            "cemetery": player
                .cemetery
                .iter()
                .map(observed_card)
                .collect::<Vec<_>>(),
            "domainEstablished": player.domain_established,
            "hand": {
                "atlas": if own {
                    json!(player.hand_atlas.iter().map(observed_card).collect::<Vec<_>>())
                } else {
                    json!(player.hand_atlas.len())
                },
                "spellbook": if own {
                    json!(
                        player
                            .hand_spellbook
                            .iter()
                            .map(observed_card)
                            .collect::<Vec<_>>()
                    )
                } else {
                    json!(player.hand_spellbook.len())
                },
            },
            "mana": player.mana,
            "mulliganComplete": player.mulligan_complete,
            "spellbookCount": player.spellbook.len(),
        });
        let held: Vec<_> = self
            .held_spells_of(owner)
            .map(|held| observed_card(&held.card))
            .collect();
        if !player.collection.is_empty() {
            value["collection"] = if own {
                json!(
                    player
                        .collection
                        .iter()
                        .map(observed_card)
                        .collect::<Vec<_>>()
                )
            } else {
                json!(player.collection.len())
            };
        }
        if !held.is_empty() {
            value["heldSpells"] = if own { json!(held) } else { json!(held.len()) };
        }
        if player.mana_deficit > 0 {
            value["manaDeficit"] = json!(player.mana_deficit);
        }
        if player.provided_mana > 0 {
            value["providedMana"] = json!(player.provided_mana);
        }
        if let Some(count) = player.air_thresholds_cast_this_turn {
            value["airThresholdsCastThisTurn"] = json!(count);
        }
        if !player.avatar.temporary_modifiers.is_empty() {
            value["avatar"]["temporaryModifiers"] = json!(player.avatar.temporary_modifiers);
        }
        if let Some(turn) = player.avatar.last_activated_turn {
            value["avatar"]["lastActivatedTurn"] = json!(turn);
        }
        Ok(value)
    }

    /// Returns whether the authoritative game has reached a terminal result.
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        self.position.terminal.is_some()
    }

    /// Returns the public result after the game finishes.
    #[must_use]
    pub const fn outcome(&self) -> Option<GameOutcome> {
        match self.position.terminal {
            Some(TerminalResult::Draw { .. }) => Some(GameOutcome::Draw),
            Some(TerminalResult::Win { loser, winner, .. }) => {
                Some(GameOutcome::Win { loser, winner })
            }
            None => None,
        }
    }

    /// Returns why the game finished.
    #[must_use]
    pub const fn terminal_reason(&self) -> Option<GameEndReason> {
        match self.position.terminal {
            Some(TerminalResult::Draw {
                reason: DrawReason::SimultaneousAvatarDefeat,
            }) => Some(GameEndReason::SimultaneousAvatarDefeat),
            Some(TerminalResult::Draw {
                reason: DrawReason::SimultaneousDefeat,
            }) => Some(GameEndReason::SimultaneousDefeat),
            Some(TerminalResult::Win {
                reason: WinReason::AvatarDefeated,
                ..
            }) => Some(GameEndReason::AvatarDefeated),
            Some(TerminalResult::Win {
                reason: WinReason::DeckEmpty,
                ..
            }) => Some(GameEndReason::DeckEmpty),
            None => None,
        }
    }

    /// Returns the current turn number.
    #[must_use]
    pub const fn turn_number(&self) -> u64 {
        self.position.turn_number
    }

    /// Returns immutable setup draw records in authoritative sequence order.
    #[must_use]
    pub fn initial_random_draws(&self) -> &[EngineRandomDraw] {
        &self.initial_random_draws
    }

    /// Hashes the authoritative setup draw records.
    ///
    /// # Errors
    ///
    /// Returns [`CanonicalError`] if the records cannot be canonicalized.
    pub fn initial_random_draws_hash(&self) -> Result<IdentityHash, GameError> {
        Ok(identity_hash(&serde_json::to_value(
            &*self.initial_random_draws,
        )?)?)
    }
}

impl IssuedAction {
    /// Returns the typed action descriptor.
    #[must_use]
    pub const fn descriptor(&self) -> &ActionDescriptor {
        &self.descriptor
    }

    /// Returns the action's human-readable label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns the acting seat.
    #[must_use]
    pub const fn seat(&self) -> Seat {
        self.seat
    }

    /// Returns the state version that issued this action.
    #[must_use]
    pub const fn state_version(&self) -> u64 {
        self.state_version
    }

    #[cfg(test)]
    pub(crate) fn for_test(descriptor: ActionDescriptor, seat: Seat) -> Self {
        Self {
            descriptor,
            label: String::new(),
            seat,
            state_version: 0,
        }
    }

    /// Materializes the typed action at the external JSON boundary.
    ///
    /// # Errors
    ///
    /// Returns [`GameError`] if the typed descriptor cannot be represented or hashed.
    pub fn to_legal_action(&self) -> Result<LegalAction, GameError> {
        let descriptor = serde_json::to_value(&self.descriptor)?;
        Ok(LegalAction {
            action_id: opaque_action_id(
                ENGINE_VERSION,
                self.seat,
                self.state_version,
                &descriptor,
            )?,
            descriptor,
            label: self.label.clone(),
            seat: self.seat,
            state_version: self.state_version,
        })
    }
}

impl RulesContext {
    /// Returns the authority revision hash bound into this game.
    #[must_use]
    pub const fn authority_hash(&self) -> &IdentityHash {
        &self.authority_hash
    }

    /// Returns the engine contract version.
    #[must_use]
    pub const fn engine_version(&self) -> &'static str {
        ENGINE_VERSION
    }

    /// Returns the canonical manifest identity.
    #[must_use]
    pub const fn manifest_id(&self) -> &IdentityHash {
        &self.manifest_id
    }

    /// Returns the manifest-selected first seat.
    #[must_use]
    pub const fn first_seat(&self) -> Seat {
        self.first_seat
    }
}

impl Position {
    /// Returns the current state version.
    #[must_use]
    pub const fn state_version(&self) -> u64 {
        self.state_version
    }

    /// Returns the seat currently making the decision.
    #[must_use]
    pub const fn decision_seat(&self) -> Seat {
        self.decision_seat
    }

    /// Returns the seat that may submit the current decision.
    #[must_use]
    pub fn acting_controller(&self) -> Seat {
        if self.decision_seat == self.active_seat {
            self.turn_controller.unwrap_or(self.decision_seat)
        } else {
            self.decision_seat
        }
    }
}

fn validate_manifest(
    raw: &Value,
    manifest: &Manifest,
) -> Result<BTreeMap<String, CardFacts>, GameError> {
    if manifest.engine_version != ENGINE_VERSION || manifest.schema_version != 1 {
        return Err(invalid("manifest engine or schema version is unsupported"));
    }
    validate_identifier(&manifest.authority.revision_id, "authority.revisionId")?;
    match manifest.authority.mode {
        AuthorityMode::PrivateLocal | AuthorityMode::Synthetic => {}
    }
    let mut body = raw.clone();
    let removed = body
        .as_object_mut()
        .and_then(|object| object.remove("manifestId"));
    if removed.is_none() || identity_hash(&body)? != manifest.identity {
        return Err(invalid("game manifest is not canonical"));
    }
    if manifest.cards.is_empty() || manifest.cards.len() > 5_000 {
        return Err(invalid("cards must contain 1-5000 definitions"));
    }
    let mut facts = BTreeMap::new();
    for (card_id, definition) in &manifest.cards {
        facts.insert(card_id.clone(), parse_card_definition(card_id, definition)?);
    }
    let referenced = referenced_manifest_cards(&manifest.decks, &facts)?;
    if referenced.len() != manifest.cards.len()
        || manifest
            .cards
            .keys()
            .any(|card_id| !referenced.contains(card_id.as_str()))
    {
        return Err(invalid(
            "cards must contain exactly the deck-referenced definitions",
        ));
    }
    // The order of the site's program and the Avatar's Rubble is not settled.
    let creates_rubble = facts.values().any(|card| {
        matches!(card, CardFacts::Avatar(avatar) if avatar.earth_site_play_creates_adjacent_rubble)
    });
    let earth_program = facts.iter().find(|(_, card)| {
        matches!(card, CardFacts::Site(site)
            if site.genesis_program.is_some() && site.elements.contains(Element::Earth))
    });
    if creates_rubble && let Some((card_id, _)) = earth_program {
        return Err(invalid(format!(
            "cards.{card_id}.genesisProgram on an earth site is unsupported beside an Avatar whose earth sites create Rubble"
        )));
    }
    Ok(facts)
}

/// Whether `program` can give Stealth to `source`, itself or through the Genesis of a token it
/// summons. `own` says that `source` is the minion the program belongs to. `seen` holds the
/// tokens already asked, so that each one is asked once however often it is summoned.
fn may_give_stealth<'a>(
    program: &'a crate::ability::AbilityProgram,
    source: &MinionFacts,
    own: bool,
    facts: &'a BTreeMap<String, CardFacts>,
    seen: &mut BTreeSet<&'a str>,
) -> bool {
    use crate::ability::{
        ControllerRelation, Effect, SelectionSpec, UnitCohort, UnitKind, UnitSet,
    };
    let query_includes = |query: &UnitCohort| {
        // An unlisted subtype is unknown, never absent.
        let other_subtype = query.subtype.is_some_and(|subtype| {
            subtype.as_str() != "Evil"
                && source.subtypes.as_deref().is_some_and(|printed| {
                    !printed.iter().any(|name| {
                        name == subtype.as_str()
                            || query.or_subtype.is_some_and(|other| name == other.as_str())
                    })
                })
        });
        !(own && query.exclude_source || query.kind == Some(UnitKind::Avatar) || other_subtype)
    };
    let includes = |index: usize, recipients: &UnitSet| {
        match recipients {
        // The source is no enemy of its controller until something can change who that is, and
        // targeting already can: it may break a Ward.
        UnitSet::Query(query) => {
            query_includes(query)
                && !(own
                    && index == 0
                    && program.selection.is_none()
                    && query.controller == ControllerRelation::Enemy)
        }
        UnitSet::Bound(set) => program.effects.iter().any(|effect| {
            matches!(effect, Effect::BindUnitSet { id, query } if id == set && query_includes(query))
        }),
        // A choice is never conditional, so the latest one stands.
        UnitSet::Chosen => program.effects[..index]
            .iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::ChooseUnit(spec) => Some(spec),
                _ => None,
            })
            .is_none_or(|spec| {
                !(own && spec.exclude_source || spec.kind == Some(UnitKind::Avatar))
            }),
        UnitSet::Target => !matches!(
            program.selection,
            Some(SelectionSpec::Unit {
                kind: Some(UnitKind::Avatar),
                ..
            })
        ),
        UnitSet::Bearer | UnitSet::Source => true,
    }
    };
    program
        .effects
        .iter()
        .enumerate()
        .any(|(index, effect)| match effect {
            Effect::GiveStealth { recipients } => includes(index, recipients),
            Effect::SummonToken { token, .. } if seen.insert(token) => {
                let Some(CardFacts::Minion(token)) = facts.get(token) else {
                    return false;
                };
                token
                    .genesis_program
                    .as_ref()
                    .is_some_and(|genesis| may_give_stealth(genesis, source, false, facts, seen))
            }
            _ => false,
        })
}

/// A continuous effect is read at any time, so everything it can ask must be answerable
/// for every card this game can hold.
fn static_programs_answerable<'a>(
    cards: impl Iterator<Item = &'a str> + Clone,
    facts: &BTreeMap<String, CardFacts>,
) -> Result<(), GameError> {
    let complete_subtypes = cards.clone().all(|id| match &facts[id] {
        CardFacts::Minion(minion) => minion.subtypes.is_some(),
        _ => true,
    });
    if !complete_subtypes
        && cards.clone().any(|id| {
            authored_programs(&facts[id])
                .iter()
                .any(|program| program.selects_subtype())
        })
    {
        return Err(invalid(
            "a target or choice of one subtype requires subtype metadata on every minion",
        ));
    }
    for id in cards.clone() {
        let program = match &facts[id] {
            CardFacts::Minion(minion) => &minion.static_program,
            CardFacts::Avatar(avatar) => &avatar.static_program,
            CardFacts::Site(site) => &site.static_program,
            CardFacts::Artifact(artifact) => &artifact.static_program,
            CardFacts::Aura(aura) => &aura.static_program,
            CardFacts::Magic(_) => continue,
        };
        let Some(program) = program.as_deref() else {
            continue;
        };
        // An unlisted site subtype is unknown, never absent.
        if program
            .damage_prevention()
            .is_some_and(|(from, _)| from.is_some())
            && facts
                .values()
                .any(|card| matches!(card, CardFacts::Site(site) if site.subtypes.is_none()))
        {
            return Err(invalid(
                "preventing damage from sites requires subtype metadata on every site",
            ));
        }
        // Damage from a card with unlisted elements could be of any element.
        if let Some((element, _)) = program.damage_replacement()
            && cards
                .clone()
                .any(|id| facts[id].deals_element(element).is_none())
        {
            return Err(invalid(
                "replacing damage of an element requires every minion, Magic, artifact and Aura to list its elements",
            ));
        }
        if program.reads_subtypes() && !complete_subtypes {
            return Err(invalid(
                "a continuous effect that reads subtypes requires subtype metadata on every minion",
            ));
        }
        // A card that is not in this game has no copies; one that is must print subtypes.
        if program.cemetery_subtyped_card_ids().any(|card_id| {
            matches!(facts.get(card_id), Some(CardFacts::Minion(counted)) if counted.subtypes.is_none())
        }) {
            return Err(invalid(
                "a continuous effect that reads subtypes requires subtype metadata on the counted card",
            ));
        }
    }
    Ok(())
}

/// A cost that banishes every dead minion of an element has to know that of each minion, and
/// adds up their thresholds.
fn banishing_costs_answerable<'a>(
    cards: impl Iterator<Item = &'a str> + Clone,
    facts: &BTreeMap<String, CardFacts>,
) -> Result<(), GameError> {
    let mut elements = cards.clone().filter_map(|id| {
        match &facts[id] {
            CardFacts::Minion(minion) => minion.activated_program.as_ref(),
            CardFacts::Avatar(avatar) => avatar.activated_program.as_ref(),
            _ => None,
        }?
        .banishes_dead
    });
    let known = |element: Element| {
        cards.clone().all(|id| match &facts[id] {
            CardFacts::Minion(minion) => {
                let threshold = minion.thresholds.get(element);
                (threshold > 0 || minion.elements.is_some())
                    && minion.thresholds.canonical().iter().all(|n| *n <= 20)
            }
            _ => true,
        })
    };
    if elements.any(|element| !known(element)) {
        return Err(invalid(
            "a cost that banishes dead minions of an element requires every minion to list its elements, with thresholds of at most 20",
        ));
    }
    Ok(())
}

/// The subtype whose minions this card controls continuously.
fn continuous_control(facts: &CardFacts) -> Option<&crate::ability::SubtypeName> {
    match facts {
        CardFacts::Minion(minion) => minion.static_program.as_deref()?.controlled_subtype(),
        _ => None,
    }
}

/// The minion form this site turns into.
fn site_form(facts: &CardFacts) -> Option<&str> {
    match facts {
        CardFacts::Site(site) => site.activated_program.as_ref()?.program.source_form(),
        _ => None,
    }
}

/// A form belongs to one site, so that the card can be found again when it leaves the realm.
fn site_forms_answerable<'a>(
    cards: impl Iterator<Item = &'a str> + Clone,
    facts: &BTreeMap<String, CardFacts>,
) -> Result<(), GameError> {
    let mut forms = BTreeSet::new();
    for id in cards.clone() {
        let Some(form) = site_form(&facts[id]) else {
            continue;
        };
        if !forms.insert(form) {
            return Err(invalid(format!(
                "minion form {form} belongs to more than one site"
            )));
        }
        if matches!(&facts[id], CardFacts::Site(site) if site.cannot_be_moved_destroyed_or_modified)
        {
            return Err(invalid(format!(
                "cards.{id}: a site that cannot be modified cannot transform"
            )));
        }
        // Continuous control goes by arrival, and a form never arrives.
        let CardFacts::Minion(minion) = &facts[form] else {
            continue;
        };
        let controlled = cards
            .clone()
            .filter_map(|id| continuous_control(&facts[id]));
        for subtype in controlled {
            if minion
                .subtypes
                .iter()
                .flatten()
                .any(|own| **own == *subtype.as_str())
            {
                return Err(invalid(
                    "continuous control of the subtype of a site's minion form is unsupported",
                ));
            }
        }
    }
    Ok(())
}

/// Whether this card changes who controls a minion in any other way.
fn changes_control(facts: &CardFacts) -> bool {
    match facts {
        CardFacts::Artifact(artifact) => artifact.effect
            == ArtifactEffect::SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves,
        CardFacts::Magic(magic) => matches!(
            magic.effect,
            MagicEffect::GainControlOfTargetEnemyMinionThisTurn
                | MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost
                | MagicEffect::GainControlOfTargetNearbyMinion
        ),
        CardFacts::Minion(minion) => {
            minion.genesis_gain_control_of_tapped_minions_here_until_this_leaves
                || minion.nearby_avatars_may_discard_card_to_gain_control_of_this
        }
        _ => false,
    }
}

/// Continuous control is ordered by arrival alone. That is right only while nothing else changes
/// control, every such card controls the same subtype and has it, and none arrives in a group.
fn continuous_control_orderable<'a>(
    cards: impl Iterator<Item = &'a str> + Clone,
    facts: &BTreeMap<String, CardFacts>,
) -> Result<(), GameError> {
    let mut controlled = None;
    for id in cards.clone() {
        let Some(subtype) = continuous_control(&facts[id]) else {
            continue;
        };
        if *controlled.get_or_insert(subtype) != subtype {
            return Err(invalid(
                "continuous control of two different subtypes is unsupported",
            ));
        }
        if matches!(&facts[id], CardFacts::Minion(minion) if minion.token
            || !minion.subtypes.as_ref().is_some_and(|own| own.iter().any(|own| **own == *subtype.as_str())))
        {
            return Err(invalid(
                "continuous control requires a nontoken minion with the subtype it controls",
            ));
        }
    }
    if controlled.is_some() && cards.into_iter().any(|id| changes_control(&facts[id])) {
        return Err(invalid(
            "continuous control with another card that changes control is unsupported",
        ));
    }
    Ok(())
}

fn referenced_manifest_cards<'a>(
    decks: &'a Decks,
    facts: &'a BTreeMap<String, CardFacts>,
) -> Result<BTreeSet<&'a str>, GameError> {
    for deck in [&decks.north, &decks.south] {
        validate_deck(deck, facts)?;
        for card_id in deck.spellbook.iter().chain(&deck.collection) {
            if matches!(facts.get(card_id), Some(CardFacts::Minion(f)) if f.token || f.form)
                || matches!(facts.get(card_id), Some(CardFacts::Artifact(f)) if f.token)
            {
                return Err(invalid("spellbook references an unsupported token spell"));
            }
        }
    }
    let mut depths = BTreeMap::<&str, usize>::new();
    // Cards whose Genesis destroys something, itself or through a token it summons.
    let mut genesis_destroys = BTreeSet::<&str>::new();
    let mut visiting = BTreeSet::new();
    let mut pending = Vec::new();
    for deck in [&decks.north, &decks.south] {
        pending.push((deck.avatar.as_str(), false));
        pending.extend(
            deck.atlas
                .iter()
                .chain(&deck.spellbook)
                .chain(&deck.collection)
                .map(|id| (id.as_str(), false)),
        );
    }
    while let Some((card_id, finished)) = pending.pop() {
        if finished {
            visiting.remove(card_id);
            let destroys = |effect: &crate::ability::Effect| match effect {
                crate::ability::Effect::Destroy { .. }
                | crate::ability::Effect::DestroyCards { .. }
                | crate::ability::Effect::Strike { .. } => true,
                crate::ability::Effect::SummonToken { token, .. } => {
                    genesis_destroys.contains(token.as_str())
                }
                _ => false,
            };
            for program in authored_programs(&facts[card_id]) {
                program
                    .check_source_location_after(destroys)
                    .map_err(|problem| invalid(format!("cards.{card_id}: {problem}")))?;
            }
            if let CardFacts::Minion(minion) = &facts[card_id] {
                // Activating ends the source's Stealth. Whether a mark it gains meanwhile
                // survives is unsettled, so only a group without the source may gain one.
                if let Some(ability) = &minion.activated_program
                    && !ability.banishes_self
                    && may_give_stealth(&ability.program, minion, true, facts, &mut BTreeSet::new())
                {
                    return Err(invalid(format!(
                        "cards.{card_id}: an activated ability that may give its own minion Stealth is unsupported"
                    )));
                }
                if let Some(program) = &minion.genesis_program
                    && program.effects.iter().any(destroys)
                {
                    genesis_destroys.insert(card_id);
                }
            }
            let depth = token_references(&facts[card_id])
                .into_iter()
                .map(|(id, _)| depths[id])
                .max()
                .unwrap_or(0)
                + 1;
            if depth > 64 {
                return Err(invalid(
                    "token dependency chains longer than 64 are unsupported",
                ));
            }
            depths.insert(card_id, depth);
        } else if !depths.contains_key(card_id) {
            if !visiting.insert(card_id) {
                return Err(invalid("recursive token dependencies are unsupported"));
            }
            if visiting.len() > 64 {
                return Err(invalid(
                    "token dependency chains longer than 64 are unsupported",
                ));
            }
            pending.push((card_id, true));
            for (token_id, kind) in token_references(&facts[card_id]) {
                let valid = match (kind, facts.get(token_id)) {
                    (crate::ability::TokenRequirement::Minion, Some(CardFacts::Minion(f))) => {
                        f.token
                    }
                    (crate::ability::TokenRequirement::Form, Some(CardFacts::Minion(f))) => f.form,
                    (
                        crate::ability::TokenRequirement::Artifact { carried },
                        Some(CardFacts::Artifact(f)),
                    ) => {
                        if carried && f.cannot_be_carried {
                            return Err(invalid(
                                "carried token must reference a carriable artifact",
                            ));
                        }
                        f.token
                    }
                    _ => false,
                };
                if !valid {
                    return Err(invalid(match kind {
                        crate::ability::TokenRequirement::Artifact { .. } => {
                            "conjure-token must reference a token artifact"
                        }
                        crate::ability::TokenRequirement::Minion => {
                            "token effect must reference a token minion"
                        }
                        crate::ability::TokenRequirement::Form => {
                            "transform-self must reference a minion form"
                        }
                    }));
                }
                // These would interrupt the death chain, or change a Deathrite already waiting in it.
                if let (CardFacts::Minion(maker), Some(CardFacts::Minion(token))) =
                    (&facts[card_id], facts.get(token_id))
                    && maker
                        .deathrite_program
                        .iter()
                        .flat_map(|program| program.token_references())
                        .any(|(id, _)| id == token_id)
                    && (ability::genesis_clause_count(token) > 0
                        || !token.enters_carrying.is_empty()
                        || token.stealth
                        || token.other_nearby_allies_power_bonus
                        || token.other_controlled_mortals_power_bonus
                        || token.static_program.is_some()
                        || token.nearby_enemies_permanently_lose_stealth)
                {
                    return Err(invalid(
                        "a token created by a Deathrite cannot have a Genesis or Stealth, enter carrying items, or change allied power or nearby Stealth",
                    ));
                }
                pending.push((token_id, false));
            }
        }
    }
    if depths.keys().any(|id| {
        matches!(&facts[*id], CardFacts::Magic(magic)
        if matches!(&magic.effect, MagicEffect::Program(program) if program.uses_location_anchor()))
    }) {
        for id in depths.keys() {
            if matches!(&facts[*id], CardFacts::Minion(minion) if minion.subtypes.is_none()) {
                return Err(invalid(format!(
                    "orNear requires subtype metadata on minion {id}"
                )));
            }
        }
    }
    static_programs_answerable(depths.keys().copied(), facts)?;
    banishing_costs_answerable(depths.keys().copied(), facts)?;
    continuous_control_orderable(depths.keys().copied(), facts)?;
    site_forms_answerable(depths.keys().copied(), facts)?;
    Ok(depths.into_keys().collect())
}

/// Rebuilds a manifest with new deck compositions and a seed, preserving card facts.
///
/// The validated base manifest supplies the entire card pool. Unused definitions are
/// removed, and token dependencies are retained through the ordinary manifest rules.
/// Both games in a seat-swapped experiment start with North.
///
/// # Errors
///
/// Returns [`GameError`] for an invalid base manifest, unknown cards, illegal zones,
/// or token dependencies that the engine cannot instantiate.
pub fn recompose_manifest_json(
    base_manifest_json: &str,
    decks: &Value,
    seed: u32,
) -> Result<String, GameError> {
    let mut raw: Value = crate::canonical::parse_json_without_duplicate_keys(base_manifest_json)?;
    if crate::canonical::canonical_json(&raw)? != base_manifest_json.trim_end() {
        return Err(invalid("game manifest JSON is not canonical"));
    }
    let manifest: Manifest = serde_json::from_value(raw.clone())?;
    let facts = validate_manifest(&raw, &manifest)?;
    let replacement_decks: Decks = serde_json::from_value(decks.clone())?;
    let referenced = referenced_manifest_cards(&replacement_decks, &facts)?;
    raw["cards"]
        .as_object_mut()
        .ok_or_else(|| invalid("manifest cards must be an object"))?
        .retain(|card_id, _| referenced.contains(card_id.as_str()));
    raw["decks"] = decks.clone();
    raw["seed"] = json!(seed);
    raw["firstSeat"] = json!("north");
    raw.as_object_mut()
        .ok_or_else(|| invalid("manifest must be an object"))?
        .remove("manifestId");
    raw["manifestId"] = json!(identity_hash(&raw)?);
    let recomposed: Manifest = serde_json::from_value(raw.clone())?;
    validate_manifest(&raw, &recomposed)?;
    Ok(crate::canonical::canonical_json(&raw)?)
}

fn minion_cast_power(facts: &MinionFacts) -> u8 {
    facts.attack.midpoint(facts.defense)
}

fn create_player(
    rules: &RulesContext,
    deck: &Deck,
    seat: Seat,
    card_ids: &BTreeMap<String, CardId>,
    prng: &mut PrngState,
    random_draws: &mut Vec<EngineRandomDraw>,
) -> Result<PlayerPosition, GameError> {
    let mut atlas = instantiate_deck(rules, &deck.atlas, seat, CardSource::Atlas, card_ids)?;
    let mut spellbook = instantiate_deck(
        rules,
        &deck.spellbook,
        seat,
        CardSource::Spellbook,
        card_ids,
    )?;
    shuffle(
        &mut atlas,
        prng,
        &format!("setup_{}_atlas_shuffle", seat_name(seat)),
        random_draws,
    )?;
    shuffle(
        &mut spellbook,
        prng,
        &format!("setup_{}_spellbook_shuffle", seat_name(seat)),
        random_draws,
    )?;
    let avatar_card_id = *card_ids
        .get(&deck.avatar)
        .ok_or_else(|| invalid("validated deck lacks avatar definition"))?;
    let avatar_definition = &rules.cards[usize::from(avatar_card_id.0)];
    let CardFacts::Avatar(avatar_facts) = &avatar_definition.facts else {
        return Err(invalid("validated deck lacks avatar definition"));
    };
    let avatar = AvatarPosition {
        card: card_instance(rules, avatar_card_id, seat, CardSource::Avatar, 0)?,
        death_door_turn: None,
        last_activated_turn: None,
        last_dropped_artifacts_turn: None,
        last_interacted_turn: None,
        last_picked_up_artifacts_turn: None,
        life: u16::from(avatar_facts.life),
        life_limit: None,
        lasting_power: 0,
        location: Cell::parse(if seat == Seat::North { "C4" } else { "C1" })
            .map_err(|_| invalid("avatar start cell must be valid"))?,
        tapped: false,
        temporary_modifiers: TemporaryModifiers::new(),
    };
    let remaining_atlas = atlas.split_off(3);
    let remaining_spellbook = spellbook.split_off(3);
    Ok(PlayerPosition {
        air_thresholds_cast_this_turn: avatar_facts
            .tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn
            .then_some(0),
        cast_minions_up_to_power_two_to_any_site_turn: None,
        atlas: remaining_atlas,
        avatar,
        cemetery: Vec::new(),
        collection: instantiate_deck(
            rules,
            &deck.collection,
            seat,
            CardSource::Collection,
            card_ids,
        )?,
        domain_established: false,
        hand_atlas: atlas,
        hand_spellbook: spellbook,
        mana: 0,
        mana_deficit: 0,
        provided_mana: 0,
        mulligan_complete: false,
        spellbook: remaining_spellbook,
    })
}

fn instantiate_deck(
    rules: &RulesContext,
    deck: &[String],
    seat: Seat,
    source: CardSource,
    card_ids: &BTreeMap<String, CardId>,
) -> Result<Vec<CardInstance>, GameError> {
    deck.iter()
        .enumerate()
        .map(|(ordinal, card_id)| {
            let card_id = *card_ids
                .get(card_id)
                .ok_or_else(|| invalid("deck references a missing card"))?;
            card_instance(rules, card_id, seat, source, ordinal)
        })
        .collect()
}

fn card_instance(
    rules: &RulesContext,
    card_id: CardId,
    owner: Seat,
    source: CardSource,
    ordinal: usize,
) -> Result<CardInstance, GameError> {
    let definition = &rules.cards[usize::from(card_id.0)];
    Ok(CardInstance {
        realm_entry: 0,
        card_id,
        instance_id: identity_hash(&json!({
            "authorityHash": rules.authority_hash,
            "cardId": definition.id,
            "definitionHash": definition.definition_hash,
            "engineVersion": ENGINE_VERSION,
            "firstSeat": rules.first_seat,
            "ordinal": ordinal,
            "owner": owner,
            "seed": rules.seed,
            "source": source.as_str(),
        }))?,
        owner,
        source,
    })
}

fn shuffle(
    cards: &mut [CardInstance],
    prng: &mut PrngState,
    purpose: &str,
    random_draws: &mut Vec<EngineRandomDraw>,
) -> Result<(), GameError> {
    for index in (1..cards.len()).rev() {
        let candidate = draw_index(
            prng,
            index + 1,
            purpose,
            "shuffle_index_candidate",
            Some(random_draws),
        )?;
        cards.swap(index, candidate);
    }
    Ok(())
}

fn draw_index(
    prng: &mut PrngState,
    exclusive_maximum: usize,
    purpose: &str,
    domain_kind: &'static str,
    mut random_draws: Option<&mut Vec<EngineRandomDraw>>,
) -> Result<usize, GameError> {
    let maximum = u64::try_from(exclusive_maximum)
        .map_err(|_| invalid("random choice size exceeds the supported range"))?;
    let limit = (1_u64 << 32) / maximum * maximum;
    loop {
        let pre_prng_state_hash = if random_draws.is_some() {
            Some(identity_hash(&serde_json::to_value(*prng)?)?)
        } else {
            None
        };
        let result = prng.draw_u32();
        let draw = u64::from(result);
        let accepted = draw < limit;
        if let Some(random_draws) = random_draws.as_deref_mut() {
            random_draws.push(EngineRandomDraw {
                domain: RandomDomain {
                    accepted,
                    exclusive_maximum,
                    kind: domain_kind,
                },
                draw_sequence: prng.draws,
                post_prng_state_hash: identity_hash(&serde_json::to_value(*prng)?)?,
                pre_prng_state_hash: pre_prng_state_hash
                    .ok_or_else(|| invalid("recorded random draw lacks its pre-state hash"))?,
                purpose: purpose.to_owned(),
                result,
            });
        }
        if accepted {
            return usize::try_from(draw % maximum)
                .map_err(|_| invalid("random choice index exceeds the supported range"));
        }
    }
}

const fn seat_name(seat: Seat) -> &'static str {
    match seat {
        Seat::North => "north",
        Seat::South => "south",
    }
}

fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() < 2 {
        return vec![items.to_vec()];
    }
    let mut result = Vec::new();
    for index in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(index);
        for mut tail in permutations(&rest) {
            tail.insert(0, first.clone());
            result.push(tail);
        }
    }
    result
}

fn resolve_mulligan_zone(
    hand: &mut Vec<CardInstance>,
    deck: &mut Vec<CardInstance>,
    order: &[IdentityHash],
) -> Result<(), GameError> {
    let mut returned = Vec::with_capacity(order.len());
    for instance_id in order {
        let card = hand
            .iter()
            .find(|card| card.instance_id == *instance_id)
            .cloned()
            .ok_or(GameError::IllegalAction)?;
        if returned
            .iter()
            .any(|returned: &CardInstance| returned.instance_id == *instance_id)
        {
            return Err(GameError::IllegalAction);
        }
        returned.push(card);
    }
    hand.retain(|card| !order.contains(&card.instance_id));
    deck.extend(returned);
    hand.extend(deck.drain(..order.len()));
    Ok(())
}

#[cfg(debug_assertions)]
#[doc(hidden)]
#[allow(clippy::wildcard_imports)]
pub mod catalog_proofs;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod temporary_cast_destination_tests;

#[cfg(test)]
mod site_subtype_contract_tests;
