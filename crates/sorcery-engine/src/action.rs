//! Typed descriptors for the currently supported synthetic game workload.

use std::cmp::Ordering;
use std::str::Bytes;

use serde::{Deserialize, Serialize};

use crate::board::{Cell, Location, LowerRegion, Region, SquareArea};
use crate::canonical::IdentityHash;
use crate::contract::Seat;

/// A deck from which a player may draw.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeckZone {
    /// The player's site deck.
    Atlas,
    /// The player's spell deck.
    Spellbook,
}

/// An engine-issued choice for an optional paid site Genesis token.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GenesisTokenChoice {
    /// Resolve the site without paying for its token.
    Decline,
    /// Spend the mana gained by playing the site and summon its token.
    PayOneMana,
}

/// An engine-issued choice for the hidden top Spellbook card.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GenesisSpellChoice {
    /// Move the next spell to the bottom of its Spellbook.
    BottomNext,
    /// Leave the next spell on top of its Spellbook.
    KeepNext,
}

/// An engine-issued alternative payment for a minion summon.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SummonPaymentMode {
    /// Discard one other random hand card instead of paying mana.
    RandomCardDiscard,
}

/// An engine-issued resolution of the optional step after a Ranged strike.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RangedStepChoice {
    /// Remain at the shooter's current location.
    Decline,
    /// Follow the accompanying one-step path.
    Step,
}

/// A cardinal projectile ray direction in canonical string order.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectileDirection {
    /// Increasing file.
    East,
    /// Increasing rank.
    North,
    /// Decreasing rank.
    South,
    /// Decreasing file.
    West,
}

fn required_nullable_unit_target<'de, D>(deserializer: D) -> Result<Option<UnitTarget>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<UnitTarget>::deserialize(deserializer)
}

impl DeckZone {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Atlas => "atlas",
            Self::Spellbook => "spellbook",
        }
    }
}

/// A unit or site that can be declared as an attack target.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum CombatTarget {
    /// A player's Avatar.
    Avatar {
        /// Authoritative Avatar instance identity.
        instance_id: IdentityHash,
        /// Avatar owner.
        seat: Seat,
    },
    /// A minion in the realm.
    Minion {
        /// Authoritative minion instance identity.
        instance_id: IdentityHash,
        /// Minion owner.
        seat: Seat,
    },
    /// A site in the realm.
    Site {
        /// Authoritative site instance identity.
        instance_id: IdentityHash,
        /// Site owner.
        seat: Seat,
    },
}

/// An Avatar or minion selected by a unit-targeting effect.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum UnitTarget {
    /// A player's Avatar.
    Avatar {
        /// Authoritative Avatar instance identity.
        instance_id: IdentityHash,
        /// Avatar owner.
        seat: Seat,
    },
    /// A minion in the realm.
    Minion {
        /// Authoritative minion instance identity.
        instance_id: IdentityHash,
        /// Minion owner.
        seat: Seat,
    },
}

impl UnitTarget {
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Avatar { .. } => "avatar",
            Self::Minion { .. } => "minion",
        }
    }

    pub(crate) fn instance_id(&self) -> &IdentityHash {
        match self {
            Self::Avatar { instance_id, .. } | Self::Minion { instance_id, .. } => instance_id,
        }
    }

    pub(crate) const fn seat(&self) -> Seat {
        match self {
            Self::Avatar { seat, .. } | Self::Minion { seat, .. } => *seat,
        }
    }
}

impl CombatTarget {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Avatar { .. } => "avatar",
            Self::Minion { .. } => "minion",
            Self::Site { .. } => "site",
        }
    }

    pub(crate) fn instance_id(&self) -> &IdentityHash {
        match self {
            Self::Avatar { instance_id, .. }
            | Self::Minion { instance_id, .. }
            | Self::Site { instance_id, .. } => instance_id,
        }
    }

    pub(crate) const fn seat(&self) -> Seat {
        match self {
            Self::Avatar { seat, .. } | Self::Minion { seat, .. } | Self::Site { seat, .. } => {
                *seat
            }
        }
    }
}

/// An engine-issued action payload for the supported synthetic rules slice.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[expect(
    clippy::large_enum_variant,
    reason = "CastMagic keeps every engine-issued Magic choice on one explicit variant"
)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    tag = "kind"
)]
pub enum ActionDescriptor {
    /// Tap one ready minion to add its printed mana amount.
    ActivateMana {
        /// Printed mana added by the ability.
        amount: u64,
        /// Authoritative source minion identity.
        unit_instance_id: IdentityHash,
    },
    /// Pay for a minion's printed activated ability and resolve its program.
    ActivateProgram {
        /// Authoritative source minion identity.
        source_instance_id: IdentityHash,
        /// Unit targeted, when the ability targets one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<UnitTarget>,
        /// Location targeted, when the ability targets one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_location: Option<Location>,
        /// Dead minion banished to pay for it, when the ability costs one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        banished_instance_id: Option<IdentityHash>,
        /// The unit that taps, when the source lends it the ability.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_instance_id: Option<IdentityHash>,
    },
    /// Tap one ready minion to damage every unit at one adjacent location.
    ActivateAreaDamage {
        /// Authoritative source minion identity.
        source_instance_id: IdentityHash,
        /// Engine-issued adjacent location whose occupants all take the damage.
        target_location: Location,
    },
    /// Tap a carried Artifact's bearer and one other ally beside it to damage a measured target.
    ActivateArtifactDamage {
        /// Authoritative carried Artifact identity granting the ability.
        artifact_instance_id: IdentityHash,
        /// Second ready ally tapped alongside the bearer to pay for the ability.
        helper: UnitTarget,
        /// Engine-issued unit within two measured steps of the Artifact, in the bearer's region.
        target: UnitTarget,
    },
    /// Tap one ready ally standing on a Rolling Boulder to push it maximally in one cardinal
    /// direction and damage every other unit whose footprint overlaps the roll path.
    ActivateArtifactRollDamage {
        /// Authoritative Artifact identity being rolled.
        artifact_instance_id: IdentityHash,
        /// Engine-issued cardinal direction the Boulder rolls.
        direction: ProjectileDirection,
        /// Maximal roll path from the Artifact's current location through its destination.
        path: Vec<Location>,
        /// Ready unit tapped to push the Boulder; excluded from path damage.
        pusher: UnitTarget,
    },
    /// Tap a carried Artifact's bearer and one ally beside it and discard one card in hand to
    /// damage every unit at a measured location.
    ActivateArtifactDiscardAreaDamage {
        /// Authoritative carried Artifact identity granting the ability.
        artifact_instance_id: IdentityHash,
        /// Exact Atlas or Spellbook card in hand discarded to pay for the ability.
        discard_card_instance_id: IdentityHash,
        /// Hand the discarded card is taken from.
        discard_zone: DeckZone,
        /// Second ready ally tapped alongside the bearer to pay for the ability.
        helper: UnitTarget,
        /// Engine-issued location within three measured steps of the Artifact, in the bearer's
        /// region, whose occupants all take the damage.
        target_location: Location,
    },
    /// Sacrifice a carried Artifact so its bearer steals a targeted enemy minion here until that
    /// bearer leaves play.
    ActivateArtifactSacrificeControl {
        /// Authoritative carried Artifact identity being sacrificed.
        artifact_instance_id: IdentityHash,
        /// Engine-issued enemy minion sharing the bearer's footprint.
        target: UnitTarget,
    },
    /// Discard one hand card so a nearby Avatar steals the granting minion.
    ActivateDiscardToGainControl {
        /// Exact hand card discarded to pay for the granted ability.
        discard_card_instance_id: IdentityHash,
        /// Deck zone that currently holds the discarded card.
        discard_zone: DeckZone,
        /// Authoritative minion identity being stolen.
        minion_instance_id: IdentityHash,
    },
    /// Discard one Spellbook card to damage a hidden random other unit at the source's location.
    ActivateDiscardRandomDamage {
        /// Exact Spellbook card discarded to pay for the ability.
        discard_card_instance_id: IdentityHash,
        /// Authoritative source minion identity.
        source_instance_id: IdentityHash,
    },
    /// Tap the Avatar to damage one hidden random other unit at a nearby location.
    ActivateSparkmage {
        /// Authoritative source Avatar identity.
        source_instance_id: IdentityHash,
        /// Engine-issued nearby location; the random target remains private until resolution.
        target_location: Location,
    },
    /// Keep an opening hand or return selected cards in the specified order.
    Mulligan {
        /// Atlas instance IDs returned to the deck bottom, in order.
        atlas_order: Vec<IdentityHash>,
        /// Spellbook instance IDs returned to the deck bottom, in order.
        spellbook_order: Vec<IdentityHash>,
    },
    /// Draw the top card from one deck.
    Draw {
        /// Deck selected for the draw.
        zone: DeckZone,
    },
    /// Tap the Avatar to draw the top Atlas card during the main phase.
    DrawSite,
    /// Tap a capable Avatar to draw the top Spellbook card during the main phase.
    DrawSpell,
    /// The targeted player discards one chosen hand card for a pending Magic effect.
    DiscardCard {
        /// Exact Atlas or Spellbook card discarded.
        card_instance_id: IdentityHash,
        /// Hand the discarded card is taken from.
        zone: DeckZone,
    },
    /// Play a site from the player's hand.
    PlaySite {
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Empty realm cell receiving the site.
        cell: Cell,
        /// Empty cell receiving mandatory Geomancer Rubble, when issued.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_rubble_at: Option<Cell>,
        /// Issued branch for a site with optional paid-token Genesis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        genesis_token_choice: Option<GenesisTokenChoice>,
    },
    /// Replace adjacent Rubble with the still-hidden top Atlas site.
    ReplaceRubbleWithTopAtlasSite {
        /// Public Rubble cell being replaced.
        target_cell: Cell,
        /// Exact public Rubble identity that made the action legal.
        target_rubble_instance_id: IdentityHash,
    },
    /// Sacrifice one controlled site to destroy a nearby site or Rubble.
    ActivateSiteDestruction {
        /// Exact controlled source site being sacrificed.
        source_site_instance_id: IdentityHash,
        /// Nearby realm cell selected for destruction.
        target_cell: Cell,
        /// Exact site or Rubble identity that made the action legal.
        target_site_instance_id: IdentityHash,
    },
    /// Fly one controlled site to a nearby empty realm cell.
    FlySite {
        /// Exact controlled source site taking flight.
        source_site_instance_id: IdentityHash,
        /// Nearby empty realm cell the site settles into.
        target_cell: Cell,
    },
    /// Resolve a deferred paid-token Genesis after a hidden site is revealed.
    ResolveGenesisToken {
        /// Decline or pay for the revealed site's token.
        choice: GenesisTokenChoice,
    },
    /// Keep or bottom a still-hidden top Spellbook card.
    ResolveGenesisSpell {
        /// Engine-issued hidden-card operation.
        choice: GenesisSpellChoice,
    },
    /// Reorder the still-hidden top Spellbook cards by prefix index.
    ResolveGenesisSpellOrder {
        /// Permutation of `0..pending_count`.
        order: Vec<u8>,
    },
    /// Summon a minion from the player's hand.
    SummonMinion {
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Authoritative caster instance identity.
        caster_instance_id: IdentityHash,
        /// Realm cell receiving the minion.
        cell: Cell,
        /// Exact canonical two-by-two footprint, when the minion is oversized.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cells: Option<SquareArea>,
        /// Mana paid for the summon.
        mana_cost: u64,
        /// Optional non-mana payment selected by the engine.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payment_mode: Option<SummonPaymentMode>,
        /// Lower realm layer receiving the minion, omitted for an ordinary surface summon.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<LowerRegion>,
        /// Exact local minions sacrificed for the engine-issued mana discount.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sacrificed_minion_instance_ids: Option<Vec<IdentityHash>>,
    },
    /// Conjure one Aura across its engine-issued cells.
    CastAura {
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Authoritative caster instance identity.
        caster_instance_id: IdentityHash,
        /// Covered cells: a canonical two-by-two area, or one Ordinary or Exceptional site.
        cells: Vec<Cell>,
    },
    /// Cast one supported Magic card from the player's hand.
    CastMagic {
        /// Exact engine-issued ally selected by an ally-buffing Magic.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ally: Option<UnitTarget>,
        /// Optional card-effect destination chosen for a Leap Attack or up-to-two-step ally.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ally_destination: Option<Location>,
        /// Exact canonical two-by-two footprint a Teleport or Blink ally occupies on arrival.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ally_destination_cells: Option<SquareArea>,
        /// Selected strike cell inside an oversized Leap Attack footprint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ally_strike_location: Option<Location>,
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Authoritative Spellcaster instance identity.
        caster_instance_id: IdentityHash,
        /// Exact own cemetery card selected by Rescue or cemetery Magic/Artifact/Site return.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cemetery_minion_instance_id: Option<IdentityHash>,
        /// Own cemetery cards returned to their owners' deck bottoms, in instance-id order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cemetery_card_instance_ids: Vec<IdentityHash>,
        /// Exact hand card discarded as an additional player-chosen cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discard_card_instance_id: Option<IdentityHash>,
        /// Exact Atlas card in hand discarded as an additional cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discard_site_instance_id: Option<IdentityHash>,
        /// Deck the caster draws from after a Blink teleport.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        draw_zone: Option<DeckZone>,
        /// Exact engine-issued unit target.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<UnitTarget>,
        /// Exact engine-issued Artifact target for Bury.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_artifact_instance_id: Option<IdentityHash>,
        /// Exact engine-issued Aura target.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_aura_instance_id: Option<IdentityHash>,
        /// Exact engine-issued realm location targeted by the Magic.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_location: Option<Location>,
        /// Exact site or Rubble instance that made the location target legal.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_site_instance_id: Option<IdentityHash>,
        /// One-step destination the tempted enemy minion takes for Lure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tempted_destination: Option<Location>,
        /// Exact enemy minion tempted one step closer by Lure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tempted_enemy: Option<UnitTarget>,
    },
    /// Conjure one supported Artifact from the player's hand.
    CastArtifact {
        /// Local ally selected to carry the Artifact, when it is not conjured loose.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bearer: Option<UnitTarget>,
        /// Exact cell inside an oversized bearer's footprint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bearer_cell: Option<Cell>,
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Authoritative Spellcaster instance identity.
        caster_instance_id: IdentityHash,
        /// Controlled site cell receiving an uncarried Artifact.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cell: Option<Cell>,
        /// Mana paid for the conjuration.
        mana_cost: u64,
    },
    /// Drop selected carried Artifacts where their bearer stands.
    DropArtifacts {
        /// Exact carried Artifact identities, in canonical order.
        artifact_instance_ids: Vec<IdentityHash>,
        /// Authoritative bearer releasing the Artifacts.
        unit: UnitTarget,
        /// Units let go or picked up too, in canonical order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unit_instance_ids: Vec<IdentityHash>,
    },
    /// Pick up selected uncarried Artifacts at one of the unit's own cells.
    PickUpArtifacts {
        /// Exact uncarried Artifact identities, in canonical order.
        artifact_instance_ids: Vec<IdentityHash>,
        /// Exact cell inside an oversized unit's footprint.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cell: Option<Cell>,
        /// Authoritative unit collecting the Artifacts.
        unit: UnitTarget,
        /// Units let go or picked up too, in canonical order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unit_instance_ids: Vec<IdentityHash>,
    },
    /// Commit the first engine-issued target for a staged Chain Magic cast.
    BeginChainMagic {
        /// Stable rules card identity.
        card_id: String,
        /// Authoritative card instance identity.
        card_instance_id: IdentityHash,
        /// Authoritative Spellcaster instance identity.
        caster_instance_id: IdentityHash,
        /// Exact hand card discarded as an additional player-chosen cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discard_card_instance_id: Option<IdentityHash>,
        /// First engine-issued unit target.
        target: UnitTarget,
    },
    /// Add one distinct engine-issued target to a staged Chain Magic cast.
    ExtendChainMagic {
        /// Next engine-issued unit target.
        target: UnitTarget,
    },
    /// Finish target selection and pay for the staged Chain Magic cast.
    ResolveChainMagic,
    /// Tap a unit and follow an issued movement path before choosing an attack.
    MoveAndAttack {
        /// Unit location before movement.
        from: Location,
        /// Complete issued path, including the starting location.
        path: Vec<Location>,
        /// Unit location after movement.
        to: Location,
        /// Authoritative moving unit identity.
        unit_instance_id: IdentityHash,
    },
    /// Choose the next step of a route when a unit has too many to list. Nothing moves yet.
    PlanRoute {
        /// The route so far, including the starting location.
        path: Vec<Location>,
        /// Authoritative moving or defending unit identity.
        unit_instance_id: IdentityHash,
    },
    /// Advance one edge, or finish, an already committed basic movement path.
    ContinueBasicMovement {
        /// Authoritative moving minion identity.
        unit_instance_id: IdentityHash,
    },
    /// Tap a ready Ranged unit to strike the first visible unit along one issued ray.
    ShootProjectile {
        /// Cardinal direction of travel.
        direction: ProjectileDirection,
        /// First visible unit hit, or explicit null when the ray is empty.
        #[serde(deserialize_with = "required_nullable_unit_target")]
        hit: Option<UnitTarget>,
        /// Complete ray, including the shooter's origin.
        path: Vec<Location>,
        /// Authoritative source unit identity.
        shooter_instance_id: IdentityHash,
    },
    /// Tap a ready minion to shoot its drag projectile, hauling the first visible unit hit back
    /// along the ray and optionally fighting it on arrival.
    ShootDragProjectile {
        /// Cardinal direction of travel.
        direction: ProjectileDirection,
        /// Fight the hauled unit once it arrives beside the shooter.
        fight_on_arrival: bool,
        /// First visible unit hit, or explicit null when the ray is empty.
        #[serde(deserialize_with = "required_nullable_unit_target")]
        hit: Option<UnitTarget>,
        /// Complete ray, including the shooter's origin.
        path: Vec<Location>,
        /// Authoritative source minion identity.
        shooter_instance_id: IdentityHash,
    },
    /// Tap a ready minion to shoot its fixed-damage projectile along one issued ray.
    ShootDamageProjectile {
        /// Cardinal direction of travel.
        direction: ProjectileDirection,
        /// First visible unit hit, or explicit null when the ray is empty.
        #[serde(deserialize_with = "required_nullable_unit_target")]
        hit: Option<UnitTarget>,
        /// Complete ray, including the shooter's origin.
        path: Vec<Location>,
        /// Authoritative source minion identity.
        shooter_instance_id: IdentityHash,
    },
    /// Decline or take the engine-issued optional step after a Ranged strike.
    ResolveRangedStep {
        /// Decline or take the accompanying path.
        choice: RangedStepChoice,
        /// Location before the optional step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Location>,
        /// Complete one-step path, including the starting location.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<Vec<Location>>,
        /// Location after the optional step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Location>,
        /// Authoritative Ranged minion identity.
        unit_instance_id: IdentityHash,
    },
    /// Pick the site where an Artifact the opponent casts enters.
    ChooseArtifactEntry {
        /// The Artifact being cast.
        artifact_instance_id: IdentityHash,
        /// The site it enters under.
        cell: Cell,
    },
    /// Decline the extra land or water site play granted after drawing a site.
    DeclineFilteredSitePlay,
    /// Decline to attack after moving or tapping in place.
    DeclineAttack,
    /// Attack one engine-issued target.
    DeclareAttack {
        /// Chosen combat target.
        target: CombatTarget,
    },
    /// Move one ready unit along an engine-issued path to join a fight.
    Defend {
        /// Unit location before movement.
        from: Location,
        /// Complete issued path, including the starting location.
        path: Vec<Location>,
        /// Fight location after movement.
        to: Location,
        /// Authoritative defending unit identity.
        unit_instance_id: IdentityHash,
    },
    /// Close the defend window.
    CloseDefend {
        /// Whether the original attack target remains a combatant.
        original_target_participates: bool,
    },
    /// Move one ready unit at the fight location into combat.
    Intercept {
        /// Authoritative intercepting unit identity.
        unit_instance_id: IdentityHash,
    },
    /// Close the intercept window without adding another combatant.
    CloseIntercept {},
    /// Assign one striker's damage to a combatant.
    AllocateStrike {
        /// Damage assigned by this action.
        amount: u64,
        /// Authoritative target identity.
        target_instance_id: IdentityHash,
    },
    /// Choose one engine-issued damage modifier for the current strike.
    ChooseDamageModifier {
        /// Canonical index into the pending modifier choices.
        modifier_index: u64,
    },
    /// Commit one occurrence first within the acting player's simultaneous triggers.
    OrderTriggers {
        /// Authoritative trigger source identity.
        source_instance_id: IdentityHash,
        /// Stable identity when this occurrence differs from its source.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trigger_instance_id: Option<IdentityHash>,
    },
    /// Select a unit for an ability, or decline when the engine offers that branch.
    ChooseAbility {
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
        /// Exact selected Avatar or minion; `None` is issued only for optional choices.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<UnitTarget>,
    },
    /// Select an ordinary location during ability resolution.
    ChooseAbilityLocation {
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
        /// Existing realm location selected.
        location: Location,
    },
    /// Pick one card outside the realm during ability resolution, or none.
    ChooseAbilityCard {
        /// The card picked; none only where the ability lets its player pick none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card_instance_id: Option<IdentityHash>,
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
    },
    /// Choose where an ability's projectiles go, and which shooter location they leave from.
    ChooseAbilityDirection {
        /// The shooter's location the projectiles leave from.
        origin: Cell,
        /// The direction of every projectile the ability shoots.
        shot_direction: ProjectileDirection,
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
    },
    /// Say whether an optional part of a resolving ability happens.
    ChooseAbilityMay {
        /// Whether it happens.
        accept: bool,
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
    },
    /// Say how many of several cards an ability draws come from each deck.
    ChooseAbilityDrawSplit {
        /// Cards from the atlas.
        sites: u8,
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
        /// Cards from the spellbook.
        spells: u8,
    },
    /// Choose the deck from which an authored ability draws one card.
    ChooseAbilityDraw {
        /// Authoritative ability source identity.
        source_instance_id: IdentityHash,
        /// Deck selected for the draw.
        zone: DeckZone,
    },
    /// Commit one Lucky Charm random branch before resolving the deferred action.
    ResolveRandomOutcome {
        /// Authoritative candidate identity chosen by the controller.
        outcome_instance_id: IdentityHash,
    },
    /// Resolve one start-turn trigger for a minion.
    ResolveStartTurnTrigger {
        /// One-step destination a nearby enemy must take, when this trigger lures.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lure_destination: Option<Location>,
        /// Nearby enemy minion forced one step closer, when this trigger lures.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lure_target_instance_id: Option<IdentityHash>,
        /// Authoritative triggering minion identity.
        source_instance_id: IdentityHash,
    },
    /// Choose the end-turn Aura random damage target after Lucky Charm.
    ResolveEndTurnAuraRandom {
        /// Authoritative Aura identity.
        aura_instance_id: IdentityHash,
        /// Authoritative damaged unit identity.
        outcome_instance_id: IdentityHash,
    },
    /// Move an end-turn Aura one canonical step or decline the optional step.
    ResolveEndTurnAuraMove {
        /// Authoritative Aura identity.
        aura_instance_id: IdentityHash,
        /// Exact destination cells, omitted to decline an optional Thunderstorm step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cells: Option<Vec<Cell>>,
    },
    /// End the acting player's turn.
    EndTurn,
}

impl ActionDescriptor {
    /// Produces the existing TypeScript label when no game-state lookup is needed.
    ///
    /// Site and summon labels return `None` because their established labels
    /// depend on rule facts or the current phase and board state.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "closed descriptor labels mirror the TypeScript action contract"
    )]
    pub fn state_independent_label(&self) -> Option<String> {
        match self {
            Self::ActivateMana {
                amount,
                unit_instance_id,
            } => Some(format!(
                "Tap {}… for {amount} mana",
                short_identity(unit_instance_id)
            )),
            Self::Mulligan {
                atlas_order,
                spellbook_order,
            } => {
                let count = atlas_order.len() + spellbook_order.len();
                Some(if count == 0 {
                    "Keep opening hand".to_owned()
                } else {
                    format!(
                        "Mulligan {count} ({} atlas, {} spellbook)",
                        atlas_order.len(),
                        spellbook_order.len()
                    )
                })
            }
            Self::Draw { zone } => Some(format!("Draw from {}", zone.as_str())),
            Self::DrawSite => Some("Draw a site with Avatar".to_owned()),
            Self::DrawSpell => Some("Draw a spell with Avatar".to_owned()),
            Self::CastMagic {
                ally,
                ally_destination,
                ally_strike_location,
                card_id,
                cemetery_minion_instance_id,
                cemetery_card_instance_ids,
                discard_card_instance_id,
                discard_site_instance_id,
                draw_zone,
                target,
                target_artifact_instance_id,
                target_aura_instance_id,
                target_location,
                tempted_destination,
                tempted_enemy,
                ..
            } => {
                let mut label = if let (Some(discarded), Some(location)) =
                    (discard_site_instance_id, target_location)
                {
                    format!(
                        "Cast {card_id} at {}; discard site {}…",
                        location.cell,
                        short_identity(discarded)
                    )
                } else if let (Some(ally), Some(location), Some(zone)) =
                    (ally, target_location, draw_zone)
                {
                    format!(
                        "Cast {card_id} to blink {} {}… to {} and draw from {}",
                        ally.kind(),
                        short_identity(ally.instance_id()),
                        location.cell,
                        zone.as_str()
                    )
                } else if let (Some(ally), Some(enemy), Some(destination)) =
                    (ally, tempted_enemy, tempted_destination)
                {
                    format!(
                        "Cast {card_id}: {} {}… tempts minion {}… to {}",
                        ally.kind(),
                        short_identity(ally.instance_id()),
                        short_identity(enemy.instance_id()),
                        destination.cell
                    )
                } else if let (Some(ally), Some(target)) = (ally, target) {
                    format!(
                        "Cast {card_id}: {} {}… fights {} {}…",
                        ally.kind(),
                        short_identity(ally.instance_id()),
                        target.kind(),
                        short_identity(target.instance_id())
                    )
                } else if let (Some(ally), Some(destination)) = (ally, ally_destination) {
                    let strike = ally_strike_location.unwrap_or(*destination);
                    format!(
                        "Cast {card_id}: {} {}… steps to {} and strikes enemies at {}",
                        ally.kind(),
                        short_identity(ally.instance_id()),
                        destination.cell,
                        strike.cell
                    )
                } else if let (Some(ally), Some(location)) = (ally, target_location) {
                    format!(
                        "Cast {card_id} to teleport {} {}… to {}",
                        ally.kind(),
                        short_identity(ally.instance_id()),
                        location.cell
                    )
                } else if let Some(ally) = ally {
                    format!(
                        "Cast {card_id} to grant Charge to {} {}…",
                        ally.kind(),
                        short_identity(ally.instance_id())
                    )
                } else if !cemetery_card_instance_ids.is_empty() {
                    format!(
                        "Cast {card_id} to return {} cemetery cards to the bottom…",
                        cemetery_card_instance_ids.len()
                    )
                } else if let Some(instance_id) = cemetery_minion_instance_id {
                    format!(
                        "Cast {card_id} to return minion {}…",
                        short_identity(instance_id)
                    )
                } else if let Some(instance_id) = target_artifact_instance_id {
                    format!(
                        "Cast {card_id} on artifact {}…",
                        short_identity(instance_id)
                    )
                } else if let Some(instance_id) = target_aura_instance_id {
                    format!("Cast {card_id} on aura {}…", short_identity(instance_id))
                } else if let Some(target) = target {
                    format!(
                        "Cast {card_id} on {} {}…",
                        target.kind(),
                        short_identity(target.instance_id())
                    )
                } else if let Some(location) = target_location {
                    format!(
                        "Cast {card_id} at {} {}",
                        location.cell,
                        region_name(location.region)
                    )
                } else {
                    format!("Cast {card_id}")
                };
                if let Some(instance_id) = discard_card_instance_id {
                    label = format!("{label}; discard card {}…", short_identity(instance_id));
                }
                Some(label)
            }
            Self::CastArtifact {
                bearer,
                card_id,
                cell,
                mana_cost,
                ..
            } => {
                let destination = match (bearer, cell) {
                    (Some(bearer), _) => format!(
                        "carried by {} {}…",
                        bearer.kind(),
                        short_identity(bearer.instance_id())
                    ),
                    (None, Some(cell)) => format!("uncarried at {cell}"),
                    (None, None) => "where the opponent chooses".to_owned(),
                };
                Some(format!("Cast {card_id} {destination} ({mana_cost} mana)"))
            }
            Self::CastAura { card_id, cells, .. } => Some(if let [cell] = cells.as_slice() {
                format!("Conjure {card_id} atop {cell}")
            } else {
                format!(
                    "Conjure {card_id} across {}",
                    cells
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }),
            Self::DropArtifacts {
                artifact_instance_ids,
                unit,
                unit_instance_ids,
            } => Some(format!(
                "Drop {}{} artifact{} with {} {}…",
                carried_units_label(unit_instance_ids),
                artifact_instance_ids.len(),
                if artifact_instance_ids.len() == 1 {
                    ""
                } else {
                    "s"
                },
                unit.kind(),
                short_identity(unit.instance_id())
            )),
            Self::PickUpArtifacts {
                artifact_instance_ids,
                unit,
                unit_instance_ids,
                ..
            } => Some(format!(
                "Pick up {}{} artifact{} with {} {}…",
                carried_units_label(unit_instance_ids),
                artifact_instance_ids.len(),
                if artifact_instance_ids.len() == 1 {
                    ""
                } else {
                    "s"
                },
                unit.kind(),
                short_identity(unit.instance_id())
            )),
            Self::BeginChainMagic {
                card_id, target, ..
            } => Some(format!(
                "Choose {} {}… as the first target for {card_id}",
                target.kind(),
                short_identity(target.instance_id())
            )),
            Self::ExtendChainMagic { target } => Some(format!(
                "Add {} {}… as a chained target (+2 mana)",
                target.kind(),
                short_identity(target.instance_id())
            )),
            Self::MoveAndAttack {
                path,
                to,
                unit_instance_id,
                ..
            } => Some(if path.len() == 1 {
                let region = if to.region == Region::Surface {
                    String::new()
                } else {
                    format!(" {}", region_name(to.region))
                };
                format!(
                    "Tap {}… without moving{region}",
                    short_identity(unit_instance_id)
                )
            } else {
                let path = path
                    .iter()
                    .copied()
                    .map(location_label)
                    .collect::<Vec<_>>()
                    .join(" → ");
                format!("Move {}… {path}", short_identity(unit_instance_id))
            }),
            Self::PlanRoute {
                path,
                unit_instance_id,
            } => {
                let path = path
                    .iter()
                    .copied()
                    .map(location_label)
                    .collect::<Vec<_>>()
                    .join(" → ");
                Some(format!(
                    "Plan {}… {path} → …",
                    short_identity(unit_instance_id)
                ))
            }
            Self::ShootProjectile { direction, hit, .. }
            | Self::ShootDamageProjectile { direction, hit, .. } => Some(format!(
                "Shoot {} at {}",
                direction_name(*direction),
                projectile_target_label(hit.as_ref())
            )),
            Self::ShootDragProjectile {
                direction,
                fight_on_arrival,
                hit,
                ..
            } => Some(format!(
                "Hook {} at {}{}",
                direction_name(*direction),
                projectile_target_label(hit.as_ref()),
                if *fight_on_arrival { " and fight" } else { "" }
            )),
            Self::ChooseArtifactEntry {
                artifact_instance_id,
                cell,
            } => Some(format!(
                "Place artifact {}… underwater at {cell}",
                short_identity(artifact_instance_id)
            )),
            Self::DeclineFilteredSitePlay => Some("Decline the extra site play".to_owned()),
            Self::DeclineAttack => Some("Decline attack".to_owned()),
            Self::ResolveRangedStep {
                choice,
                to,
                unit_instance_id,
                ..
            } => Some(match (choice, to) {
                (RangedStepChoice::Decline, None) => {
                    "Decline the optional step after the Ranged strike".to_owned()
                }
                (RangedStepChoice::Step, Some(to)) => {
                    format!("Step {}… to {}", short_identity(unit_instance_id), to.cell)
                }
                _ => return None,
            }),
            Self::DeclareAttack { target } => Some(format!(
                "Attack {} {}…",
                target.kind(),
                short_identity(target.instance_id())
            )),
            Self::Defend {
                path,
                unit_instance_id,
                ..
            } => Some(format!(
                "Defend with {}… via {}",
                short_identity(unit_instance_id),
                path.iter()
                    .copied()
                    .map(location_label)
                    .collect::<Vec<_>>()
                    .join(" → ")
            )),
            Self::CloseDefend {
                original_target_participates,
            } => Some(
                if *original_target_participates {
                    "Close defend window; keep target"
                } else {
                    "Close defend window; remove target"
                }
                .to_owned(),
            ),
            Self::Intercept { unit_instance_id } => Some(format!(
                "Intercept with {}…",
                short_identity(unit_instance_id)
            )),
            Self::CloseIntercept {} => Some("Close intercept window".to_owned()),
            Self::AllocateStrike {
                amount,
                target_instance_id,
            } => Some(format!(
                "Assign {amount} damage to {}…",
                short_identity(target_instance_id)
            )),
            Self::EndTurn => Some("End turn".to_owned()),
            Self::ReplaceRubbleWithTopAtlasSite { target_cell, .. } => Some(format!(
                "Replace Rubble at {target_cell} with the top site of your Atlas"
            )),
            Self::ActivateSiteDestruction { target_cell, .. } => {
                Some(format!("Sacrifice site to destroy {target_cell}"))
            }
            Self::FlySite { target_cell, .. } => Some(format!("Fly site to {target_cell}")),
            Self::ActivateProgram {
                source_instance_id,
                target,
                target_location,
                user_instance_id: Some(user),
                ..
            } => Some(format!(
                "Use {}… with {}…{}",
                short_identity(source_instance_id),
                short_identity(user),
                match (target, target_location) {
                    (Some(target), _) => format!(
                        " on {} {}…",
                        target.kind(),
                        short_identity(target.instance_id())
                    ),
                    (None, Some(location)) => format!(" at {}", location_label(*location)),
                    (None, None) => String::new(),
                }
            )),
            Self::ActivateProgram {
                source_instance_id,
                target,
                target_location,
                banished_instance_id: Some(banished),
                user_instance_id: None,
            } => Some(format!(
                "Activate {}…{} banishing {}…",
                short_identity(source_instance_id),
                match (target, target_location) {
                    (Some(target), _) => format!(
                        " on {} {}…",
                        target.kind(),
                        short_identity(target.instance_id())
                    ),
                    (None, Some(location)) => format!(" at {}", location_label(*location)),
                    (None, None) => String::new(),
                },
                short_identity(banished)
            )),
            Self::ActivateProgram {
                source_instance_id,
                target,
                target_location,
                banished_instance_id: None,
                user_instance_id: None,
            } => Some(match (target, target_location) {
                (Some(target), _) => format!(
                    "Activate {}… on {} {}…",
                    short_identity(source_instance_id),
                    target.kind(),
                    short_identity(target.instance_id())
                ),
                (None, Some(location)) => format!(
                    "Activate {}… at {}",
                    short_identity(source_instance_id),
                    location_label(*location)
                ),
                (None, None) => format!("Activate {}…", short_identity(source_instance_id)),
            }),
            Self::ActivateAreaDamage {
                source_instance_id,
                target_location,
            } => Some(format!(
                "Tap {}… to damage every unit at {}",
                short_identity(source_instance_id),
                target_location.cell
            )),
            Self::ActivateArtifactDamage {
                artifact_instance_id,
                target,
                ..
            } => Some(format!(
                "Tap bearer and ally to activate artifact {}… on {} {}…",
                short_identity(artifact_instance_id),
                target.kind(),
                short_identity(target.instance_id())
            )),
            Self::ActivateArtifactDiscardAreaDamage {
                artifact_instance_id,
                discard_card_instance_id,
                target_location,
                ..
            } => Some(format!(
                "Tap bearer and ally, discard {}…, and activate artifact {}… at {}",
                short_identity(discard_card_instance_id),
                short_identity(artifact_instance_id),
                target_location.cell
            )),
            Self::ActivateArtifactSacrificeControl {
                artifact_instance_id,
                target,
            } => Some(format!(
                "Sacrifice artifact {}… to gain control of {} {}…",
                short_identity(artifact_instance_id),
                target.kind(),
                short_identity(target.instance_id())
            )),
            Self::ActivateDiscardToGainControl {
                discard_card_instance_id,
                minion_instance_id,
                ..
            } => Some(format!(
                "Discard {}… to gain control of minion {}…",
                short_identity(discard_card_instance_id),
                short_identity(minion_instance_id)
            )),
            Self::ActivateArtifactRollDamage {
                direction,
                path,
                pusher,
                ..
            } => Some(format!(
                "Tap {} {}… to roll artifact {} through {}",
                pusher.kind(),
                short_identity(pusher.instance_id()),
                direction_name(*direction),
                path.iter()
                    .map(|location| location.cell.to_string())
                    .collect::<Vec<_>>()
                    .join(" → ")
            )),
            Self::ChooseAbility {
                source_instance_id,
                target: Some(target),
            } => Some(format!(
                "Choose {} {}… for ability from {}…",
                target.kind(),
                short_identity(target.instance_id()),
                short_identity(source_instance_id)
            )),
            Self::ChooseAbility {
                source_instance_id,
                target: None,
            } => Some(format!(
                "Decline optional ability from {}…",
                short_identity(source_instance_id)
            )),
            Self::ChooseAbilityLocation {
                source_instance_id,
                location,
            } => Some(format!(
                "Choose {} for ability from {}…",
                location_label(*location),
                short_identity(source_instance_id)
            )),
            Self::ChooseAbilityCard {
                card_instance_id,
                source_instance_id,
            } => Some(card_instance_id.as_ref().map_or_else(
                || "Choose no card".to_owned(),
                |card| {
                    format!(
                        "Choose card {}… for ability from {}…",
                        short_identity(card),
                        short_identity(source_instance_id)
                    )
                },
            )),
            Self::ChooseAbilityDirection {
                origin,
                shot_direction,
                source_instance_id,
            } => Some(format!(
                "Shoot {} from {origin} for ability from {}…",
                direction_name(*shot_direction),
                short_identity(source_instance_id)
            )),
            Self::ChooseAbilityMay {
                accept,
                source_instance_id,
            } => Some(format!(
                "{} the optional part of ability from {}…",
                if *accept { "Use" } else { "Skip" },
                short_identity(source_instance_id)
            )),
            Self::ChooseAbilityDrawSplit {
                sites,
                source_instance_id,
                spells,
            } => Some(format!(
                "Draw {sites} atlas and {spells} spellbook cards for ability from {}…",
                short_identity(source_instance_id)
            )),
            Self::ChooseAbilityDraw {
                source_instance_id,
                zone,
            } => Some(format!(
                "Draw {} card for ability from {}…",
                match zone {
                    DeckZone::Atlas => "atlas",
                    DeckZone::Spellbook => "spellbook",
                },
                short_identity(source_instance_id)
            )),
            Self::ChooseDamageModifier { modifier_index } => {
                Some(format!("Choose damage modifier {modifier_index}"))
            }
            Self::ResolveRandomOutcome { .. }
            | Self::ResolveStartTurnTrigger { .. }
            | Self::ResolveEndTurnAuraRandom { .. }
            | Self::ResolveEndTurnAuraMove { .. }
            | Self::DiscardCard { .. }
            | Self::ActivateDiscardRandomDamage { .. }
            | Self::ActivateSparkmage { .. }
            | Self::PlaySite { .. }
            | Self::ContinueBasicMovement { .. }
            | Self::OrderTriggers { .. }
            | Self::ResolveGenesisSpell { .. }
            | Self::ResolveGenesisSpellOrder { .. }
            | Self::ResolveGenesisToken { .. }
            | Self::ResolveChainMagic
            | Self::SummonMinion { .. } => None,
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "closed descriptor ordering mirrors canonical JSON field order"
)]
pub(crate) fn compare_canonical(left: &ActionDescriptor, right: &ActionDescriptor) -> Ordering {
    descriptor_group(left)
        .cmp(&descriptor_group(right))
        .then_with(|| match (left, right) {
            (
                ActionDescriptor::ActivateMana {
                    amount: left_amount,
                    unit_instance_id: left_unit,
                },
                ActionDescriptor::ActivateMana {
                    amount: right_amount,
                    unit_instance_id: right_unit,
                },
            ) => compare_mana_activations(*left_amount, left_unit, *right_amount, right_unit),
            (
                ActionDescriptor::AllocateStrike {
                    amount: left_amount,
                    target_instance_id: left_target,
                },
                ActionDescriptor::AllocateStrike {
                    amount: right_amount,
                    target_instance_id: right_target,
                },
            ) => compare_json_integers(*left_amount, *right_amount)
                .then_with(|| left_target.cmp(right_target)),
            (
                ActionDescriptor::ChooseDamageModifier {
                    modifier_index: left,
                },
                ActionDescriptor::ChooseDamageModifier {
                    modifier_index: right,
                },
            ) => compare_json_integers(*left, *right),
            (
                ActionDescriptor::ActivateMana {
                    amount: left_amount,
                    ..
                },
                ActionDescriptor::AllocateStrike {
                    amount: right_amount,
                    ..
                },
            ) => compare_json_integers(*left_amount, *right_amount).then(Ordering::Less),
            (
                ActionDescriptor::AllocateStrike {
                    amount: left_amount,
                    ..
                },
                ActionDescriptor::ActivateMana {
                    amount: right_amount,
                    ..
                },
            ) => compare_json_integers(*left_amount, *right_amount).then(Ordering::Greater),
            (
                ActionDescriptor::Mulligan {
                    atlas_order: left_atlas,
                    spellbook_order: left_spellbook,
                },
                ActionDescriptor::Mulligan {
                    atlas_order: right_atlas,
                    spellbook_order: right_spellbook,
                },
            ) => compare_json_array(left_atlas, right_atlas, IdentityHash::cmp).then_with(|| {
                compare_json_array(left_spellbook, right_spellbook, IdentityHash::cmp)
            }),
            (
                ActionDescriptor::DropArtifacts {
                    artifact_instance_ids: left_ids,
                    unit: left_unit,
                    unit_instance_ids: left_carried,
                },
                ActionDescriptor::DropArtifacts {
                    artifact_instance_ids: right_ids,
                    unit: right_unit,
                    unit_instance_ids: right_carried,
                },
            ) => compare_json_array(left_ids, right_ids, IdentityHash::cmp)
                .then_with(|| compare_unit_targets(left_unit, right_unit))
                .then_with(|| compare_json_array(left_carried, right_carried, IdentityHash::cmp)),
            (
                ActionDescriptor::PickUpArtifacts {
                    artifact_instance_ids: left_ids,
                    cell: left_cell,
                    unit: left_unit,
                    unit_instance_ids: left_carried,
                },
                ActionDescriptor::PickUpArtifacts {
                    artifact_instance_ids: right_ids,
                    cell: right_cell,
                    unit: right_unit,
                    unit_instance_ids: right_carried,
                },
            ) => compare_json_array(left_ids, right_ids, IdentityHash::cmp)
                .then_with(|| compare_optional_cells(*left_cell, *right_cell))
                .then_with(|| compare_unit_targets(left_unit, right_unit))
                .then_with(|| compare_json_array(left_carried, right_carried, IdentityHash::cmp)),
            (
                ActionDescriptor::DropArtifacts {
                    artifact_instance_ids: left_ids,
                    ..
                },
                ActionDescriptor::PickUpArtifacts {
                    artifact_instance_ids: right_ids,
                    cell,
                    ..
                },
            ) => compare_json_array(left_ids, right_ids, IdentityHash::cmp)
                .then(cell_qualified_pick_up_order(cell.is_some())),
            (
                ActionDescriptor::PickUpArtifacts {
                    artifact_instance_ids: left_ids,
                    cell,
                    ..
                },
                ActionDescriptor::DropArtifacts {
                    artifact_instance_ids: right_ids,
                    ..
                },
            ) => compare_json_array(left_ids, right_ids, IdentityHash::cmp)
                .then(cell_qualified_pick_up_order(cell.is_some()).reverse()),
            (
                ActionDescriptor::CastArtifact {
                    bearer: left_bearer,
                    bearer_cell: left_bearer_cell,
                    card_id: left_card,
                    card_instance_id: left_instance,
                    caster_instance_id: left_caster,
                    cell: left_cell,
                    mana_cost: left_mana,
                },
                ActionDescriptor::CastArtifact {
                    bearer: right_bearer,
                    bearer_cell: right_bearer_cell,
                    card_id: right_card,
                    card_instance_id: right_instance,
                    caster_instance_id: right_caster,
                    cell: right_cell,
                    mana_cost: right_mana,
                },
            ) => compare_optional_unit_targets(left_bearer.as_ref(), right_bearer.as_ref())
                .then_with(|| compare_optional_cells(*left_bearer_cell, *right_bearer_cell))
                .then_with(|| compare_json_strings(left_card, right_card))
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_caster.cmp(right_caster))
                .then_with(|| compare_optional_cells(*left_cell, *right_cell))
                .then_with(|| compare_json_integers(*left_mana, *right_mana)),
            (ActionDescriptor::CastArtifact { .. }, ActionDescriptor::SummonMinion { .. }) => {
                compare_uncarried_artifact_with_summon(left, right)
            }
            (ActionDescriptor::SummonMinion { .. }, ActionDescriptor::CastArtifact { .. }) => {
                compare_uncarried_artifact_with_summon(right, left).reverse()
            }
            (
                ActionDescriptor::CastArtifact { .. },
                ActionDescriptor::BeginChainMagic { .. } | ActionDescriptor::CastMagic { .. },
            ) => compare_spellcast_prefix(left, right).then(Ordering::Less),
            (
                ActionDescriptor::BeginChainMagic { .. } | ActionDescriptor::CastMagic { .. },
                ActionDescriptor::CastArtifact { .. },
            ) => compare_spellcast_prefix(left, right).then(Ordering::Greater),
            (
                ActionDescriptor::PlaySite {
                    card_id: left_card,
                    card_instance_id: left_instance,
                    cell: left_cell,
                    create_rubble_at: left_rubble,
                    genesis_token_choice: left_choice,
                },
                ActionDescriptor::PlaySite {
                    card_id: right_card,
                    card_instance_id: right_instance,
                    cell: right_cell,
                    create_rubble_at: right_rubble,
                    genesis_token_choice: right_choice,
                },
            ) => compare_json_strings(left_card, right_card)
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_cell.cmp(right_cell))
                .then_with(|| compare_optional_cells(*left_rubble, *right_rubble))
                .then_with(|| compare_optional_genesis_choices(*left_choice, *right_choice)),
            (
                ActionDescriptor::BeginChainMagic {
                    card_id: left_card,
                    card_instance_id: left_instance,
                    caster_instance_id: left_caster,
                    discard_card_instance_id: left_discard_card,
                    target: left_target,
                },
                ActionDescriptor::BeginChainMagic {
                    card_id: right_card,
                    card_instance_id: right_instance,
                    caster_instance_id: right_caster,
                    discard_card_instance_id: right_discard_card,
                    target: right_target,
                },
            ) => compare_json_strings(left_card, right_card)
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_caster.cmp(right_caster))
                .then_with(|| {
                    compare_optional_identities(
                        left_discard_card.as_ref(),
                        right_discard_card.as_ref(),
                    )
                })
                .then_with(|| compare_unit_targets(left_target, right_target)),
            (
                ActionDescriptor::CastMagic {
                    ally: left_ally,
                    ally_destination: left_destination,
                    ally_destination_cells: left_destination_cells,
                    ally_strike_location: left_strike,
                    card_id: left_card,
                    card_instance_id: left_instance,
                    caster_instance_id: left_caster,
                    cemetery_minion_instance_id: left_cemetery,
                    cemetery_card_instance_ids: left_cemetery_cards,
                    discard_card_instance_id: left_discard_card,
                    discard_site_instance_id: left_discard,
                    draw_zone: left_draw_zone,
                    target: left_target,
                    target_artifact_instance_id: left_artifact,
                    target_aura_instance_id: left_aura,
                    target_location: left_location,
                    target_site_instance_id: left_site,
                    tempted_destination: left_tempted_destination,
                    tempted_enemy: left_tempted_enemy,
                },
                ActionDescriptor::CastMagic {
                    ally: right_ally,
                    ally_destination: right_destination,
                    ally_destination_cells: right_destination_cells,
                    ally_strike_location: right_strike,
                    card_id: right_card,
                    card_instance_id: right_instance,
                    caster_instance_id: right_caster,
                    cemetery_minion_instance_id: right_cemetery,
                    cemetery_card_instance_ids: right_cemetery_cards,
                    discard_card_instance_id: right_discard_card,
                    discard_site_instance_id: right_discard,
                    draw_zone: right_draw_zone,
                    target: right_target,
                    target_artifact_instance_id: right_artifact,
                    target_aura_instance_id: right_aura,
                    target_location: right_location,
                    target_site_instance_id: right_site,
                    tempted_destination: right_tempted_destination,
                    tempted_enemy: right_tempted_enemy,
                },
            ) => compare_optional_unit_targets(left_ally.as_ref(), right_ally.as_ref())
                .then_with(|| compare_optional_locations(*left_destination, *right_destination))
                .then_with(|| {
                    compare_optional_square_areas(*left_destination_cells, *right_destination_cells)
                })
                .then_with(|| compare_optional_locations(*left_strike, *right_strike))
                .then_with(|| compare_json_strings(left_card, right_card))
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_caster.cmp(right_caster))
                .then_with(|| {
                    compare_optional_identities(left_cemetery.as_ref(), right_cemetery.as_ref())
                })
                .then_with(|| {
                    compare_json_array(
                        left_cemetery_cards,
                        right_cemetery_cards,
                        IdentityHash::cmp,
                    )
                })
                .then_with(|| {
                    compare_optional_identities(
                        left_discard_card.as_ref(),
                        right_discard_card.as_ref(),
                    )
                })
                .then_with(|| {
                    compare_optional_identities(left_discard.as_ref(), right_discard.as_ref())
                })
                .then_with(|| compare_optional_deck_zones(*left_draw_zone, *right_draw_zone))
                .then_with(|| {
                    compare_optional_unit_targets(left_target.as_ref(), right_target.as_ref())
                })
                .then_with(|| {
                    compare_optional_identities(left_artifact.as_ref(), right_artifact.as_ref())
                })
                .then_with(|| compare_optional_identities(left_aura.as_ref(), right_aura.as_ref()))
                .then_with(|| compare_optional_locations(*left_location, *right_location))
                .then_with(|| compare_optional_identities(left_site.as_ref(), right_site.as_ref()))
                .then_with(|| {
                    compare_optional_locations(
                        *left_tempted_destination,
                        *right_tempted_destination,
                    )
                })
                .then_with(|| {
                    compare_optional_unit_targets(
                        left_tempted_enemy.as_ref(),
                        right_tempted_enemy.as_ref(),
                    )
                }),
            (
                ActionDescriptor::SummonMinion {
                    card_id: left_card,
                    card_instance_id: left_instance,
                    caster_instance_id: left_caster,
                    cell: left_cell,
                    cells: left_cells,
                    mana_cost: left_mana,
                    payment_mode: left_payment,
                    region: left_region,
                    sacrificed_minion_instance_ids: left_sacrifices,
                },
                ActionDescriptor::SummonMinion {
                    card_id: right_card,
                    card_instance_id: right_instance,
                    caster_instance_id: right_caster,
                    cell: right_cell,
                    cells: right_cells,
                    mana_cost: right_mana,
                    payment_mode: right_payment,
                    region: right_region,
                    sacrificed_minion_instance_ids: right_sacrifices,
                },
            ) => compare_json_strings(left_card, right_card)
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_caster.cmp(right_caster))
                .then_with(|| left_cell.cmp(right_cell))
                .then_with(|| compare_optional_square_areas(*left_cells, *right_cells))
                .then_with(|| compare_json_integers(*left_mana, *right_mana))
                .then_with(|| compare_optional_summon_payments(*left_payment, *right_payment))
                .then_with(|| compare_optional_lower_regions(*left_region, *right_region))
                .then_with(|| {
                    compare_optional_identity_arrays(
                        left_sacrifices.as_deref(),
                        right_sacrifices.as_deref(),
                    )
                }),
            (ActionDescriptor::BeginChainMagic { .. }, ActionDescriptor::CastMagic { .. })
            | (ActionDescriptor::BeginChainMagic { .. }, ActionDescriptor::PlaySite { .. })
            | (ActionDescriptor::CastMagic { .. }, ActionDescriptor::PlaySite { .. })
            | (ActionDescriptor::SummonMinion { .. }, ActionDescriptor::CastMagic { .. })
            | (ActionDescriptor::SummonMinion { .. }, ActionDescriptor::BeginChainMagic { .. })
            | (ActionDescriptor::SummonMinion { .. }, ActionDescriptor::PlaySite { .. })
            | (ActionDescriptor::CastArtifact { .. }, ActionDescriptor::PlaySite { .. })
            // `cells` sorts under `kind`, over `cell`, and `casterInstanceId` sorts under `cell`.
            | (ActionDescriptor::CastAura { .. }, ActionDescriptor::CastMagic { .. })
            | (ActionDescriptor::CastAura { .. }, ActionDescriptor::BeginChainMagic { .. })
            | (ActionDescriptor::CastAura { .. }, ActionDescriptor::PlaySite { .. })
            | (ActionDescriptor::SummonMinion { .. }, ActionDescriptor::CastAura { .. })
            | (ActionDescriptor::CastArtifact { .. }, ActionDescriptor::CastAura { .. }) => {
                compare_card_prefix(left, right).then(Ordering::Less)
            }
            (
                ActionDescriptor::CastAura {
                    card_id: left_card,
                    card_instance_id: left_instance,
                    caster_instance_id: left_caster,
                    cells: left_cells,
                },
                ActionDescriptor::CastAura {
                    card_id: right_card,
                    card_instance_id: right_instance,
                    caster_instance_id: right_caster,
                    cells: right_cells,
                },
            ) => compare_json_strings(left_card, right_card)
                .then_with(|| left_instance.cmp(right_instance))
                .then_with(|| left_caster.cmp(right_caster))
                .then_with(|| compare_json_array(left_cells, right_cells, Cell::cmp)),
            (ActionDescriptor::CastMagic { .. }, ActionDescriptor::BeginChainMagic { .. })
            | (ActionDescriptor::PlaySite { .. }, ActionDescriptor::BeginChainMagic { .. })
            | (ActionDescriptor::PlaySite { .. }, ActionDescriptor::CastMagic { .. })
            | (ActionDescriptor::CastMagic { .. }, ActionDescriptor::SummonMinion { .. })
            | (ActionDescriptor::BeginChainMagic { .. }, ActionDescriptor::SummonMinion { .. })
            | (ActionDescriptor::PlaySite { .. }, ActionDescriptor::SummonMinion { .. })
            | (ActionDescriptor::PlaySite { .. }, ActionDescriptor::CastArtifact { .. })
            | (ActionDescriptor::CastMagic { .. }, ActionDescriptor::CastAura { .. })
            | (ActionDescriptor::BeginChainMagic { .. }, ActionDescriptor::CastAura { .. })
            | (ActionDescriptor::PlaySite { .. }, ActionDescriptor::CastAura { .. })
            | (ActionDescriptor::CastAura { .. }, ActionDescriptor::SummonMinion { .. })
            | (ActionDescriptor::CastAura { .. }, ActionDescriptor::CastArtifact { .. }) => {
                compare_card_prefix(left, right).then(Ordering::Greater)
            }
            (
                ActionDescriptor::ShootProjectile { .. }
                | ActionDescriptor::ShootDamageProjectile { .. }
                | ActionDescriptor::ShootDragProjectile { .. },
                ActionDescriptor::ShootProjectile { .. }
                | ActionDescriptor::ShootDamageProjectile { .. }
                | ActionDescriptor::ShootDragProjectile { .. },
            ) => compare_projectiles(left, right),
            (
                ActionDescriptor::MoveAndAttack {
                    from: left_from,
                    path: left_path,
                    to: left_to,
                    unit_instance_id: left_unit,
                },
                ActionDescriptor::MoveAndAttack {
                    from: right_from,
                    path: right_path,
                    to: right_to,
                    unit_instance_id: right_unit,
                },
            ) => left_from
                .cmp(right_from)
                .then_with(|| compare_json_array(left_path, right_path, Location::cmp))
                .then_with(|| left_to.cmp(right_to))
                .then_with(|| left_unit.cmp(right_unit)),
            (
                ActionDescriptor::Defend {
                    from: left_from,
                    path: left_path,
                    to: left_to,
                    unit_instance_id: left_unit,
                },
                ActionDescriptor::Defend {
                    from: right_from,
                    path: right_path,
                    to: right_to,
                    unit_instance_id: right_unit,
                },
            ) => left_from
                .cmp(right_from)
                .then_with(|| compare_json_array(left_path, right_path, Location::cmp))
                .then_with(|| left_to.cmp(right_to))
                .then_with(|| left_unit.cmp(right_unit)),
            (
                ActionDescriptor::PlanRoute {
                    path: left_path,
                    unit_instance_id: left_unit,
                },
                ActionDescriptor::PlanRoute {
                    path: right_path,
                    unit_instance_id: right_unit,
                },
            ) => compare_json_array(left_path, right_path, Location::cmp)
                .then_with(|| left_unit.cmp(right_unit)),
            (
                ActionDescriptor::Defend {
                    from: left_from, ..
                },
                ActionDescriptor::MoveAndAttack {
                    from: right_from, ..
                },
            ) => left_from.cmp(right_from).then(Ordering::Less),
            (
                ActionDescriptor::MoveAndAttack {
                    from: left_from, ..
                },
                ActionDescriptor::Defend {
                    from: right_from, ..
                },
            ) => left_from.cmp(right_from).then(Ordering::Greater),
            // Both Artifact activations lead with the same Artifact identity key, and the discard
            // cost key that follows it in one sorts ahead of the helper key they share.
            (
                ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                    artifact_instance_id: left_artifact,
                    ..
                },
                ActionDescriptor::ActivateArtifactDamage {
                    artifact_instance_id: right_artifact,
                    ..
                },
            ) => left_artifact.cmp(right_artifact).then(Ordering::Less),
            (
                ActionDescriptor::ActivateArtifactDamage {
                    artifact_instance_id: left_artifact,
                    ..
                },
                ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                    artifact_instance_id: right_artifact,
                    ..
                },
            ) => left_artifact.cmp(right_artifact).then(Ordering::Greater),
            _ => action_kind(left)
                .cmp(&action_kind(right))
                .then_with(|| match (left, right) {
                    (
                        ActionDescriptor::ActivateSiteDestruction {
                            source_site_instance_id: left_source,
                            target_cell: left_cell,
                            target_site_instance_id: left_target,
                        },
                        ActionDescriptor::ActivateSiteDestruction {
                            source_site_instance_id: right_source,
                            target_cell: right_cell,
                            target_site_instance_id: right_target,
                        },
                    ) => left_source
                        .cmp(right_source)
                        .then_with(|| left_cell.cmp(right_cell))
                        .then_with(|| left_target.cmp(right_target)),
                    (
                        ActionDescriptor::FlySite {
                            source_site_instance_id: left_source,
                            target_cell: left_cell,
                        },
                        ActionDescriptor::FlySite {
                            source_site_instance_id: right_source,
                            target_cell: right_cell,
                        },
                    ) => left_source
                        .cmp(right_source)
                        .then_with(|| left_cell.cmp(right_cell)),
                    (
                        ActionDescriptor::ActivateDiscardRandomDamage {
                            discard_card_instance_id: left_discard,
                            source_instance_id: left_source,
                        },
                        ActionDescriptor::ActivateDiscardRandomDamage {
                            discard_card_instance_id: right_discard,
                            source_instance_id: right_source,
                        },
                    ) => left_discard
                        .cmp(right_discard)
                        .then_with(|| left_source.cmp(right_source)),
                    (
                        ActionDescriptor::ActivateDiscardToGainControl {
                            discard_card_instance_id: left_discard,
                            discard_zone: left_zone,
                            minion_instance_id: left_minion,
                        },
                        ActionDescriptor::ActivateDiscardToGainControl {
                            discard_card_instance_id: right_discard,
                            discard_zone: right_zone,
                            minion_instance_id: right_minion,
                        },
                    ) => left_discard
                        .cmp(right_discard)
                        .then_with(|| {
                            deck_zone_order(*left_zone).cmp(&deck_zone_order(*right_zone))
                        })
                        .then_with(|| left_minion.cmp(right_minion)),
                    (
                        ActionDescriptor::ActivateArtifactDamage {
                            artifact_instance_id: left_artifact,
                            helper: left_helper,
                            target: left_target,
                        },
                        ActionDescriptor::ActivateArtifactDamage {
                            artifact_instance_id: right_artifact,
                            helper: right_helper,
                            target: right_target,
                        },
                    ) => left_artifact
                        .cmp(right_artifact)
                        .then_with(|| compare_unit_targets(left_helper, right_helper))
                        .then_with(|| compare_unit_targets(left_target, right_target)),
                    (
                        ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                            artifact_instance_id: left_artifact,
                            discard_card_instance_id: left_discard,
                            discard_zone: left_zone,
                            helper: left_helper,
                            target_location: left_location,
                        },
                        ActionDescriptor::ActivateArtifactDiscardAreaDamage {
                            artifact_instance_id: right_artifact,
                            discard_card_instance_id: right_discard,
                            discard_zone: right_zone,
                            helper: right_helper,
                            target_location: right_location,
                        },
                    ) => left_artifact
                        .cmp(right_artifact)
                        .then_with(|| left_discard.cmp(right_discard))
                        .then_with(|| {
                            deck_zone_order(*left_zone).cmp(&deck_zone_order(*right_zone))
                        })
                        .then_with(|| compare_unit_targets(left_helper, right_helper))
                        .then_with(|| left_location.cmp(right_location)),
                    (
                        ActionDescriptor::ActivateArtifactRollDamage {
                            artifact_instance_id: left_artifact,
                            direction: left_direction,
                            path: left_path,
                            pusher: left_pusher,
                        },
                        ActionDescriptor::ActivateArtifactRollDamage {
                            artifact_instance_id: right_artifact,
                            direction: right_direction,
                            path: right_path,
                            pusher: right_pusher,
                        },
                    ) => left_artifact
                        .cmp(right_artifact)
                        .then_with(|| {
                            direction_order(*left_direction).cmp(&direction_order(*right_direction))
                        })
                        .then_with(|| compare_json_array(left_path, right_path, Location::cmp))
                        .then_with(|| compare_unit_targets(left_pusher, right_pusher)),
                    (
                        ActionDescriptor::ActivateArtifactSacrificeControl {
                            artifact_instance_id: left_artifact,
                            target: left_target,
                        },
                        ActionDescriptor::ActivateArtifactSacrificeControl {
                            artifact_instance_id: right_artifact,
                            target: right_target,
                        },
                    ) => left_artifact
                        .cmp(right_artifact)
                        .then_with(|| compare_unit_targets(left_target, right_target)),
                    (
                        ActionDescriptor::ActivateAreaDamage {
                            source_instance_id: left_source,
                            target_location: left_location,
                        }
                        | ActionDescriptor::ActivateSparkmage {
                            source_instance_id: left_source,
                            target_location: left_location,
                        },
                        ActionDescriptor::ActivateAreaDamage {
                            source_instance_id: right_source,
                            target_location: right_location,
                        }
                        | ActionDescriptor::ActivateSparkmage {
                            source_instance_id: right_source,
                            target_location: right_location,
                        },
                    ) => left_source
                        .cmp(right_source)
                        .then_with(|| left_location.cmp(right_location)),
                    (
                        ActionDescriptor::CloseDefend {
                            original_target_participates: left,
                        },
                        ActionDescriptor::CloseDefend {
                            original_target_participates: right,
                        },
                    ) => left.cmp(right),
                    (
                        ActionDescriptor::ExtendChainMagic { target: left },
                        ActionDescriptor::ExtendChainMagic { target: right },
                    ) => compare_unit_targets(left, right),
                    (
                        ActionDescriptor::OrderTriggers {
                            source_instance_id: left_source,
                            trigger_instance_id: left_trigger,
                        },
                        ActionDescriptor::OrderTriggers {
                            source_instance_id: right_source,
                            trigger_instance_id: right_trigger,
                        },
                    ) => left_source
                        .cmp(right_source)
                        .then_with(|| match (left_trigger, right_trigger) {
                            (Some(left), Some(right)) => left.cmp(right),
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => Ordering::Equal,
                        }),
                    (
                        ActionDescriptor::ContinueBasicMovement {
                            unit_instance_id: left,
                        },
                        ActionDescriptor::ContinueBasicMovement {
                            unit_instance_id: right,
                        },
                    )
                    | (
                        ActionDescriptor::Intercept {
                            unit_instance_id: left,
                        },
                        ActionDescriptor::Intercept {
                            unit_instance_id: right,
                        },
                    )
                    | (
                        ActionDescriptor::ResolveRandomOutcome {
                            outcome_instance_id: left,
                        },
                        ActionDescriptor::ResolveRandomOutcome {
                            outcome_instance_id: right,
                        },
                    ) => left.cmp(right),
                    (
                        ActionDescriptor::ActivateProgram {
                            source_instance_id: left,
                            target: left_target,
                            target_location: left_location,
                            banished_instance_id: left_banished,
                            user_instance_id: left_user,
                        },
                        ActionDescriptor::ActivateProgram {
                            source_instance_id: right,
                            target: right_target,
                            target_location: right_location,
                            banished_instance_id: right_banished,
                            user_instance_id: right_user,
                        },
                    ) => left
                        .cmp(right)
                        .then_with(|| {
                            compare_optional_unit_targets(
                                left_target.as_ref(),
                                right_target.as_ref(),
                            )
                        })
                        .then_with(|| left_location.cmp(right_location))
                        .then_with(|| left_banished.cmp(right_banished))
                        .then_with(|| left_user.cmp(right_user)),
                    (
                        ActionDescriptor::ChooseAbility {
                            source_instance_id: left,
                            target: left_target,
                        },
                        ActionDescriptor::ChooseAbility {
                            source_instance_id: right,
                            target: right_target,
                        },
                    ) => left
                        .cmp(right)
                        .then_with(|| {
                            compare_optional_unit_targets(
                                left_target.as_ref(),
                                right_target.as_ref(),
                            )
                        }),
                    (ActionDescriptor::ChooseAbilityCard { source_instance_id: left, card_instance_id: left_card },
                     ActionDescriptor::ChooseAbilityCard { source_instance_id: right, card_instance_id: right_card }) => left_card.cmp(right_card).then_with(|| left.cmp(right)),
                    (ActionDescriptor::ChooseAbilityLocation { source_instance_id: left, location: left_location },
                     ActionDescriptor::ChooseAbilityLocation { source_instance_id: right, location: right_location }) => left_location.cmp(right_location).then_with(|| left.cmp(right)),
                    (
                        ActionDescriptor::ChooseAbilityDirection {
                            origin: left_origin,
                            shot_direction: left_direction,
                            source_instance_id: left,
                        },
                        ActionDescriptor::ChooseAbilityDirection {
                            origin: right_origin,
                            shot_direction: right_direction,
                            source_instance_id: right,
                        },
                    ) => left_origin
                        .cmp(right_origin)
                        .then_with(|| left_direction.cmp(right_direction))
                        .then_with(|| left.cmp(right)),
                    (
                        ActionDescriptor::ChooseArtifactEntry {
                            artifact_instance_id: left,
                            cell: left_cell,
                        },
                        ActionDescriptor::ChooseArtifactEntry {
                            artifact_instance_id: right,
                            cell: right_cell,
                        },
                    ) => left.cmp(right).then_with(|| left_cell.cmp(right_cell)),
                    (
                        ActionDescriptor::ChooseAbilityMay {
                            accept: left_accept,
                            source_instance_id: left,
                        },
                        ActionDescriptor::ChooseAbilityMay {
                            accept: right_accept,
                            source_instance_id: right,
                        },
                    ) => left_accept.cmp(right_accept).then_with(|| left.cmp(right)),
                    (
                        ActionDescriptor::ChooseAbilityDrawSplit {
                            sites: left_sites,
                            source_instance_id: left,
                            ..
                        },
                        ActionDescriptor::ChooseAbilityDrawSplit {
                            sites: right_sites,
                            source_instance_id: right,
                            ..
                        },
                    ) => left_sites.cmp(right_sites).then_with(|| left.cmp(right)),
                    (
                        ActionDescriptor::ChooseAbilityDraw {
                            source_instance_id: left,
                            zone: left_zone,
                        },
                        ActionDescriptor::ChooseAbilityDraw {
                            source_instance_id: right,
                            zone: right_zone,
                        },
                    ) => left
                        .cmp(right)
                        .then_with(|| deck_zone_order(*left_zone).cmp(&deck_zone_order(*right_zone))),
                    (
                        ActionDescriptor::ResolveStartTurnTrigger {
                            lure_destination: left_destination,
                            lure_target_instance_id: left_target,
                            source_instance_id: left,
                        },
                        ActionDescriptor::ResolveStartTurnTrigger {
                            lure_destination: right_destination,
                            lure_target_instance_id: right_target,
                            source_instance_id: right,
                        },
                    ) => left
                        .cmp(right)
                        .then_with(|| {
                            compare_optional_identities(left_target.as_ref(), right_target.as_ref())
                        })
                        .then_with(|| {
                            compare_optional_locations(*left_destination, *right_destination)
                        }),
                    (
                        ActionDescriptor::DeclareAttack { target: left },
                        ActionDescriptor::DeclareAttack { target: right },
                    ) => compare_targets(left, right),
                    (
                        ActionDescriptor::Draw { zone: left },
                        ActionDescriptor::Draw { zone: right },
                    ) => deck_zone_order(*left).cmp(&deck_zone_order(*right)),
                    (
                        ActionDescriptor::DiscardCard {
                            card_instance_id: left,
                            zone: left_zone,
                        },
                        ActionDescriptor::DiscardCard {
                            card_instance_id: right,
                            zone: right_zone,
                        },
                    ) => left
                        .cmp(right)
                        .then_with(|| deck_zone_order(*left_zone).cmp(&deck_zone_order(*right_zone))),
                    (
                        ActionDescriptor::ReplaceRubbleWithTopAtlasSite {
                            target_cell: left_cell,
                            target_rubble_instance_id: left_id,
                        },
                        ActionDescriptor::ReplaceRubbleWithTopAtlasSite {
                            target_cell: right_cell,
                            target_rubble_instance_id: right_id,
                        },
                    ) => left_cell
                        .cmp(right_cell)
                        .then_with(|| left_id.cmp(right_id)),
                    (
                        ActionDescriptor::ResolveGenesisSpell { choice: left },
                        ActionDescriptor::ResolveGenesisSpell { choice: right },
                    ) => left.cmp(right),
                    (
                        ActionDescriptor::ResolveGenesisSpellOrder { order: left },
                        ActionDescriptor::ResolveGenesisSpellOrder { order: right },
                    ) => compare_json_array(left, right, u8::cmp),
                    (
                        ActionDescriptor::ResolveGenesisToken {
                            choice: left_choice,
                        },
                        ActionDescriptor::ResolveGenesisToken {
                            choice: right_choice,
                        },
                    ) => left_choice.cmp(right_choice),
                    (
                        ActionDescriptor::ResolveRangedStep {
                            choice: left_choice,
                            path: left_path,
                            unit_instance_id: left_unit,
                            ..
                        },
                        ActionDescriptor::ResolveRangedStep {
                            choice: right_choice,
                            path: right_path,
                            unit_instance_id: right_unit,
                            ..
                        },
                    ) => left_choice
                        .cmp(right_choice)
                        .then_with(|| match (left_path, right_path) {
                            (Some(left), Some(right)) => {
                                compare_json_array(left, right, Location::cmp)
                            }
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => Ordering::Equal,
                        })
                        .then_with(|| left_unit.cmp(right_unit)),
                    (
                        ActionDescriptor::ResolveEndTurnAuraRandom {
                            aura_instance_id: left_aura,
                            outcome_instance_id: left_outcome,
                        },
                        ActionDescriptor::ResolveEndTurnAuraRandom {
                            aura_instance_id: right_aura,
                            outcome_instance_id: right_outcome,
                        },
                    ) => left_aura
                        .cmp(right_aura)
                        .then_with(|| left_outcome.cmp(right_outcome)),
                    (
                        ActionDescriptor::ResolveEndTurnAuraMove {
                            aura_instance_id: left_aura,
                            cells: left_cells,
                        },
                        ActionDescriptor::ResolveEndTurnAuraMove {
                            aura_instance_id: right_aura,
                            cells: right_cells,
                        },
                    ) => left_aura.cmp(right_aura).then_with(|| match (left_cells, right_cells) {
                        (Some(left), Some(right)) => compare_json_array(left, right, Cell::cmp),
                        (None, None) => Ordering::Equal,
                        (None, Some(_)) => Ordering::Less,
                        (Some(_), None) => Ordering::Greater,
                    }),
                    _ => Ordering::Equal,
                }),
        })
}

fn compare_mana_activations(
    left_amount: u64,
    left_unit: &IdentityHash,
    right_amount: u64,
    right_unit: &IdentityHash,
) -> Ordering {
    compare_json_integers(left_amount, right_amount).then_with(|| left_unit.cmp(right_unit))
}

fn compare_optional_genesis_choices(
    left: Option<GenesisTokenChoice>,
    right: Option<GenesisTokenChoice>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_summon_payments(
    left: Option<SummonPaymentMode>,
    right: Option<SummonPaymentMode>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_lower_regions(
    left: Option<LowerRegion>,
    right: Option<LowerRegion>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_unit_targets(
    left: Option<&UnitTarget>,
    right: Option<&UnitTarget>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => compare_unit_targets(left, right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_nullable_unit_targets(
    left: Option<&UnitTarget>,
    right: Option<&UnitTarget>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => compare_unit_targets(left, right),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

fn compare_projectiles(left: &ActionDescriptor, right: &ActionDescriptor) -> Ordering {
    let left = projectile_fields(left);
    let right = projectile_fields(right);
    left.direction
        .cmp(&right.direction)
        .then_with(|| compare_optional_flags(left.fight_on_arrival, right.fight_on_arrival))
        .then_with(|| compare_nullable_unit_targets(left.hit, right.hit))
        .then_with(|| compare_json_strings(left.kind, right.kind))
        .then_with(|| compare_json_array(left.path, right.path, Location::cmp))
        .then_with(|| left.shooter_instance_id.cmp(right.shooter_instance_id))
}

/// Orders a present `fightOnArrival` flag ahead of an absent one, matching canonical JSON where the
/// drag projectile's extra key precedes the `hit` key every projectile descriptor shares.
fn compare_optional_flags(left: Option<bool>, right: Option<bool>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

struct ProjectileFields<'a> {
    direction: ProjectileDirection,
    fight_on_arrival: Option<bool>,
    hit: Option<&'a UnitTarget>,
    kind: &'static str,
    path: &'a [Location],
    shooter_instance_id: &'a IdentityHash,
}

fn projectile_fields(action: &ActionDescriptor) -> ProjectileFields<'_> {
    match action {
        ActionDescriptor::ShootDamageProjectile {
            direction,
            hit,
            path,
            shooter_instance_id,
        } => ProjectileFields {
            direction: *direction,
            fight_on_arrival: None,
            hit: hit.as_ref(),
            kind: "shoot-damage-projectile",
            path,
            shooter_instance_id,
        },
        ActionDescriptor::ShootDragProjectile {
            direction,
            fight_on_arrival,
            hit,
            path,
            shooter_instance_id,
        } => ProjectileFields {
            direction: *direction,
            fight_on_arrival: Some(*fight_on_arrival),
            hit: hit.as_ref(),
            kind: "shoot-drag-projectile",
            path,
            shooter_instance_id,
        },
        ActionDescriptor::ShootProjectile {
            direction,
            hit,
            path,
            shooter_instance_id,
        } => ProjectileFields {
            direction: *direction,
            fight_on_arrival: None,
            hit: hit.as_ref(),
            kind: "shoot-projectile",
            path,
            shooter_instance_id,
        },
        _ => unreachable!("projectile fields are used only for projectile actions"),
    }
}

fn compare_optional_identities(
    left: Option<&IdentityHash>,
    right: Option<&IdentityHash>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_identity_arrays(
    left: Option<&[IdentityHash]>,
    right: Option<&[IdentityHash]>,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => compare_json_array(left, right, IdentityHash::cmp),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_cells(left: Option<Cell>, right: Option<Cell>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_deck_zones(left: Option<DeckZone>, right: Option<DeckZone>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => deck_zone_order(left).cmp(&deck_zone_order(right)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_locations(left: Option<Location>, right: Option<Location>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_optional_square_areas(left: Option<SquareArea>, right: Option<SquareArea>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => compare_json_array(&left, &right, Cell::cmp),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Groups descriptors by the first key of their canonical JSON object.
const fn descriptor_group(action: &ActionDescriptor) -> u8 {
    match action {
        ActionDescriptor::CastMagic { ally: Some(_), .. } => 0,
        ActionDescriptor::ActivateMana { .. } | ActionDescriptor::AllocateStrike { .. } => 1,
        ActionDescriptor::ActivateArtifactDamage { .. }
        | ActionDescriptor::ActivateArtifactDiscardAreaDamage { .. }
        | ActionDescriptor::ActivateArtifactRollDamage { .. }
        | ActionDescriptor::ActivateArtifactSacrificeControl { .. } => 2,
        ActionDescriptor::DropArtifacts { .. } | ActionDescriptor::PickUpArtifacts { .. } => 3,
        ActionDescriptor::Mulligan { .. } => 4,
        ActionDescriptor::CastArtifact {
            bearer: Some(_), ..
        } => 5,
        ActionDescriptor::BeginChainMagic { .. }
        | ActionDescriptor::CastArtifact { .. }
        | ActionDescriptor::CastMagic { .. }
        | ActionDescriptor::PlaySite { .. }
        | ActionDescriptor::SummonMinion { .. } => 6,
        ActionDescriptor::ShootDamageProjectile { .. }
        | ActionDescriptor::ShootDragProjectile { .. }
        | ActionDescriptor::ShootProjectile { .. } => 7,
        ActionDescriptor::ActivateDiscardRandomDamage { .. }
        | ActionDescriptor::ActivateDiscardToGainControl { .. } => 8,
        ActionDescriptor::Defend { .. } | ActionDescriptor::MoveAndAttack { .. } => 9,
        _ => 10,
    }
}

fn compare_card_prefix(left: &ActionDescriptor, right: &ActionDescriptor) -> Ordering {
    let (left_card, left_instance) = card_prefix(left);
    let (right_card, right_instance) = card_prefix(right);
    compare_json_strings(left_card, right_card).then_with(|| left_instance.cmp(right_instance))
}

/// Orders two caster-qualified card actions by every key preceding their first divergence.
fn compare_spellcast_prefix(left: &ActionDescriptor, right: &ActionDescriptor) -> Ordering {
    compare_card_prefix(left, right)
        .then_with(|| compare_optional_identities(caster_identity(left), caster_identity(right)))
}

/// Orders an uncarried Artifact conjuration against a summon sharing its card prefix.
fn compare_uncarried_artifact_with_summon(
    artifact: &ActionDescriptor,
    summon: &ActionDescriptor,
) -> Ordering {
    let ActionDescriptor::SummonMinion {
        cell: summon_cell,
        cells,
        ..
    } = summon
    else {
        unreachable!("artifact and summon ordering is used only for those actions");
    };
    let ActionDescriptor::CastArtifact {
        cell: artifact_cell,
        ..
    } = artifact
    else {
        unreachable!("artifact and summon ordering is used only for those actions");
    };
    compare_spellcast_prefix(artifact, summon)
        .then_with(|| compare_optional_cells(*artifact_cell, Some(*summon_cell)))
        // Footprint precedes "kind"; without it the kinds decide.
        .then(if cells.is_some() {
            Ordering::Greater
        } else {
            Ordering::Less
        })
}

/// A cell-qualified Pick Up precedes a Drop because "cell" precedes "kind".
const fn cell_qualified_pick_up_order(cell_qualified: bool) -> Ordering {
    if cell_qualified {
        Ordering::Greater
    } else {
        Ordering::Less
    }
}

fn caster_identity(action: &ActionDescriptor) -> Option<&IdentityHash> {
    match action {
        ActionDescriptor::BeginChainMagic {
            caster_instance_id, ..
        }
        | ActionDescriptor::CastArtifact {
            caster_instance_id, ..
        }
        | ActionDescriptor::CastMagic {
            caster_instance_id, ..
        }
        | ActionDescriptor::SummonMinion {
            caster_instance_id, ..
        } => Some(caster_instance_id),
        _ => None,
    }
}

fn card_prefix(action: &ActionDescriptor) -> (&str, &IdentityHash) {
    match action {
        ActionDescriptor::PlaySite {
            card_id,
            card_instance_id,
            ..
        }
        | ActionDescriptor::CastArtifact {
            card_id,
            card_instance_id,
            ..
        }
        | ActionDescriptor::CastAura {
            card_id,
            card_instance_id,
            ..
        }
        | ActionDescriptor::CastMagic {
            card_id,
            card_instance_id,
            ..
        }
        | ActionDescriptor::BeginChainMagic {
            card_id,
            card_instance_id,
            ..
        }
        | ActionDescriptor::SummonMinion {
            card_id,
            card_instance_id,
            ..
        } => (card_id, card_instance_id),
        _ => unreachable!("card prefix is used only for card actions"),
    }
}

const fn action_kind(action: &ActionDescriptor) -> u8 {
    match action {
        ActionDescriptor::ActivateAreaDamage { .. } => 0,
        ActionDescriptor::ActivateProgram { .. } => 54,
        // Never offered beside another kind, so its place among them decides nothing.
        ActionDescriptor::ChooseAbilityMay { .. } => 55,
        ActionDescriptor::ChooseAbilityDrawSplit { .. } => 56,
        ActionDescriptor::ChooseArtifactEntry { .. } => 57,
        ActionDescriptor::ChooseAbilityCard { .. } => 58,
        ActionDescriptor::ActivateArtifactDamage { .. } => 1,
        ActionDescriptor::ActivateArtifactDiscardAreaDamage { .. } => 2,
        ActionDescriptor::ActivateArtifactRollDamage { .. } => 3,
        ActionDescriptor::ActivateArtifactSacrificeControl { .. } => 51,
        ActionDescriptor::ActivateDiscardToGainControl { .. } => 52,
        ActionDescriptor::DeclineFilteredSitePlay => 53,
        ActionDescriptor::ActivateDiscardRandomDamage { .. } => 4,
        ActionDescriptor::ActivateMana { .. } => 5,
        ActionDescriptor::ActivateSiteDestruction { .. } => 6,
        ActionDescriptor::ActivateSparkmage { .. } => 7,
        ActionDescriptor::AllocateStrike { .. } => 8,
        ActionDescriptor::ChooseDamageModifier { .. } => 17,
        ActionDescriptor::BeginChainMagic { .. } => 9,
        ActionDescriptor::CastArtifact { .. } => 10,
        ActionDescriptor::CastAura { .. } => 11,
        ActionDescriptor::CastMagic { .. } => 12,
        ActionDescriptor::CloseDefend { .. } => 18,
        ActionDescriptor::CloseIntercept {} => 19,
        ActionDescriptor::ContinueBasicMovement { .. } => 20,
        ActionDescriptor::DeclareAttack { .. } => 21,
        ActionDescriptor::DeclineAttack => 22,
        ActionDescriptor::Defend { .. } => 23,
        ActionDescriptor::Draw { .. } => 24,
        ActionDescriptor::DrawSite => 25,
        ActionDescriptor::DrawSpell => 26,
        ActionDescriptor::DropArtifacts { .. } => 27,
        ActionDescriptor::EndTurn => 28,
        ActionDescriptor::ResolveEndTurnAuraMove { .. } => 46,
        ActionDescriptor::ResolveEndTurnAuraRandom { .. } => 47,
        ActionDescriptor::ResolveRandomOutcome { .. } => 48,
        ActionDescriptor::ResolveStartTurnTrigger { .. } => 49,
        ActionDescriptor::DiscardCard { .. } => 50,
        ActionDescriptor::ExtendChainMagic { .. } => 29,
        ActionDescriptor::FlySite { .. } => 30,
        ActionDescriptor::Intercept { .. } => 31,
        ActionDescriptor::OrderTriggers { .. } => 32,
        ActionDescriptor::ChooseAbility { .. } => 13,
        ActionDescriptor::ChooseAbilityDirection { .. } => 14,
        ActionDescriptor::ChooseAbilityDraw { .. } => 15,
        ActionDescriptor::ChooseAbilityLocation { .. } => 16,
        ActionDescriptor::PickUpArtifacts { .. } | ActionDescriptor::PlanRoute { .. } => 33,
        ActionDescriptor::ReplaceRubbleWithTopAtlasSite { .. } => 34,
        ActionDescriptor::ResolveChainMagic => 35,
        ActionDescriptor::ResolveGenesisSpell { .. } => 36,
        ActionDescriptor::ResolveGenesisSpellOrder { .. } => 37,
        ActionDescriptor::ResolveGenesisToken { .. } => 38,
        ActionDescriptor::ResolveRangedStep { .. } => 39,
        ActionDescriptor::Mulligan { .. } => 40,
        ActionDescriptor::PlaySite { .. } => 41,
        ActionDescriptor::ShootDamageProjectile { .. } => 42,
        ActionDescriptor::ShootDragProjectile { .. } => 43,
        ActionDescriptor::ShootProjectile { .. } => 44,
        ActionDescriptor::SummonMinion { .. } | ActionDescriptor::MoveAndAttack { .. } => 45,
    }
}

fn compare_targets(left: &CombatTarget, right: &CombatTarget) -> Ordering {
    left.instance_id()
        .cmp(right.instance_id())
        .then_with(|| target_kind(left).cmp(&target_kind(right)))
        .then_with(|| seat_order(left.seat()).cmp(&seat_order(right.seat())))
}

fn compare_unit_targets(left: &UnitTarget, right: &UnitTarget) -> Ordering {
    left.instance_id()
        .cmp(right.instance_id())
        .then_with(|| unit_target_kind(left).cmp(&unit_target_kind(right)))
        .then_with(|| seat_order(left.seat()).cmp(&seat_order(right.seat())))
}

const fn unit_target_kind(target: &UnitTarget) -> u8 {
    match target {
        UnitTarget::Avatar { .. } => 0,
        UnitTarget::Minion { .. } => 1,
    }
}

const fn target_kind(target: &CombatTarget) -> u8 {
    match target {
        CombatTarget::Avatar { .. } => 0,
        CombatTarget::Minion { .. } => 1,
        CombatTarget::Site { .. } => 2,
    }
}

const fn seat_order(seat: Seat) -> u8 {
    match seat {
        Seat::North => 0,
        Seat::South => 1,
    }
}

const fn deck_zone_order(zone: DeckZone) -> u8 {
    match zone {
        DeckZone::Atlas => 0,
        DeckZone::Spellbook => 1,
    }
}

fn carried_units_label(unit_instance_ids: &[IdentityHash]) -> String {
    match unit_instance_ids.len() {
        0 => String::new(),
        1 => "1 unit and ".to_owned(),
        count => format!("{count} units and "),
    }
}

fn compare_json_array<T>(left: &[T], right: &[T], compare: fn(&T, &T) -> Ordering) -> Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| compare(left, right))
        .find(|ordering| *ordering != Ordering::Equal)
        .unwrap_or_else(|| right.len().cmp(&left.len()))
}

fn compare_json_integers(left: u64, right: u64) -> Ordering {
    let (left_digits, left_start) = decimal_digits(left);
    let (right_digits, right_start) = decimal_digits(right);
    let left = &left_digits[left_start..];
    let right = &right_digits[right_start..];
    left.cmp(right)
}

fn decimal_digits(mut value: u64) -> ([u8; 20], usize) {
    let mut digits = [0; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return (digits, start);
        }
    }
}

fn compare_json_strings(left: &str, right: &str) -> Ordering {
    JsonStringBytes::new(left).cmp(JsonStringBytes::new(right))
}

struct JsonStringBytes<'a> {
    bytes: Bytes<'a>,
    escaped: [u8; 6],
    escaped_index: usize,
    escaped_len: usize,
    finished: bool,
}

impl<'a> JsonStringBytes<'a> {
    fn new(value: &'a str) -> Self {
        Self {
            bytes: value.bytes(),
            escaped: [0; 6],
            escaped_index: 0,
            escaped_len: 0,
            finished: false,
        }
    }
}

impl Iterator for JsonStringBytes<'_> {
    type Item = u8;

    fn next(&mut self) -> Option<Self::Item> {
        if self.escaped_index < self.escaped_len {
            let byte = self.escaped[self.escaped_index];
            self.escaped_index += 1;
            return Some(byte);
        }
        let Some(byte) = self.bytes.next() else {
            return (!std::mem::replace(&mut self.finished, true)).then_some(b'"');
        };
        let escaped: &[u8] = match byte {
            b'"' => br#"\""#,
            b'\\' => br"\\",
            0x08 => br"\b",
            b'\t' => br"\t",
            b'\n' => br"\n",
            0x0c => br"\f",
            b'\r' => br"\r",
            0x00..=0x1f => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                self.escaped = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 0xf) as usize],
                ];
                self.escaped_index = 1;
                self.escaped_len = self.escaped.len();
                return Some(self.escaped[0]);
            }
            _ => return Some(byte),
        };
        self.escaped[..escaped.len()].copy_from_slice(escaped);
        self.escaped_index = 1;
        self.escaped_len = escaped.len();
        Some(self.escaped[0])
    }
}

fn short_identity(identity: &IdentityHash) -> &str {
    &identity.as_str()[..15]
}

fn region_name(region: Region) -> &'static str {
    match region {
        Region::Surface => "surface",
        Region::Underground => "underground",
        Region::Underwater => "underwater",
        Region::Void => "void",
    }
}

const fn direction_name(direction: ProjectileDirection) -> &'static str {
    match direction {
        ProjectileDirection::East => "east",
        ProjectileDirection::North => "north",
        ProjectileDirection::South => "south",
        ProjectileDirection::West => "west",
    }
}

const fn direction_order(direction: ProjectileDirection) -> u8 {
    match direction {
        ProjectileDirection::East => 0,
        ProjectileDirection::North => 1,
        ProjectileDirection::South => 2,
        ProjectileDirection::West => 3,
    }
}

fn projectile_target_label(hit: Option<&UnitTarget>) -> String {
    hit.map_or_else(
        || "nothing".to_owned(),
        |target| {
            format!(
                "{} {}…",
                target.kind(),
                short_identity(target.instance_id())
            )
        },
    )
}

pub(crate) fn location_label(location: Location) -> String {
    if location.region == Region::Surface {
        location.cell.to_string()
    } else {
        format!("{} {}", location.cell, region_name(location.region))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use std::cmp::Ordering;

    use super::{ActionDescriptor, compare_canonical, compare_json_integers, compare_json_strings};
    use crate::canonical::canonical_json;

    #[test]
    fn draw_choice_native_order_matches_canonical_json() {
        let source = format!("sha256:{}", "a".repeat(64));
        let descriptors = [
            json!({"kind": "choose-ability", "sourceInstanceId": source}),
            json!({"kind": "choose-ability-draw", "sourceInstanceId": source, "zone": "spellbook"}),
            json!({"kind": "choose-ability-draw", "sourceInstanceId": source, "zone": "atlas"}),
            json!({"kind": "close-defend", "originalTargetParticipates": true}),
        ];
        let actions: Vec<ActionDescriptor> = descriptors
            .iter()
            .cloned()
            .map(|value| serde_json::from_value(value).unwrap())
            .collect();
        for left in &actions {
            for right in &actions {
                assert_eq!(
                    compare_canonical(left, right),
                    canonical_json(&serde_json::to_value(left).unwrap())
                        .unwrap()
                        .cmp(&canonical_json(&serde_json::to_value(right).unwrap()).unwrap())
                );
            }
        }
    }

    #[test]
    fn damage_modifier_choice_uses_numeric_canonical_order_and_wire_shape() {
        let low = ActionDescriptor::ChooseDamageModifier { modifier_index: 2 };
        let high = ActionDescriptor::ChooseDamageModifier { modifier_index: 10 };
        let close = ActionDescriptor::CloseDefend {
            original_target_participates: true,
        };
        let end_turn = ActionDescriptor::EndTurn;
        assert_eq!(
            serde_json::to_value(&low).unwrap(),
            json!({"kind": "choose-damage-modifier", "modifierIndex": 2})
        );
        assert_eq!(compare_canonical(&low, &high), Ordering::Greater);
        assert_eq!(compare_canonical(&low, &close), Ordering::Less);
        assert_eq!(compare_canonical(&low, &end_turn), Ordering::Less);
        assert_eq!(
            low.state_independent_label().as_deref(),
            Some("Choose damage modifier 2")
        );
    }

    const COMBAT_RESPONSE_FIXTURE: &str =
        include_str!("../../../tests/engine/fixtures/combat-response-action-v1.json");
    const SITE_DESTRUCTION_FIXTURE: &str =
        include_str!("../../../tests/engine/fixtures/site-destruction-action-v1.json");
    const RANDOM_CARD_DISCARD_SUMMON_FIXTURE: &str =
        include_str!("../../../tests/engine/fixtures/random-card-discard-summon-action-v1.json");

    #[test]
    fn native_site_destruction_order_should_match_typescript() {
        let fixture: Value =
            serde_json::from_str(SITE_DESTRUCTION_FIXTURE).expect("valid parity fixture");
        let mut actions = fixture["actions"]
            .as_array()
            .expect("fixture actions")
            .iter()
            .map(|action| {
                (
                    serde_json::from_value::<ActionDescriptor>(action["descriptor"].clone())
                        .expect("typed descriptor"),
                    action["actionId"].as_str().expect("action ID").to_owned(),
                )
            })
            .collect::<Vec<_>>();

        actions.sort_unstable_by(|(left, _), (right, _)| compare_canonical(left, right));

        assert_eq!(
            actions
                .into_iter()
                .map(|(_, action_id)| action_id)
                .collect::<Vec<_>>(),
            fixture["canonicalActionIds"]
                .as_array()
                .expect("canonical action IDs")
                .iter()
                .map(|action_id| action_id.as_str().expect("action ID").to_owned())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn native_random_card_discard_summon_order_should_match_typescript() {
        let fixture: Value =
            serde_json::from_str(RANDOM_CARD_DISCARD_SUMMON_FIXTURE).expect("valid parity fixture");
        let mut actions = fixture["actions"]
            .as_array()
            .expect("fixture actions")
            .iter()
            .map(|action| {
                (
                    serde_json::from_value::<ActionDescriptor>(action["descriptor"].clone())
                        .expect("typed descriptor"),
                    action["actionId"].as_str().expect("action ID").to_owned(),
                )
            })
            .collect::<Vec<_>>();

        actions.sort_unstable_by(|(left, _), (right, _)| compare_canonical(left, right));

        assert_eq!(
            actions
                .into_iter()
                .map(|(_, action_id)| action_id)
                .collect::<Vec<_>>(),
            fixture["canonicalActionIds"]
                .as_array()
                .expect("canonical action IDs")
                .iter()
                .map(|action_id| action_id.as_str().expect("action ID").to_owned())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn native_combat_response_order_should_match_typescript() {
        let fixture: Value =
            serde_json::from_str(COMBAT_RESPONSE_FIXTURE).expect("valid parity fixture");
        let mut actions = fixture["actions"]
            .as_array()
            .expect("fixture actions")
            .iter()
            .map(|action| {
                (
                    serde_json::from_value::<ActionDescriptor>(action["descriptor"].clone())
                        .expect("typed descriptor"),
                    action["actionId"].as_str().expect("action ID").to_owned(),
                )
            })
            .collect::<Vec<_>>();

        actions.sort_unstable_by(|(left, _), (right, _)| compare_canonical(left, right));

        assert_eq!(
            actions
                .into_iter()
                .map(|(_, action_id)| action_id)
                .collect::<Vec<_>>(),
            fixture["canonicalActionIds"]
                .as_array()
                .expect("canonical action IDs")
                .iter()
                .map(|action_id| action_id.as_str().expect("action ID").to_owned())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn cave_in_cast_magic_boundary_should_match_canonical_typescript_shape() {
        const CARD_INSTANCE_ID: &str =
            "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        const CASTER_INSTANCE_ID: &str =
            "sha256:2222222222222222222222222222222222222222222222222222222222222222";
        const FIRST_SITE_ID: &str =
            "sha256:3333333333333333333333333333333333333333333333333333333333333333";
        const SECOND_SITE_ID: &str =
            "sha256:4444444444444444444444444444444444444444444444444444444444444444";
        let descriptor = |cell: Option<&str>, site_id: &str| {
            let mut value = json!({
                "cardId": "cave-in",
                "cardInstanceId": CARD_INSTANCE_ID,
                "casterInstanceId": CASTER_INSTANCE_ID,
                "kind": "cast-magic",
            });
            if let Some(cell) = cell {
                value["targetLocation"] = json!({ "cell": cell, "region": "surface" });
                value["targetSiteInstanceId"] = json!(site_id);
            }
            serde_json::from_value::<ActionDescriptor>(value).expect("typed Cast Magic descriptor")
        };
        let cave_in = descriptor(Some("A1"), FIRST_SITE_ID);

        assert_eq!(
            serde_json::to_value(&cave_in).expect("serialized Cave-In descriptor"),
            json!({
                "cardId": "cave-in",
                "cardInstanceId": CARD_INSTANCE_ID,
                "casterInstanceId": CASTER_INSTANCE_ID,
                "kind": "cast-magic",
                "targetLocation": { "cell": "A1", "region": "surface" },
                "targetSiteInstanceId": FIRST_SITE_ID,
            })
        );
        assert_eq!(
            cave_in.state_independent_label().as_deref(),
            Some("Cast cave-in at A1 surface")
        );

        let mut descriptors = [
            cave_in,
            descriptor(Some("A1"), SECOND_SITE_ID),
            descriptor(Some("B1"), FIRST_SITE_ID),
            descriptor(None, FIRST_SITE_ID),
        ];
        let mut canonical = descriptors.clone();
        descriptors.sort_unstable_by(compare_canonical);
        canonical.sort_unstable_by_key(|candidate| {
            canonical_json(&serde_json::to_value(candidate).expect("serialized ordering candidate"))
                .expect("canonical ordering candidate")
        });

        assert_eq!(descriptors, canonical);
    }

    #[test]
    fn charge_magic_order_should_match_canonical_typescript_shape() {
        const CARD_ID: &str =
            "sha256:1111111111111111111111111111111111111111111111111111111111111111";
        const CASTER_ID: &str =
            "sha256:2222222222222222222222222222222222222222222222222222222222222222";
        const ALLY_ID: &str =
            "sha256:3333333333333333333333333333333333333333333333333333333333333333";
        let descriptor =
            |value| serde_json::from_value::<ActionDescriptor>(value).expect("typed descriptor");
        let charge = descriptor(json!({
            "ally": { "instanceId": ALLY_ID, "kind": "minion", "seat": "north" },
            "cardId": "charge",
            "cardInstanceId": CARD_ID,
            "casterInstanceId": CASTER_ID,
            "kind": "cast-magic",
        }));
        assert_eq!(
            charge.state_independent_label().as_deref(),
            Some("Cast charge to grant Charge to minion sha256:33333333…")
        );
        let mut descriptors = [
            descriptor(json!({
                "amount": 1,
                "kind": "activate-mana",
                "unitInstanceId": CASTER_ID,
            })),
            descriptor(json!({
                "atlasOrder": [],
                "kind": "mulligan",
                "spellbookOrder": [],
            })),
            descriptor(json!({
                "cardId": "ordinary",
                "cardInstanceId": CARD_ID,
                "casterInstanceId": CASTER_ID,
                "kind": "cast-magic",
            })),
            charge,
        ];
        let mut canonical = descriptors.clone();
        descriptors.sort_unstable_by(compare_canonical);
        canonical.sort_unstable_by_key(|candidate| {
            canonical_json(&serde_json::to_value(candidate).expect("serialized descriptor"))
                .expect("canonical descriptor")
        });

        assert_eq!(descriptors, canonical);
    }

    const CARD_A: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const CARD_B: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
    const CASTER_A: &str =
        "sha256:3333333333333333333333333333333333333333333333333333333333333333";
    const CASTER_B: &str =
        "sha256:4444444444444444444444444444444444444444444444444444444444444444";
    const ARTIFACT_A: &str =
        "sha256:5555555555555555555555555555555555555555555555555555555555555555";
    const ARTIFACT_B: &str =
        "sha256:6666666666666666666666666666666666666666666666666666666666666666";

    fn typed_descriptor(value: Value) -> ActionDescriptor {
        serde_json::from_value(value).expect("typed descriptor")
    }

    /// The Artifact conjure, Pick Up, and Drop shapes the ordering arms must separate.
    fn artifact_order_descriptors() -> Vec<ActionDescriptor> {
        let descriptor = typed_descriptor;
        let bearer = json!({ "instanceId": CASTER_B, "kind": "minion", "seat": "north" });
        let avatar = json!({ "instanceId": CASTER_A, "kind": "avatar", "seat": "north" });
        [
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "helper": bearer,
                "kind": "activate-artifact-damage",
                "target": avatar,
            }),
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "helper": bearer,
                "kind": "activate-artifact-damage",
                "target": bearer,
            }),
            json!({
                "artifactInstanceId": ARTIFACT_B,
                "helper": avatar,
                "kind": "activate-artifact-damage",
                "target": bearer,
            }),
            json!({
                "artifactInstanceIds": [ARTIFACT_A],
                "kind": "drop-artifacts",
                "unit": bearer,
            }),
            json!({
                "artifactInstanceIds": [ARTIFACT_A, ARTIFACT_B],
                "kind": "drop-artifacts",
                "unit": avatar,
            }),
            json!({
                "artifactInstanceIds": [ARTIFACT_A],
                "kind": "pick-up-artifacts",
                "unit": bearer,
            }),
            json!({
                "artifactInstanceIds": [ARTIFACT_A],
                "cell": "C4",
                "kind": "pick-up-artifacts",
                "unit": avatar,
            }),
            json!({
                "artifactInstanceIds": [ARTIFACT_A, ARTIFACT_B],
                "kind": "pick-up-artifacts",
                "unit": avatar,
            }),
            json!({
                "bearer": bearer,
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "kind": "cast-artifact",
                "manaCost": 2,
            }),
            json!({
                "bearer": avatar,
                "bearerCell": "C3",
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "kind": "cast-artifact",
                "manaCost": 2,
            }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "cell": "C3",
                "kind": "cast-artifact",
                "manaCost": 2,
            }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_B,
                "cell": "C4",
                "kind": "cast-artifact",
                "manaCost": 10,
            }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_B,
                "casterInstanceId": CASTER_A,
                "cell": "C3",
                "kind": "cast-artifact",
                "manaCost": 0,
            }),
        ]
        .map(descriptor)
        .to_vec()
    }

    /// The discard-funded Artifact activation shapes, whose Artifact identity key ties with the
    /// plain Artifact activation before their differing second keys separate them.
    fn artifact_discard_area_order_descriptors() -> Vec<ActionDescriptor> {
        let descriptor = typed_descriptor;
        let bearer = json!({ "instanceId": CASTER_B, "kind": "minion", "seat": "north" });
        let avatar = json!({ "instanceId": CASTER_A, "kind": "avatar", "seat": "north" });
        [
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "discardCardInstanceId": CARD_A,
                "discardZone": "atlas",
                "helper": bearer,
                "kind": "activate-artifact-discard-area-damage",
                "targetLocation": { "cell": "C3", "region": "surface" },
            }),
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "discardCardInstanceId": CARD_A,
                "discardZone": "atlas",
                "helper": bearer,
                "kind": "activate-artifact-discard-area-damage",
                "targetLocation": { "cell": "C3", "region": "underground" },
            }),
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "discardCardInstanceId": CARD_A,
                "discardZone": "spellbook",
                "helper": avatar,
                "kind": "activate-artifact-discard-area-damage",
                "targetLocation": { "cell": "C4", "region": "surface" },
            }),
            json!({
                "artifactInstanceId": ARTIFACT_A,
                "discardCardInstanceId": CARD_B,
                "discardZone": "atlas",
                "helper": bearer,
                "kind": "activate-artifact-discard-area-damage",
                "targetLocation": { "cell": "C3", "region": "surface" },
            }),
            json!({
                "artifactInstanceId": ARTIFACT_B,
                "discardCardInstanceId": CARD_B,
                "discardZone": "atlas",
                "helper": bearer,
                "kind": "activate-artifact-discard-area-damage",
                "targetLocation": { "cell": "C3", "region": "surface" },
            }),
        ]
        .map(descriptor)
        .to_vec()
    }

    /// Neighbouring non-Artifact actions whose canonical keys interleave with the Artifact ones.
    fn artifact_neighbour_descriptors() -> Vec<ActionDescriptor> {
        let descriptor = typed_descriptor;
        let bearer = json!({ "instanceId": CASTER_B, "kind": "minion", "seat": "north" });
        [
            json!({ "amount": 1, "kind": "activate-mana", "unitInstanceId": CASTER_A }),
            json!({ "atlasOrder": [], "kind": "mulligan", "spellbookOrder": [] }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "kind": "cast-magic",
            }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "kind": "begin-chain-magic",
                "target": bearer,
            }),
            json!({ "cardId": "sword", "cardInstanceId": CARD_A, "cell": "C3", "kind": "play-site" }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "cell": "C3",
                "kind": "summon-minion",
                "manaCost": 1,
            }),
            json!({
                "cardId": "sword",
                "cardInstanceId": CARD_A,
                "casterInstanceId": CASTER_A,
                "cell": "C3",
                "cells": ["C3", "C4", "D3", "D4"],
                "kind": "summon-minion",
                "manaCost": 1,
            }),
        ]
        .map(descriptor)
        .to_vec()
    }

    #[test]
    fn artifact_action_order_should_match_canonical_json_for_every_pair() {
        let mut descriptors = artifact_order_descriptors();
        descriptors.extend(artifact_discard_area_order_descriptors());
        descriptors.extend(artifact_neighbour_descriptors());
        let canonical = |candidate: &ActionDescriptor| {
            canonical_json(&serde_json::to_value(candidate).expect("serialized descriptor"))
                .expect("canonical descriptor")
        };

        for left in &descriptors {
            for right in &descriptors {
                assert_eq!(
                    compare_canonical(left, right),
                    canonical(left).cmp(&canonical(right)),
                    "{} compared with {}",
                    canonical(left),
                    canonical(right)
                );
            }
        }
    }

    #[test]
    fn ability_choice_order_matches_canonical_json_with_trigger_order_actions() {
        let actions = [
            json!({"kind":"choose-ability", "sourceInstanceId":CARD_A}),
            json!({"kind":"choose-ability-draw", "sourceInstanceId":CARD_A, "zone":"atlas"}),
            json!({"kind":"choose-ability-direction", "sourceInstanceId":CARD_A, "shotDirection":"east", "origin":"B1"}),
            json!({"kind":"choose-ability-direction", "sourceInstanceId":CARD_B, "shotDirection":"east", "origin":"A2"}),
            json!({"kind":"choose-ability-direction", "sourceInstanceId":CARD_A, "shotDirection":"west", "origin":"A1"}),
            json!({"kind":"choose-ability-location", "sourceInstanceId":CARD_A, "location":{"cell":"A1","region":"surface"}}),
            json!({"kind":"choose-ability-location", "sourceInstanceId":CARD_B, "location":{"cell":"A1","region":"surface"}}),
            json!({"kind":"choose-ability-location", "sourceInstanceId":CARD_A, "location":{"cell":"A1","region":"underground"}}),
            json!({"kind":"choose-ability-location", "sourceInstanceId":CARD_A, "location":{"cell":"A1","region":"underwater"}}),
            json!({"kind":"choose-ability-location", "sourceInstanceId":CARD_A, "location":{"cell":"B1","region":"void"}}),
            json!({"kind":"choose-damage-modifier", "modifierIndex":2}),
            json!({"kind":"close-defend", "originalTargetParticipates":true}),
            json!({"kind":"end-turn"}),
            json!({"kind":"choose-ability", "sourceInstanceId":CARD_A,
                "target":{"instanceId":CASTER_A, "kind":"avatar", "seat":"north"}}),
            json!({"kind":"choose-ability", "sourceInstanceId":CARD_B,
                "target":{"instanceId":CASTER_B, "kind":"minion", "seat":"south"}}),
            json!({"kind":"order-triggers", "sourceInstanceId":CARD_A}),
            json!({"kind":"order-triggers", "sourceInstanceId":CARD_A,
                "triggerInstanceId":CARD_B}),
        ]
        .map(typed_descriptor);
        for left in &actions {
            for right in &actions {
                let encoded = |value: &ActionDescriptor| {
                    canonical_json(&serde_json::to_value(value).unwrap()).unwrap()
                };
                assert_eq!(
                    compare_canonical(left, right),
                    encoded(left).cmp(&encoded(right))
                );
            }
        }
    }

    #[test]
    fn native_string_order_should_match_canonical_json_escaping() {
        let values = ["", " ", "a", "a ", "a\n", "a\"", "a\\", "é"];
        for left in values {
            for right in values {
                let left_json =
                    serde_json::to_string(&json!({ "cardId": left })).expect("left canonical JSON");
                let right_json = serde_json::to_string(&json!({ "cardId": right }))
                    .expect("right canonical JSON");
                assert_eq!(
                    compare_json_strings(left, right),
                    left_json.cmp(&right_json),
                    "{left:?} compared with {right:?}"
                );
            }
        }
    }

    #[test]
    fn native_integer_order_should_match_typescript_locale_prefixes() {
        let values = [0, 1, 2, 9, 10, 11, 20, u64::MAX];
        for left in values {
            for right in values {
                let expected = left.to_string().cmp(&right.to_string());
                assert_eq!(
                    compare_json_integers(left, right),
                    expected,
                    "{left} compared with {right}"
                );
            }
        }
    }
}
