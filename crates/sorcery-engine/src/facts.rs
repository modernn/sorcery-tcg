//! Validated, normalized card facts used by the authoritative engine.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use crate::board::JoinedEdges;
use serde_json::{Map, Value};

use crate::deck::Rarity;

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_SAFE_INTEGER_F64: f64 = 9_007_199_254_740_991.0;
const MAX_COMBAT_STAT: u64 = 100;
const MAX_DECK_CARDS: u64 = 200;

const ELEMENT_FIELDS: [&str; 4] = ["earth", "fire", "water", "air"];

/// An elemental threshold or affinity in canonical rules order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum Element {
    /// Earth.
    Earth,
    /// Fire.
    Fire,
    /// Water.
    Water,
    /// Air.
    Air,
}

impl Element {
    const ALL: [Self; 4] = [Self::Earth, Self::Fire, Self::Water, Self::Air];

    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "earth" => Some(Self::Earth),
            "fire" => Some(Self::Fire),
            "water" => Some(Self::Water),
            "air" => Some(Self::Air),
            _ => None,
        }
    }
}

/// A compact set of elements.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ElementSet(u8);

impl ElementSet {
    /// Returns whether the set contains `element`.
    #[must_use]
    pub const fn contains(self, element: Element) -> bool {
        self.0 & (1 << element.index()) != 0
    }

    /// Returns whether the two sets share any element.
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Returns this set with `element` present.
    #[must_use]
    pub const fn with(self, element: Element) -> Self {
        Self(self.0 | (1 << element.index()))
    }

    /// Returns this set with `element` absent.
    #[must_use]
    pub const fn without(self, element: Element) -> Self {
        Self(self.0 & !(1 << element.index()))
    }

    /// Returns a set that contains only `element`.
    #[must_use]
    pub const fn only(element: Element) -> Self {
        Self(0).with(element)
    }

    /// Returns an empty elemental set.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Iterates present elements in canonical rules order.
    pub fn iter(self) -> impl Iterator<Item = Element> {
        Element::ALL
            .into_iter()
            .filter(move |element| self.contains(*element))
    }
}

/// Four elemental thresholds stored as Earth, Fire, Water, Air.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Thresholds([u64; 4]);

impl Thresholds {
    /// Returns the threshold for `element`.
    #[must_use]
    pub const fn get(self, element: Element) -> u64 {
        self.0[element.index()]
    }

    /// Returns thresholds in canonical Earth, Fire, Water, Air order.
    #[must_use]
    pub const fn canonical(self) -> [u64; 4] {
        self.0
    }
}

/// A validated card definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CardFacts {
    /// Avatar facts.
    Avatar(AvatarFacts),
    /// Artifact facts.
    Artifact(ArtifactFacts),
    /// Aura facts.
    Aura(AuraFacts),
    /// Magic facts.
    Magic(MagicFacts),
    /// Minion facts.
    Minion(MinionFacts),
    /// Site facts.
    Site(SiteFacts),
}

/// Avatar facts.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "named normalized rule facts avoid invalid Option<bool> states"
)]
pub struct AvatarFacts {
    /// An ability that triggers when something happens.
    pub moment: Option<std::sync::Arc<crate::ability::MomentAbility>>,
    /// What it does all the time.
    pub static_program: Option<std::sync::Arc<crate::ability::StaticProgram>>,
    pub activated_program: Option<ActivatedAbility>,
    pub damage_prevention: Option<DamagePrevention>,
    pub attack: u8,
    pub defense: u8,
    pub draw_spell: bool,
    pub earth_site_play_creates_adjacent_rubble: bool,
    pub life: u8,
    pub replace_adjacent_rubble_with_top_atlas_site: bool,
    pub tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn: bool,
}

/// Scope for a bounded site count query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteCountScope {
    Adjacent,
    Nearby,
    Realm,
}

/// Controller relation for a bounded site count query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteCountController {
    Any,
    Controlled,
    Enemy,
}

/// Occupant relation for a bounded site count query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteCountOccupant {
    Any,
    EnemyAtop,
}

/// Strict, finite selector used by supported site-count effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SiteCountQuery {
    pub scope: SiteCountScope,
    pub same_card: bool,
    pub controller: SiteCountController,
    pub occupant: SiteCountOccupant,
}

/// Closed, non-interrupting effect supported when a minion enters a site.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteEntryEffect {
    /// The entering minion permanently gains Stealth.
    GrantStealthToEnteringMinion,
}

/// Usage limit for a site's entry effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SiteEntryUsage {
    /// Resolve the effect for every qualifying entry.
    EveryEntry,
    /// Resolve the effect only for the first qualifying entry of this site incarnation.
    FirstEntry,
}

/// Site facts.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "named rule facts are clearer and safer than positional bits"
)]
pub struct SiteFacts {
    /// Printed rarity, when given.
    pub rarity: Option<Rarity>,
    /// An ability that triggers when something happens.
    pub moment: Option<std::sync::Arc<crate::ability::MomentAbility>>,
    /// An ability units near it have because of it.
    pub lent: Option<std::sync::Arc<crate::ability::LentAbility>>,
    /// What it does all the time.
    pub static_program: Option<std::sync::Arc<crate::ability::StaticProgram>>,
    /// The printed activated ability of this site.
    pub activated_program: Option<ActivatedAbility>,
    /// Complete printed subtype characteristics when supplied by a binding.
    pub subtypes: Option<Box<[String]>>,
    pub affinity: [u8; 4],
    pub airborne_minions_atop_move_freely_away: bool,
    pub blocks_ground_minion_entry_while_minion_atop: bool,
    pub cannot_be_moved_destroyed_or_modified: bool,
    pub connects_burrowed_allies: bool,
    pub elements: ElementSet,
    /// The lower of its controller's affinities for these two elements equals the higher.
    pub evens_affinity: Option<(Element, Element)>,
    pub fly_to_nearby_void_once_per_turn_at_air_threshold: bool,
    pub genesis_discard_top_spells: bool,
    pub genesis_draw_spell_per_adjacent_same_card: bool,
    pub genesis_enemies_lose_stealth: bool,
    pub genesis_gain_mana: Option<u8>,
    pub genesis_gain_mana_per_site: Option<SiteCountQuery>,
    pub genesis_gain_mana_if_only_controlled_copy: bool,
    pub genesis_heal_nearby_avatars: bool,
    pub genesis_immobilize_nearby_until_next_turn: bool,
    pub genesis_cast_minions_up_to_power_two_to_any_site_this_turn: bool,
    pub genesis_may_bottom_next_spell: bool,
    pub genesis_pay_one_mana_to_summon_token: Option<String>,
    /// The site's Genesis as an authored program.
    pub genesis_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    /// What it does as its controller's turn starts.
    pub at_start_of_controller_turn_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    /// What it does as its controller's turn ends.
    pub at_end_of_controller_turn_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    pub genesis_reorder_next_spells: bool,
    pub is_tower: bool,
    /// Its name has the word that cards about Rivers look for.
    pub is_river: bool,
    pub minions_here_gain_voidwalk_until_leaving_void: bool,
    /// A disabled minion here stays disabled until it leaves, and no longer.
    pub disabled_here_until_leaving: bool,
    pub ordinary: bool,
    pub ordinary_minion_mana_discount: bool,
    /// This card may also be played at an empty corner of the realm.
    pub playable_at_realm_corner: bool,
    pub prevents_units_with_power_at_least_from_entering: Option<u8>,
    pub ranged_units_here_range_bonus: bool,
    pub sacrifice_to_destroy_nearby_site: bool,
    /// It enters with a Ward, unless it enters without its abilities.
    pub ward: bool,
    pub site_entry_effect: Option<SiteEntryEffect>,
    pub site_entry_usage: SiteEntryUsage,
    pub unique_or_legendary: bool,
    /// It enters face down and passes for an Ordinary site of its element without abilities until
    /// its controller springs it, which is its activated ability.
    pub trap: bool,
}

/// The single supported effect carried by an Artifact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactEffect {
    AtEndOfControllerTurnUntapNearbyAllies,
    AtEndOfEachTurnSiteControllerLosesLife(u8),
    AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(u8),
    BearerControllerChoosesExtraRandomOutcome,
    ReturnToOwnerHandAfterEachTurn,
    /// The artifact has only composable bearer modifiers and no standalone effect.
    PassiveModifiers,
    GrantsBearerLethal,
    GrantsBearerPowerTwo,
    NearbyMinionsMustAttackIfAble,
    NearbyStrikesAgainstUnitsDealDoubleDamage,
    SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves,
    /// Once carried, its bearer may sacrifice it to cast one Ordinary spell of the collection.
    SacrificeToCastOrdinaryFromCollection,
    /// When its bearer comes up to the surface, it is sacrificed for that many cards.
    SurfacedSacrificeToDraw(u8),
    TapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps,
    TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree,
    TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour,
}

/// Composable modifiers applied when this artifact's bearer strikes a unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BearerUnitStrike {
    pub damage_bonus: u8,
    pub first_strike: bool,
    pub destroy_after_strike: bool,
}

/// Which minions a card in hand can be put onto, for the difference of the two costs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnsFromHand {
    /// One of these; `Bear` also fits a minion marked as one.
    pub subtypes: Box<[String]>,
    /// Affinity its player needs.
    pub thresholds: Thresholds,
}

/// Artifact facts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactFacts {
    /// An ability that triggers when something happens.
    pub moment: Option<std::sync::Arc<crate::ability::MomentAbility>>,
    /// An ability units near it have because of it.
    pub lent: Option<std::sync::Arc<crate::ability::LentAbility>>,
    /// What it does all the time.
    pub static_program: Option<std::sync::Arc<crate::ability::StaticProgram>>,
    /// Total power this Artifact adds to each unit that carries it.
    pub bearer_power_bonus: Option<u8>,
    /// Restricted casting permission supplied to the current bearer.
    pub bearer_spellcaster_elements: Option<ElementSet>,
    pub bearer_unit_strike: Option<BearerUnitStrike>,
    pub cannot_be_carried: bool,
    /// How it enters when it is cast, instead of the usual surface or bearer.
    pub cast_entry: Option<CastEntry>,
    pub elements: Option<ElementSet>,
    pub effect: ArtifactEffect,
    /// Printed cost; absence is only admitted for generated tokens.
    pub mana_cost: Option<u64>,
    pub token: bool,
    pub nearby_strikes_against_units_deal_double_damage: bool,
    pub rarity: Option<Rarity>,
    pub subtypes: Option<Box<[String]>>,
    pub thresholds: Thresholds,
}

/// The single supported effect carried by an Aura.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuraEffect {
    /// Only its `staticProgram`.
    Continuous,
    SilenceMinionsAtAffectedSites,
    /// Minions and artifacts on the surface of an affected site, Rubble included.
    DisableMinionsAndArtifactsAtopAffectedSites,
    SilenceAffectedSitesAndArtifactsThere,
    AffectedSitesAreFlooded,
    AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold,
    AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities,
    AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree,
    AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree,
    AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf,
    ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns,
    /// Written as an `atEntersPlaceProgram`: a minion that enters an affected water site is
    /// submerged, then this returns to its owner's hand.
    AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf,
    /// Affected sites and the units atop them can't be attacked or intercepted. It destroys itself
    /// at the start of its controller's turn.
    ShelterAffectedSitesUntilControllerTurn,
    /// On one site. At the start of its controller's turn it deals these amounts to each unit at
    /// its own site, the sites beside it and the ones at its corners, at every level, and then
    /// destroys everything at its own site and itself.
    AtStartOfControllerTurnErupt([u8; 3]),
    /// At the end of every turn it deals the first amount to each minion on the surface of its
    /// squares and the second to each other minion on the surface. Then it moves one column west
    /// or is dispelled.
    AtEndOfEachTurnScorchThenMoveWest([u8; 2]),
}

/// Aura facts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuraFacts {
    /// An ability that triggers when something happens.
    pub moment: Option<std::sync::Arc<crate::ability::MomentAbility>>,
    /// An ability units near it have because of it.
    pub lent: Option<std::sync::Arc<crate::ability::LentAbility>>,
    /// What it does all the time.
    pub static_program: Option<std::sync::Arc<crate::ability::StaticProgram>>,
    pub effect: AuraEffect,
    /// The card's own elements, when listed; a threshold of an element also gives it.
    pub elements: Option<ElementSet>,
    pub mana_cost: u64,
    pub ordinary: bool,
    pub rarity: Option<Rarity>,
    pub thresholds: Thresholds,
}

/// The single supported effect carried by Magic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MagicEffect {
    Program(std::sync::Arc<crate::ability::AbilityProgram>),
    BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps,
    BurrowAllMinionsAndArtifactsAtTargetLandSite,
    BurrowTargetAdjacentMinion,
    BurrowTargetMinionOrArtifact,
    DamageChainNearbyUnits,
    DamageEachAbovegroundMinionOne,
    DamageEachUnitAtLocationWithinTwoSteps(u8),
    DamageRandomUnitAtLocation(u8),
    DamageTargetUnit {
        amount: u8,
        target_nearby: bool,
        untap_target_minion_after_damage: bool,
    },
    DestroyArtifactsAndAurasAtLocationWithinTwoSteps,
    DestroyMinionsAtWaterSiteWithinTwoSteps,
    DestroyOwnArtifactAtLocationForAreaDamage(u8),
    DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps,
    DestroyTargetArtifact,
    DestroyTargetAura,
    DestroyTargetSite,
    DestroyTargetSiteWithDamageGrid([u8; 5]),
    DisableTargetMinionWithinTwoStepsUntilDamaged,
    DisableTargetNearbyMinionUntilNextTurn,
    DrawSites(u8),
    DrawSiteThenMayPlayLandSite,
    DrawSiteThenMayPlayWaterSite,
    DrawSpells(u8),
    FightAllyWithAdjacentEnemy,
    GainControlOfTargetEnemyMinionThisTurn,
    GainControlOfTargetEnemyMinionUntilStealthLost,
    GainControlOfTargetNearbyMinion,
    GrantAirborneToAllyThisTurn,
    GrantAirborneToAllyThisTurnThenDrawSpell,
    GrantAirborneToTargetMinion,
    GrantChargeToAllyThisTurn,
    GrantFirstStrikeToAllyThisTurn,
    GrantLethalToAllyThisTurn,
    GrantLethalToAllyThisTurnThenDrawSpell,
    GrantDoubleDamageToAllyNextStrikeThisTurn,
    GrantMovementOneToAllyThisTurnThenDrawSpell,
    GrantPowerTwoToAllyThisTurn,
    GrantPowerTwoToAllyThisTurnThenDrawSpell,
    GrantRangedToAllyThisTurn,
    GrantStealthToAlliedMinionsThenDrawSpell,
    GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell,
    GrantStealthToTargetMinion,
    GrantWardToTargetMinion,
    WardEachAlliedMinionAtTargetWaterSite,
    WardNearbyMinionOrSite,
    HealController(u8),
    HealTargetMinion(u8),
    KillMortalMinionsAtLocationWithinTwoSteps,
    KillTargetMinion,
    KillTargetWoundedMinion,
    LeapAttackAlly,
    LureEnemyMinionOneStepCloser,
    MillSites(u8),
    MillSpells(u8),
    ReturnMinionFromOwnCemetery,
    ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell,
    ReturnTargetArtifactFromOwnCemetery,
    ReturnTargetAuraFromOwnCemetery,
    ReturnTargetMagicFromOwnCemetery,
    ReturnTargetArtifactToOwnerHand,
    ReturnTargetAuraToOwnerHand,
    ReturnTargetMinionToOwnerHand,
    ReturnTargetSiteFromOwnCemetery,
    ReturnTargetSiteToOwnerHand,
    AllyStrikesEachEnemyAtItsLocation,
    AllySubmergesTargetNearbyMinion,
    AllyTakesUpToTwoSteps,
    TeleportTargetMinionArtifactOrAuraOneDiagonal,
    SubmergeTargetMinion,
    SummonRandomMinionFromAnyCemetery,
    SummonTokenToAlliedMinionThenDrawSpell(String),
    SummonTokenToEachControlledSiteBorderingEnemySite(String),
    TargetPlayerDiscardsCards(u8),
    TargetPlayerDrawsSites(u8),
    TargetPlayerDrawsSpells(u8),
    TargetPlayerGainsLife(u8),
    TargetPlayerLosesLife(u8),
    SilenceAndTapNearbyMinionThenMayDrawSpell,
    TapTargetMinion,
    TeleportAllyToTargetSite,
    TeleportNearbyAllyThenDrawCard,
    UntapTargetMinion,
}

/// Magic facts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MagicFacts {
    /// Minions with one of these subtypes may cast it too, whatever else they can do; `*` is
    /// every allied minion that isn't disabled.
    pub also_cast_by: Vec<String>,
    /// Its owner may cast it from their cemetery, and then it is banished.
    pub cast_from_cemetery_then_banished: bool,
    pub discard_card_as_additional_cost: bool,
    pub effect: MagicEffect,
    /// The card's own elements, when listed; a threshold of an element also gives it.
    pub elements: Option<ElementSet>,
    pub mana_cost: u64,
    pub ordinary: bool,
    pub rarity: Option<Rarity>,
    pub pay_life_as_additional_cost: Option<u8>,
    pub thresholds: Thresholds,
}

impl CardFacts {
    /// The ability of the card that triggers when something happens.
    #[must_use]
    pub fn moment(&self) -> Option<&std::sync::Arc<crate::ability::MomentAbility>> {
        match self {
            Self::Artifact(facts) => facts.moment.as_ref(),
            Self::Aura(facts) => facts.moment.as_ref(),
            Self::Avatar(facts) => facts.moment.as_ref(),
            Self::Minion(facts) => facts.moment.as_ref(),
            Self::Site(facts) => facts.moment.as_ref(),
            Self::Magic(_) => None,
        }
    }

    /// The ability the card gives to units near it.
    #[must_use]
    pub fn lent(&self) -> Option<&crate::ability::LentAbility> {
        match self {
            Self::Artifact(facts) => facts.lent.as_deref(),
            Self::Aura(facts) => facts.lent.as_deref(),
            Self::Minion(facts) => facts.lent.as_deref(),
            Self::Site(facts) => facts.lent.as_deref(),
            Self::Avatar(_) | Self::Magic(_) => None,
        }
    }

    /// Whether damage from this card is damage of an element: one of the card's own elements
    /// or thresholds. Absent when the card doesn't list its elements and that could matter.
    /// An avatar has no element, and one naming the element of its damage is asked elsewhere.
    #[must_use]
    pub fn deals_element(&self, element: Element) -> Option<bool> {
        let (thresholds, elements) = match self {
            Self::Avatar(_) => return Some(false),
            Self::Site(facts) => return Some(facts.elements.contains(element)),
            Self::Artifact(facts) => (facts.thresholds, facts.elements),
            Self::Aura(facts) => (facts.thresholds, facts.elements),
            Self::Magic(facts) => (facts.thresholds, facts.elements),
            Self::Minion(facts) => (facts.thresholds, facts.elements),
        };
        if thresholds.get(element) > 0 {
            return Some(true);
        }
        elements.map(|elements| elements.contains(element))
    }
}

/// A minion's alternative summon payment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlternativeSummonPayment {
    DiscardRandomCardInsteadOfMana,
    SacrificeMinionAtSummoningLocationForManaDiscountTwo,
}

/// A minion's end-turn Stealth rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EndTurnStealth {
    Always,
    IfNoEnemiesNearby,
}

/// A minion's basic movement restriction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BasicMovementRestriction {
    ForwardOnly,
    SidewaysOnly,
}

/// A minion's required cast region.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequiredCastRegion {
    Underground,
    Underwater,
}

/// Source predicates evaluated separately from damage modification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DamageSourceFilter {
    RangedStrikes,
    Magic(Option<Element>),
}

/// A unit's single supported printed damage-prevention rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DamagePrevention {
    TakesLessDamage(u8),
    PreventsDamageFrom(DamageSourceFilter),
    PreventsDamageFromUnitsWithPowerAtLeast(u8),
    Ward,
}

/// A continuous nearby protection grant from a minion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NearbyDamagePrevention {
    pub allied_only: bool,
    pub recipient_subtype: Option<String>,
    pub prevention: DamagePrevention,
}

/// Minion facts.
#[derive(Clone, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "named normalized rule facts avoid invalid Option<bool> states"
)]
pub struct MinionFacts {
    /// An ability that triggers when something happens.
    pub moment: Option<std::sync::Arc<crate::ability::MomentAbility>>,
    /// An ability units near it have because of it.
    pub lent: Option<std::sync::Arc<crate::ability::LentAbility>>,
    pub disabled_unless_adjacent_allied_spellcaster: bool,
    pub airborne: bool,
    pub alternative_summon_payment: Option<AlternativeSummonPayment>,
    pub at_end_of_controller_turn_controller_gains_life: Option<u8>,
    pub at_end_of_controller_turn_controller_loses_life: Option<u8>,
    pub at_end_of_controller_turn_damage_each_other_unit_here: Option<u8>,
    /// Ordered program triggered at the end of its controller's turn.
    pub at_end_of_controller_turn_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    /// Ordered program triggered at the start of its controller's turn.
    /// What the minion does whenever it survives a group of damage.
    pub after_surviving_damage_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    pub at_start_of_controller_turn_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    /// What happens when it enters a place.
    pub at_enters_place: Option<crate::ability::EntersPlaceAbility>,
    pub at_start_of_controller_turn_controller_gains_life: Option<u8>,
    pub at_start_of_controller_turn_controller_gains_mana: Option<u8>,
    pub at_start_of_controller_turn_controller_loses_life: Option<u8>,
    pub at_start_of_controller_turn_damage_each_other_unit_here: Option<u8>,
    pub at_start_of_controller_turn_draw_sites: Option<u8>,
    pub at_start_of_controller_turn_draw_spells: Option<u8>,
    pub at_start_of_controller_turn_mill_sites: Option<u8>,
    pub at_start_of_controller_turn_mill_spells: Option<u8>,
    pub at_start_of_controller_turn_lure_nearby_enemy_minion: bool,
    pub at_start_of_controller_turn_teleport_to_random_site_or_void: bool,
    pub attack: u8,
    pub burrowing: bool,
    pub cannot_attack_sites: bool,
    pub cannot_defend: bool,
    pub cannot_defend_or_intercept: bool,
    pub charge: bool,
    pub joined_edges: JoinedEdges,
    /// Projectiles it shoots may go over the top edge to the bottom one and back.
    pub projectiles_join_top_bottom: bool,
    pub damage_prevention: Option<DamagePrevention>,
    pub nearby_damage_prevention: Option<NearbyDamagePrevention>,
    pub deathrite_damage_each_unit_here: Option<u8>,
    pub deathrite_draw_site: bool,
    pub deathrite_draw_spells: bool,
    pub deathrite_heal: Option<u8>,
    pub deathrite_lose_life_per_nearby_site_controlled: bool,
    pub deathrite_mill_sites: bool,
    pub deathrite_mill_spells: bool,
    pub activated_program: Option<ActivatedAbility>,
    pub deathrite_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    pub defense: u8,
    /// Artifact card IDs to create as unsuppressible carried entry equipment.
    pub enters_carrying: Vec<String>,
    /// Printed elemental identity, independent of casting thresholds; absent means unspecified.
    pub elements: Option<ElementSet>,
    pub demon: bool,
    pub dies_at_end_of_controller_turn: bool,
    pub does_not_untap_during_controllers_start_phase: bool,
    pub enemies_must_attack_this_if_able: bool,
    pub discard_spell_to_damage_random_other_unit_here: Option<u8>,
    pub end_turn_stealth: Option<EndTurnStealth>,
    pub gains_power_ranged_and_spellcaster_atop_tower: bool,
    pub genesis_damage_each_other_unit_here: bool,
    pub genesis_disable_self_until_damaged: bool,
    pub genesis_draw_site: bool,
    pub genesis_draw_spells: Option<u8>,
    pub genesis_program: Option<std::sync::Arc<crate::ability::AbilityProgram>>,
    pub genesis_each_player_controlled_by_previous_player_next_turn: bool,
    pub genesis_gain_control_of_tapped_minions_here_until_this_leaves: bool,
    pub genesis_heal_controller: bool,
    pub genesis_lose_controller_life: bool,
    pub genesis_may_damage_target_adjacent_unit: bool,
    pub genesis_strike_each_enemy_here: bool,
    pub genesis_untap_adjacent_allies: bool,
    pub immobile: bool,
    pub lance_count: Option<u8>,
    pub landbound: bool,
    /// Disabled while no part of it is on a square at the edge of the realm.
    pub outerbound: bool,
    /// Each time it moves off a site it damages every unit there, on every layer.
    pub at_leaves_site_damage_each_unit_there: Option<u8>,
    /// The first damage dealt to it each turn untaps it, if it survives.
    pub untaps_at_first_damage_each_turn: bool,
    /// It is an artifact as well as a minion.
    pub also_artifact: bool,
    /// Its name has the word that cards about Bears look for.
    pub is_bear: bool,
    /// The units it may carry.
    pub may_carry: Option<UnitCarrying>,
    /// It may also pick up artifacts others here carry, costing at most this much.
    pub steals_artifacts_costing: Option<u8>,
    /// Where it may or must be cast, besides what the other fields say.
    pub cast_place: Option<CastPlace>,
    /// Its owner may also cast it from their cemetery.
    pub cast_from_cemetery: bool,
    /// Words of its name that other cards ask about, unique and sorted.
    pub name_words: Box<[String]>,
    /// Nothing disables it while it has its abilities.
    pub cannot_be_disabled: bool,
    /// It and its nearby allies, its Avatar too, can't be affected by sites.
    pub nearby_allies_unaffected_by_sites: bool,
    /// Nothing but its own steps moves it while it has its abilities.
    pub cannot_be_forcibly_moved: bool,
    /// Nothing another card does stops it from moving.
    pub cannot_be_immobilized: bool,
    pub lethal: bool,
    pub heals_controller_for_strike_damage: bool,
    /// Printed cost; explicit absence is admitted only for noncastable tokens.
    pub mana_cost: Option<u64>,
    pub may_ranged_strike_once_during_basic_movement: bool,
    pub may_step_after_ranged_strike: bool,
    pub mortal: bool,
    pub movement_bonus: Option<u8>,
    pub movement_restriction: Option<BasicMovementRestriction>,
    pub must_attack_a_unit_if_able: bool,
    pub must_be_cast_to_outer_column: bool,
    /// Cast only where no ally, the avatar included, is nearby.
    pub must_be_cast_away_from_allies: bool,
    pub cannot_be_targeted_by_magic: bool,
    pub must_be_cast_to_water_site: bool,
    pub nearby_avatars_may_discard_card_to_gain_control_of_this: bool,
    pub nearby_enemies_permanently_lose_stealth: bool,
    /// It covers every square along the edge, survives there, and nothing changes or moves it.
    pub occupies_outer_squares: bool,
    pub occupies_square_area_two: bool,
    pub ordinary: bool,
    pub rarity: Option<Rarity>,
    pub other_controlled_mortals_power_bonus: bool,
    pub other_nearby_allies_power_bonus: bool,
    /// Continuous effects authored as card data.
    /// Its player may turn a minion into it straight from the hand.
    pub turns_from_hand: Option<TurnsFromHand>,
    /// It disables every other minion at rest on its location and the next one forward.
    pub disables_resting_minions_ahead: bool,
    /// While it attacks, damage beyond what kills a minion it strikes goes to the site it is on.
    pub excess_attack_damage_hits_site: bool,
    /// The card carries the mark that lets some cards cast it from the collection.
    pub collection_mark: bool,
    /// The realm's edges can't be joined, crossed or shifted while it has its abilities.
    pub seals_realm_edges: bool,
    pub static_program: Option<std::sync::Arc<crate::ability::StaticProgram>>,
    pub provides: Option<Element>,
    pub ranged: bool,
    /// How many steps its printed Ranged reaches.
    pub ranged_steps: Option<u8>,
    pub required_cast_region: Option<RequiredCastRegion>,
    pub shoots_drag_projectile: bool,
    pub site_provides_no_threshold: bool,
    pub spellcaster: bool,
    pub spellcaster_elements: Option<ElementSet>,
    pub stealth: bool,
    pub strikes_first_while_attacking: bool,
    pub strikes_first_while_defending: bool,
    pub submerge: bool,
    /// Complete printed subtypes when supplied, otherwise legacy predicates remain partial.
    pub subtypes: Option<Box<[String]>>,
    pub summon_to_any_site: bool,
    pub tap_for_mana: Option<u8>,
    pub tap_to_damage_each_unit_at_adjacent_location: bool,
    pub tap_to_shoot_projectile_damage: Option<u8>,
    pub thresholds: Thresholds,
    pub token: bool,
    /// This defines the minion form of a site. It is no card of its own.
    pub form: bool,
    pub undead: bool,
    pub untaps_at_end_of_controller_turn: bool,
    pub voidwalk: bool,
    pub waterbound: bool,
}

impl MinionFacts {
    /// Demon, Monster and Undead minions are Evil.
    #[must_use]
    pub fn is_evil(&self) -> bool {
        self.demon
            || self.undead
            || self.subtypes.as_ref().is_some_and(|subtypes| {
                subtypes
                    .iter()
                    .any(|name| matches!(name.as_str(), "Demon" | "Monster" | "Undead"))
            })
    }
}

/// A rejected card-fact definition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FactError {
    path: String,
    problem: String,
}

impl FactError {
    fn new(path: impl Into<String>, problem: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            problem: problem.into(),
        }
    }

    /// Returns the rejected input path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the reason the input was rejected.
    #[must_use]
    pub fn problem(&self) -> &str {
        &self.problem
    }
}

impl Display for FactError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.path, self.problem)
    }
}

impl Error for FactError {}

fn is_ecmascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// Validates an engine identifier using the TypeScript contract's UTF-16 and
/// ECMAScript-whitespace rules.
///
/// # Errors
///
/// Returns [`FactError`] when the identifier is blank or exceeds 256 UTF-16 units.
pub fn validate_identifier(value: &str, path: &str) -> Result<(), FactError> {
    if value.chars().all(is_ecmascript_whitespace) || value.encode_utf16().count() > 256 {
        return Err(FactError::new(path, "must be 1-256 UTF-16 code units"));
    }
    Ok(())
}

fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, FactError> {
    value
        .as_object()
        .ok_or_else(|| FactError::new(path, "must be an object"))
}

fn reject_unknown(
    object: &Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Result<(), FactError> {
    if let Some(field) = object
        .keys()
        .find(|field| !allowed.contains(&field.as_str()))
    {
        return Err(FactError::new(format!("{path}.{field}"), "is unsupported"));
    }
    Ok(())
}

fn required_bool(object: &Map<String, Value>, field: &str, path: &str) -> Result<bool, FactError> {
    object
        .get(field)
        .and_then(Value::as_bool)
        .ok_or_else(|| FactError::new(format!("{path}.{field}"), "must be boolean"))
}

fn optional_bool(object: &Map<String, Value>, field: &str, path: &str) -> Result<bool, FactError> {
    object.get(field).map_or(Ok(false), |value| {
        value
            .as_bool()
            .ok_or_else(|| FactError::new(format!("{path}.{field}"), "must be boolean"))
    })
}

fn true_only(object: &Map<String, Value>, field: &str, path: &str) -> Result<bool, FactError> {
    match object.get(field) {
        None => Ok(false),
        Some(Value::Bool(true)) => Ok(true),
        Some(_) => Err(FactError::new(
            format!("{path}.{field}"),
            "must be true when defined",
        )),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the finite integral JS-safe bounds make the f64-to-i64 conversion exact"
)]
fn safe_integer(value: &Value) -> Option<i64> {
    if let Some(value) = value.as_i64() {
        return (value.unsigned_abs() <= MAX_SAFE_INTEGER).then_some(value);
    }
    if let Some(value) = value.as_u64() {
        return (value <= MAX_SAFE_INTEGER)
            .then(|| i64::try_from(value).ok())
            .flatten();
    }
    value.as_f64().and_then(|value| {
        (value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER_F64)
            .then_some(value as i64)
    })
}

fn compact_u8(value: u64) -> u8 {
    match u8::try_from(value) {
        Ok(value) => value,
        Err(_) => unreachable!("value was already bounded to u8"),
    }
}

fn required_nonnegative_integer(
    object: &Map<String, Value>,
    field: &str,
    maximum: u64,
    path: &str,
) -> Result<u64, FactError> {
    let value = object.get(field).and_then(safe_integer).ok_or_else(|| {
        FactError::new(
            format!("{path}.{field}"),
            "must be a supported safe integer",
        )
    })?;
    let value = u64::try_from(value).map_err(|_| {
        FactError::new(
            format!("{path}.{field}"),
            format!("must be between 0 and {maximum}"),
        )
    })?;
    if value > maximum {
        return Err(FactError::new(
            format!("{path}.{field}"),
            format!("must be between 0 and {maximum}"),
        ));
    }
    Ok(value)
}

fn optional_bounded_integer(
    object: &Map<String, Value>,
    field: &str,
    minimum: u64,
    maximum: u64,
    path: &str,
) -> Result<Option<u64>, FactError> {
    let Some(raw) = object.get(field) else {
        return Ok(None);
    };
    let Some(value) = safe_integer(raw) else {
        return Err(FactError::new(
            format!("{path}.{field}"),
            "must be a supported safe integer",
        ));
    };
    let value = u64::try_from(value).map_err(|_| {
        FactError::new(
            format!("{path}.{field}"),
            format!("must be between {minimum} and {maximum}"),
        )
    })?;
    if !(minimum..=maximum).contains(&value) {
        return Err(FactError::new(
            format!("{path}.{field}"),
            format!("must be between {minimum} and {maximum}"),
        ));
    }
    Ok(Some(value))
}

fn fixed_integer(
    object: &Map<String, Value>,
    field: &str,
    expected: u64,
    path: &str,
) -> Result<bool, FactError> {
    match object.get(field) {
        None => Ok(false),
        Some(value) if safe_integer(value) == i64::try_from(expected).ok() => Ok(true),
        Some(_) => Err(FactError::new(
            format!("{path}.{field}"),
            format!("must be {expected}"),
        )),
    }
}

fn parse_thresholds(object: &Map<String, Value>, path: &str) -> Result<Thresholds, FactError> {
    let threshold_path = format!("{path}.thresholds");
    let thresholds = object
        .get("thresholds")
        .and_then(Value::as_object)
        .ok_or_else(|| FactError::new(&threshold_path, "must be an object"))?;
    reject_unknown(thresholds, &ELEMENT_FIELDS, &threshold_path)?;
    let mut values = [0; 4];
    for (index, field) in ELEMENT_FIELDS.into_iter().enumerate() {
        values[index] =
            required_nonnegative_integer(thresholds, field, MAX_SAFE_INTEGER, &threshold_path)?;
    }
    Ok(Thresholds(values))
}

fn parse_elements(object: &Map<String, Value>, path: &str) -> Result<ElementSet, FactError> {
    parse_element_set(object, "elements", path)
}

fn parse_element_set(
    object: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<ElementSet, FactError> {
    let field_path = format!("{path}.{key}");
    let values = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| FactError::new(&field_path, "must be an array"))?;
    let mut set = ElementSet::default();
    let mut previous = None;
    for value in values {
        let element = value
            .as_str()
            .and_then(Element::parse)
            .ok_or_else(|| FactError::new(&field_path, "contains an unsupported element"))?;
        if previous.is_some_and(|index| element.index() <= index) {
            return Err(FactError::new(
                &field_path,
                "must contain unique elements in canonical order",
            ));
        }
        set.0 |= 1 << element.index();
        previous = Some(element.index());
    }
    Ok(set)
}

/// The card's rarity: its own field, or the older `ordinary` mark alone.
fn parse_listed_rarity(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<Rarity>, FactError> {
    let rarity = parse_optional_rarity(object, path)?;
    let ordinary = object.contains_key("ordinary");
    if rarity.is_some_and(|rarity| ordinary != (rarity == Rarity::Ordinary)) {
        return Err(FactError::new(
            format!("{path}.rarity"),
            "must agree with ordinary",
        ));
    }
    Ok(rarity.or(ordinary.then_some(Rarity::Ordinary)))
}

fn parse_optional_rarity(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<Rarity>, FactError> {
    let Some(value) = object.get("rarity") else {
        return Ok(None);
    };
    let field = format!("{path}.rarity");
    let rarity = match value.as_str() {
        Some("ordinary") => Rarity::Ordinary,
        Some("exceptional") => Rarity::Exceptional,
        Some("elite") => Rarity::Elite,
        Some("unique") => Rarity::Unique,
        Some(_) => return Err(FactError::new(&field, "contains an unsupported rarity")),
        None => return Err(FactError::new(&field, "must be one of the rarity strings")),
    };
    Ok(Some(rarity))
}

fn valid_subtype_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}') == name
        && !name.chars().any(char::is_control)
}

/// Full subtype data is optional for legacy bindings, but explicit lists are canonical.
fn parse_turns_from_hand(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<TurnsFromHand>, FactError> {
    let Some(value) = object.get("turnsFromHand") else {
        return Ok(None);
    };
    let path = format!("{path}.turnsFromHand");
    let value = value
        .as_object()
        .ok_or_else(|| FactError::new(&path, "must be an object"))?;
    reject_unknown(value, &["subtypes", "thresholds"], &path)?;
    let subtypes = parse_subtypes(value, &path)?
        .filter(|subtypes| !subtypes.is_empty())
        .ok_or_else(|| FactError::new(&path, "must name the subtypes it can be put onto"))?;
    Ok(Some(TurnsFromHand {
        subtypes,
        thresholds: parse_thresholds(value, &path)?,
    }))
}

/// Which units a minion can pick up and carry.
#[derive(Clone, Copy, Debug, serde::Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UnitCarrying {
    /// Whom.
    pub who: CarriedKind,
    /// Any number of them, not just one.
    #[serde(default)]
    pub any: bool,
    /// Only those weaker than itself when it picks them up.
    #[serde(default)]
    pub weaker: bool,
}

/// The units a minion may carry.
#[derive(Clone, Copy, Debug, serde::Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum CarriedKind {
    /// Minions and the avatar of its own side.
    Ally,
    /// Minions of its own side.
    AlliedMinion,
    /// Any minions.
    Minion,
}

/// A printed rule about the sites a minion is cast to.
#[derive(Clone, Copy, Debug, serde::Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum CastPlace {
    /// Also to any site with no enemy of its caster on it.
    SiteWithoutEnemies,
    /// Also under any site, at the levels it can be on.
    UnderAnySite,
    /// Only to its caster's own site with an enemy on it.
    OwnSiteWithEnemy,
    /// Only underground at a site where it could be cast.
    Burrowed,
}

/// The words of a card's name that other cards ask about.
fn parse_name_words(object: &Map<String, Value>, path: &str) -> Result<Box<[String]>, FactError> {
    let Some(value) = object.get("nameWords") else {
        return Ok(Box::default());
    };
    let words = value
        .as_array()
        .filter(|words| (1..=8).contains(&words.len()))
        .map(|words| {
            words
                .iter()
                .filter_map(|word| word.as_str().filter(|word| valid_subtype_name(word)))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|names| {
            Some(names.len()) == value.as_array().map(Vec::len)
                && names.windows(2).all(|pair| pair[0] < pair[1])
        })
        .ok_or_else(|| {
            FactError::new(
                format!("{path}.nameWords"),
                "must be 1-8 unique words in sorted order",
            )
        })?;
    Ok(words.into_boxed_slice())
}

fn parse_subtypes(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<Box<[String]>>, FactError> {
    let Some(value) = object.get("subtypes") else {
        return Ok(None);
    };
    let field = format!("{path}.subtypes");
    let values = value
        .as_array()
        .filter(|values| values.len() <= 32)
        .ok_or_else(|| FactError::new(&field, "must be an array of at most 32 subtypes"))?;
    let mut names = Vec::<String>::with_capacity(values.len());
    for value in values {
        let name = value
            .as_str()
            .filter(|name| valid_subtype_name(name))
            .ok_or_else(|| {
                FactError::new(
                    &field,
                    "must contain nonempty subtype names of at most 64 bytes",
                )
            })?;
        if names
            .last()
            .is_some_and(|previous| previous.as_str() >= name)
        {
            return Err(FactError::new(
                &field,
                "must contain unique subtypes in sorted order",
            ));
        }
        names.push(name.to_owned());
    }
    Ok(Some(names.into_boxed_slice()))
}

fn subtype_predicate(
    object: &Map<String, Value>,
    subtypes: Option<&[String]>,
    flag: &str,
    name: &str,
    path: &str,
) -> Result<bool, FactError> {
    let legacy = true_only(object, flag, path)?;
    let Some(subtypes) = subtypes else {
        return Ok(legacy);
    };
    let present = subtypes
        .binary_search_by(|candidate| candidate.as_str().cmp(name))
        .is_ok();
    if object.contains_key(flag) && legacy != present {
        return Err(FactError::new(
            format!("{path}.{flag}"),
            "must agree with explicit subtypes",
        ));
    }
    Ok(present)
}

fn parse_reference(
    object: &Map<String, Value>,
    field: &str,
    path: &str,
) -> Result<Option<String>, FactError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let reference = value
        .as_str()
        .ok_or_else(|| FactError::new(format!("{path}.{field}"), "must be a card ID"))?;
    validate_identifier(reference, &format!("{path}.{field}"))?;
    Ok(Some(reference.to_owned()))
}

fn parse_reference_list(
    object: &Map<String, Value>,
    field: &str,
    path: &str,
    maximum: usize,
) -> Result<Vec<String>, FactError> {
    let Some(value) = object.get(field) else {
        return Ok(Vec::new());
    };
    let field_path = format!("{path}.{field}");
    let values = value
        .as_array()
        .filter(|values| !values.is_empty() && values.len() <= maximum)
        .ok_or_else(|| {
            FactError::new(
                &field_path,
                format!("must be a nonempty array of at most {maximum} card IDs"),
            )
        })?;
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let item_path = format!("{field_path}.{index}");
            let reference = value
                .as_str()
                .ok_or_else(|| FactError::new(&item_path, "must be a card ID"))?;
            validate_identifier(reference, &item_path)?;
            Ok(reference.to_owned())
        })
        .collect()
}

fn one_effect<T>(effects: impl IntoIterator<Item = Option<T>>, path: &str) -> Result<T, FactError> {
    let mut effects = effects.into_iter().flatten();
    let Some(effect) = effects.next() else {
        return Err(FactError::new(
            path,
            "must define exactly one supported effect",
        ));
    };
    if effects.next().is_some() {
        return Err(FactError::new(
            path,
            "must define exactly one supported effect",
        ));
    }
    Ok(effect)
}

const AVATAR_FIELDS: &[&str] = &[
    "activatedProgram",
    "staticProgram",
    "whenProgram",
    "attack",
    "cardType",
    "defense",
    "drawSpell",
    "earthSitePlayCreatesAdjacentRubble",
    "life",
    "replaceAdjacentRubbleWithTopAtlasSite",
    "tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn",
    "takesLessDamage",
];

const SITE_FIELDS: &[&str] = &[
    "atEndOfControllerTurnProgram",
    "staticProgram",
    "whenProgram",
    "lentProgram",
    "atStartOfControllerTurnProgram",
    "activatedProgram",
    "airborneMinionsAtopMoveFreelyAway",
    "blocksGroundMinionEntryWhileMinionAtop",
    "cannotBeMovedDestroyedOrModified",
    "cardType",
    "connectsBurrowedAllies",
    "elements",
    "evensAffinity",
    "subtypes",
    "siteAffinity",
    "flyToNearbyVoidOncePerTurnAtAirThreshold",
    "genesisDiscardTopSpells",
    "genesisDrawSpellPerAdjacentSameCard",
    "genesisEnemiesLoseStealth",
    "genesisGainMana",
    "genesisGainManaPerSite",
    "genesisGainManaIfOnlyControlledCopy",
    "genesisHealNearbyAvatars",
    "genesisImmobilizeNearbyUntilNextTurn",
    "genesisCastMinionsUpToPowerTwoToAnySiteThisTurn",
    "genesisMayBottomNextSpell",
    "genesisPayOneManaToSummonToken",
    "genesisProgram",
    "genesisReorderNextSpells",
    "isRiver",
    "isTower",
    "minionsHereGainVoidwalkUntilLeavingVoid",
    "disabledHereUntilLeaving",
    "ordinary",
    "rarity",
    "ordinaryMinionManaDiscount",
    "playProgram",
    "preventsUnitsWithPowerAtLeastFromEntering",
    "rangedUnitsHereRangeBonus",
    "sacrificeToDestroyNearbySite",
    "trap",
    "ward",
    "siteEntryEffect",
    "siteEntryUsage",
    "uniqueOrLegendary",
];

const ARTIFACT_FIELDS: &[&str] = &[
    "atEndOfControllerTurnUntapNearbyAllies",
    "staticProgram",
    "whenProgram",
    "lentProgram",
    "atEndOfEachTurnSiteControllerLosesLife",
    "atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn",
    "bearerControllerChoosesExtraRandomOutcome",
    "bearerPowerBonus",
    "bearerSpellcasterElements",
    "bearerUnitStrike",
    "cannotBeCarried",
    "cardType",
    "castEntry",
    "elements",
    "grantsBearerLethal",
    "grantsBearerPower",
    "manaCost",
    "nearbyMinionsMustAttackIfAble",
    "nearbyStrikesAgainstUnitsDealDoubleDamage",
    "returnToOwnerHandAfterEachTurn",
    "rarity",
    "sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves",
    "sacrificeToCastOrdinaryFromCollection",
    "surfacedSacrificeToDraw",
    "tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps",
    "tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps",
    "tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath",
    "thresholds",
    "token",
    "subtypes",
];

const AURA_FIELDS: &[&str] = &[
    "rarity",
    "ordinary",
    "staticProgram",
    "whenProgram",
    "lentProgram",
    "atEntersPlaceProgram",
    "disableMinionsAndArtifactsAtopAffectedSites",
    "silenceMinionsAtAffectedSites",
    "silenceAffectedSitesAndArtifactsThere",
    "affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities",
    "affectedSitesAreFlooded",
    "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold",
    "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep",
    "atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent",
    "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf",
    "atStartOfControllerTurnErupt",
    "atEndOfEachTurnScorchThenMoveWest",
    "shelterAffectedSitesUntilControllerTurn",
    "cardType",
    "elements",
    "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns",
    "manaCost",
    "thresholds",
];

const MAGIC_FIELDS: &[&str] = &[
    "rarity",
    "ordinary",
    "effectProgram",
    "allyStrikesEachEnemyAtItsLocation",
    "allySubmergesTargetNearbyMinion",
    "allyTakesUpToTwoSteps",
    "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps",
    "burrowAllMinionsAndArtifactsAtTargetLandSite",
    "burrowTargetAdjacentMinion",
    "burrowTargetMinionOrArtifact",
    "cardType",
    "damageChainNearbyUnits",
    "damageEachAbovegroundMinion",
    "damageEachUnitAtLocationWithinTwoSteps",
    "damageRandomUnitAtLocation",
    "damageTargetUnit",
    "damageUnitsAboveAndBelowTargetSiteByManhattanDistance",
    "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
    "destroyMinionsAtWaterSiteWithinTwoSteps",
    "destroyOwnArtifactAtLocationForAreaDamage",
    "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
    "destroyTargetArtifact",
    "destroyTargetAura",
    "destroyTargetSite",
    "disableTargetMinionWithinTwoStepsUntilDamaged",
    "disableTargetNearbyMinionUntilNextTurn",
    "alsoCastBy",
    "castFromCemeteryThenBanished",
    "discardCardAsAdditionalCost",
    "drawSites",
    "drawSiteThenMayPlayLandSite",
    "drawSiteThenMayPlayWaterSite",
    "drawSpells",
    "discardSiteAsAdditionalCost",
    "elements",
    "fightAllyWithAdjacentEnemy",
    "gainControlOfTargetEnemyMinionThisTurn",
    "gainControlOfTargetEnemyMinionUntilStealthLost",
    "gainControlOfTargetNearbyMinion",
    "grantAirborneToAllyThisTurn",
    "grantAirborneToAllyThisTurnThenDrawSpell",
    "grantAirborneToTargetMinion",
    "grantChargeToAllyThisTurn",
    "grantDoubleDamageToAllyNextStrikeThisTurn",
    "grantFirstStrikeToAllyThisTurn",
    "grantLethalToAllyThisTurn",
    "grantLethalToAllyThisTurnThenDrawSpell",
    "grantMovementOneToAllyThisTurnThenDrawSpell",
    "grantPowerToAllyThisTurn",
    "grantPowerTwoToAllyThisTurnThenDrawSpell",
    "grantRangedToAllyThisTurn",
    "grantStealthToAlliedMinionsThenDrawSpell",
    "grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell",
    "grantStealthToTargetMinion",
    "grantWardToTargetMinion",
    "wardEachAlliedMinionAtTargetWaterSite",
    "wardNearbyMinionOrSite",
    "healController",
    "healTargetMinion",
    "killMortalMinionsAtLocationWithinTwoSteps",
    "killTargetMinion",
    "killTargetWoundedMinion",
    "leapAttackAlly",
    "lureEnemyMinionOneStepCloser",
    "manaCost",
    "millSites",
    "millSpells",
    "payLifeAsAdditionalCost",
    "returnMinionFromOwnCemetery",
    "returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell",
    "returnTargetArtifactFromOwnCemetery",
    "returnTargetAuraFromOwnCemetery",
    "returnTargetMagicFromOwnCemetery",
    "returnTargetArtifactToOwnerHand",
    "returnTargetAuraToOwnerHand",
    "returnTargetMinionToOwnerHand",
    "returnTargetSiteFromOwnCemetery",
    "returnTargetSiteToOwnerHand",
    "silenceAndTapNearbyMinionThenMayDrawSpell",
    "submergeTargetMinion",
    "summonRandomMinionFromAnyCemetery",
    "summonTokenToAlliedMinionThenDrawSpell",
    "summonTokenToEachControlledSiteBorderingEnemySite",
    "tapTargetMinion",
    "targetNearby",
    "targetPlayerDiscardsCards",
    "targetPlayerDrawsSites",
    "targetPlayerDrawsSpells",
    "targetPlayerGainsLife",
    "targetPlayerLosesLife",
    "teleportAllyToTargetSite",
    "teleportNearbyAllyThenDrawCard",
    "teleportTargetMinionArtifactOrAuraOneDiagonal",
    "thresholds",
    "untapTargetMinion",
    "untapTargetMinionAfterDamage",
];

/// What a site's minion form may have: no ability, so nothing it could do or lose by the change.
const FORM_FIELDS: &[&str] = &[
    "attack",
    "cardType",
    "defense",
    "elements",
    "form",
    "manaCost",
    "provides",
    "subtypes",
    "thresholds",
];

const MINION_FIELDS: &[&str] = &[
    "rarity",
    "form",
    "disabledUnlessAdjacentAlliedSpellcaster",
    "afterSurvivingDamageProgram",
    "airborne",
    "atEndOfControllerTurnControllerGainsLife",
    "atEndOfControllerTurnControllerLosesLife",
    "atEndOfControllerTurnDamageEachOtherUnitHere",
    "atEndOfControllerTurnProgram",
    "atEntersPlaceProgram",
    "atStartOfControllerTurnProgram",
    "atStartOfControllerTurnControllerGainsLife",
    "atStartOfControllerTurnControllerGainsMana",
    "atStartOfControllerTurnControllerLosesLife",
    "atStartOfControllerTurnDamageEachOtherUnitHere",
    "atStartOfControllerTurnDrawSites",
    "atStartOfControllerTurnDrawSpells",
    "atStartOfControllerTurnLureNearbyEnemyMinion",
    "atStartOfControllerTurnMillSites",
    "atStartOfControllerTurnMillSpells",
    "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
    "attack",
    "burrowing",
    "cannotAttackSites",
    "cannotDefend",
    "cannotDefendOrIntercept",
    "cardType",
    "charge",
    "connectsTopBottom",
    "connectsSides",
    "projectilesConnectTopBottom",
    "deathriteDamageEachUnitHere",
    "deathriteDrawSite",
    "deathriteDrawSpells",
    "deathriteHeal",
    "deathriteLoseLifePerNearbySiteControlled",
    "deathriteMillSites",
    "deathriteMillSpells",
    "activatedProgram",
    "deathriteProgram",
    "defense",
    "entersCarrying",
    "elements",
    "demon",
    "diesAtEndOfControllerTurn",
    "doesNotUntapDuringControllersStartPhase",
    "enemiesMustAttackThisIfAble",
    "discardRandomCardInsteadOfMana",
    "discardSpellToDamageRandomOtherUnitHere",
    "gainsPowerRangedAndSpellcasterAtopTower",
    "gainsStealthAtEndOfTurn",
    "gainsStealthAtEndOfTurnIfNoEnemiesNearby",
    "genesisDamageEachOtherUnitHere",
    "genesisDisableSelfUntilDamaged",
    "genesisDrawSite",
    "genesisDrawSpells",
    "genesisProgram",
    "genesisEachPlayerControlledByPreviousPlayerNextTurn",
    "genesisGainControlOfTappedMinionsHereUntilThisLeaves",
    "genesisHealController",
    "genesisLoseControllerLife",
    "genesisMayDamageTargetAdjacentUnit",
    "genesisStrikeEachEnemyHere",
    "genesisUntapAdjacentAllies",
    "immobile",
    "lanceCount",
    "landbound",
    "outerbound",
    "atLeavesSiteDamageEachUnitThere",
    "untapsAtFirstDamageEachTurn",
    "alsoArtifact",
    "isBear",
    "castPlace",
    "castFromCemetery",
    "mayCarry",
    "picksUpCarriedArtifactsCosting",
    "nameWords",
    "cannotBeDisabled",
    "disablesRestingMinionsHereAndAhead",
    "excessAttackDamageHitsSite",
    "collectionMark",
    "sealsRealmEdges",
    "turnsFromHand",
    "nearbyAlliesUnaffectedBySites",
    "cannotBeForciblyMoved",
    "cannotBeImmobilized",
    "lethal",
    "healsControllerForStrikeDamage",
    "manaCost",
    "mayRangedStrikeOnceDuringBasicMovement",
    "mayStepAfterRangedStrike",
    "mortal",
    "movementBonus",
    "movesOnlyForward",
    "movesOnlySideways",
    "mustAttackAUnitIfAble",
    "mustBeCastBurrowed",
    "mustBeCastSubmerged",
    "mustBeCastToOuterColumn",
    "mustBeCastAwayFromAllies",
    "cannotBeTargetedByMagic",
    "mustBeCastToWaterSite",
    "nearbyAvatarsMayDiscardCardToGainControlOfThis",
    "nearbyEnemiesPermanentlyLoseStealth",
    "occupiesOuterSquares",
    "occupiesSquareArea",
    "ordinary",
    "otherControlledMortalsPowerBonus",
    "otherNearbyAlliesPowerBonus",
    "staticProgram",
    "lentProgram",
    "whenProgram",
    "preventsDamageFromUnitsWithPowerAtLeast",
    "preventsDamageFrom",
    "nearbyDamagePrevention",
    "provides",
    "ranged",
    "rangedSteps",
    "sacrificeMinionAtSummoningLocationForManaDiscount",
    "shootsDragProjectile",
    "siteProvidesNoThreshold",
    "spellcaster",
    "spellcasterElements",
    "stealth",
    "strikesFirstWhileAttacking",
    "strikesFirstWhileDefending",
    "submerge",
    "subtypes",
    "summonToAnySite",
    "takesLessDamage",
    "tapForMana",
    "tapToDamageEachUnitAtAdjacentLocation",
    "tapToShootProjectileDamage",
    "thresholds",
    "token",
    "undead",
    "untapsAtEndOfControllerTurn",
    "voidwalk",
    "ward",
    "waterbound",
];

/// All a minion may have beside covering the whole edge.
const OUTER_SQUARES_FIELDS: &[&str] = &[
    "attack",
    "cardType",
    "defense",
    "elements",
    "manaCost",
    "occupiesOuterSquares",
    "rarity",
    "subtypes",
    "thresholds",
];

/// Parses one public card definition into a type that cannot retain invalid raw states.
///
/// # Errors
/// Returns [`FactError`] when the card ID, fields, values, or supported fact combination does not
/// match the authoritative contract.
pub fn parse_card_definition(card_id: &str, value: &Value) -> Result<CardFacts, FactError> {
    validate_identifier(card_id, "cardId")?;
    let path = format!("cards.{card_id}");
    let object = object(value, &path)?;
    if object.contains_key("genesisDrawSpell") {
        return Err(FactError::new(
            format!("{path}.genesisDrawSpell"),
            "is obsolete; use genesisDrawSpells",
        ));
    }
    match object.get("cardType").and_then(Value::as_str) {
        Some("avatar") => parse_avatar(object, &path).map(CardFacts::Avatar),
        Some("artifact") => parse_artifact(object, &path).map(CardFacts::Artifact),
        Some("aura") => parse_aura(object, &path).map(CardFacts::Aura),
        Some("magic") => parse_magic(object, &path).map(CardFacts::Magic),
        Some("minion") => parse_minion(object, &path).map(CardFacts::Minion),
        Some("site") => parse_site(object, &path).map(CardFacts::Site),
        _ => Err(FactError::new(format!("{path}.cardType"), "is unsupported")),
    }
}

fn parse_moment(
    object: &Map<String, Value>,
    host: crate::ability::StaticHost,
    path: &str,
) -> Result<Option<std::sync::Arc<crate::ability::MomentAbility>>, FactError> {
    object
        .get("whenProgram")
        .map(|value| {
            crate::ability::MomentAbility::from_json(value, host)
                .map(std::sync::Arc::new)
                .map_err(|message| FactError::new(format!("{path}.whenProgram"), message))
        })
        .transpose()
}

fn parse_lent(
    object: &Map<String, Value>,
    host: crate::ability::StaticHost,
    path: &str,
) -> Result<Option<std::sync::Arc<crate::ability::LentAbility>>, FactError> {
    object
        .get("lentProgram")
        .map(|value| {
            crate::ability::LentAbility::from_json(value, host)
                .map(std::sync::Arc::new)
                .map_err(|message| FactError::new(format!("{path}.lentProgram"), message))
        })
        .transpose()
}

fn parse_avatar(object: &Map<String, Value>, path: &str) -> Result<AvatarFacts, FactError> {
    reject_unknown(object, AVATAR_FIELDS, path)?;
    Ok(AvatarFacts {
        moment: parse_moment(object, crate::ability::StaticHost::Avatar, path)?,
        static_program: parse_static_program(object, crate::ability::StaticHost::Avatar, path)?,
        activated_program: parse_activated_program(object, path)?,
        damage_prevention: parse_damage_prevention(object, path)?,
        attack: compact_u8(required_nonnegative_integer(
            object,
            "attack",
            MAX_COMBAT_STAT,
            path,
        )?),
        defense: compact_u8(required_nonnegative_integer(
            object,
            "defense",
            MAX_COMBAT_STAT,
            path,
        )?),
        draw_spell: required_bool(object, "drawSpell", path)?,
        earth_site_play_creates_adjacent_rubble: true_only(
            object,
            "earthSitePlayCreatesAdjacentRubble",
            path,
        )?,
        life: compact_u8(
            optional_bounded_integer(object, "life", 1, MAX_COMBAT_STAT, path)?
                .ok_or_else(|| FactError::new(format!("{path}.life"), "is required"))?,
        ),
        replace_adjacent_rubble_with_top_atlas_site: true_only(
            object,
            "replaceAdjacentRubbleWithTopAtlasSite",
            path,
        )?,
        tap_damage_random_other_unit_at_nearby_location_per_air_threshold_cast_this_turn:
            true_only(
                object,
                "tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn",
                path,
            )?,
    })
}

fn parse_site_count_query(
    object: &Map<String, Value>,
    field: &str,
    path: &str,
) -> Result<Option<SiteCountQuery>, FactError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let query_path = format!("{path}.{field}");
    let query = value
        .as_object()
        .ok_or_else(|| FactError::new(&query_path, "must be an object"))?;
    reject_unknown(
        query,
        &["controller", "occupant", "sameCard", "scope"],
        &query_path,
    )?;
    let scope = match query.get("scope").and_then(Value::as_str) {
        Some("adjacent") => SiteCountScope::Adjacent,
        Some("nearby") => SiteCountScope::Nearby,
        Some("realm") => SiteCountScope::Realm,
        _ => {
            return Err(FactError::new(
                format!("{query_path}.scope"),
                "must be adjacent, nearby, or realm",
            ));
        }
    };
    let controller = match query.get("controller") {
        None => SiteCountController::Any,
        Some(Value::String(value)) if value == "any" => SiteCountController::Any,
        Some(Value::String(value)) if value == "controlled" => SiteCountController::Controlled,
        Some(Value::String(value)) if value == "enemy" => SiteCountController::Enemy,
        _ => {
            return Err(FactError::new(
                format!("{query_path}.controller"),
                "must be any, controlled, or enemy",
            ));
        }
    };
    let occupant = match query.get("occupant") {
        None => SiteCountOccupant::Any,
        Some(Value::String(value)) if value == "any" => SiteCountOccupant::Any,
        Some(Value::String(value)) if value == "enemyAtop" => SiteCountOccupant::EnemyAtop,
        _ => {
            return Err(FactError::new(
                format!("{query_path}.occupant"),
                "must be any or enemyAtop",
            ));
        }
    };
    let same_card = match query.get("sameCard") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            return Err(FactError::new(
                format!("{query_path}.sameCard"),
                "must be boolean",
            ));
        }
    };
    Ok(Some(SiteCountQuery {
        scope,
        same_card,
        controller,
        occupant,
    }))
}

fn parse_site_affinity(
    object: &Map<String, Value>,
    elements: ElementSet,
    path: &str,
) -> Result<[u8; 4], FactError> {
    let Some(value) = object.get("siteAffinity") else {
        return Ok(Element::ALL.map(|element| u8::from(elements.contains(element))));
    };
    let field_path = format!("{path}.siteAffinity");
    let counts = value
        .as_object()
        .ok_or_else(|| FactError::new(&field_path, "must be an object"))?;
    reject_unknown(counts, &ELEMENT_FIELDS, &field_path)?;
    let mut affinity = [0; 4];
    for (index, field) in ELEMENT_FIELDS.into_iter().enumerate() {
        affinity[index] = compact_u8(required_nonnegative_integer(
            counts,
            field,
            MAX_COMBAT_STAT,
            &field_path,
        )?);
        if (affinity[index] > 0) != elements.contains(Element::ALL[index]) {
            return Err(FactError::new(
                &field_path,
                "positive counts must match elements",
            ));
        }
    }
    Ok(affinity)
}

/// Extra places a site may be played, read from the card while it is in hand. The only one
/// is `{"allow":[{"at":"realm-corner"}]}`.
fn parse_play_program(card: &Map<String, Value>, path: &str) -> Result<bool, FactError> {
    let Some(value) = card.get("playProgram") else {
        return Ok(false);
    };
    let path = format!("{path}.playProgram");
    let program = object(value, &path)?;
    reject_unknown(program, &["allow"], &path)?;
    let Some([permission]) = program
        .get("allow")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    else {
        return Err(FactError::new(
            format!("{path}.allow"),
            "must contain exactly one permission",
        ));
    };
    let path = format!("{path}.allow[0]");
    let permission = object(permission, &path)?;
    reject_unknown(permission, &["at"], &path)?;
    if permission.get("at").and_then(Value::as_str) != Some("realm-corner") {
        return Err(FactError::new(format!("{path}.at"), "must be realm-corner"));
    }
    Ok(true)
}

/// Everything else a Trap could print would show what it is while it lies face down.
fn parse_trap(
    object: &Map<String, Value>,
    path: &str,
    elements: ElementSet,
) -> Result<bool, FactError> {
    if !true_only(object, "trap", path)? {
        return Ok(false);
    }
    let plain = [
        "activatedProgram",
        "cardType",
        "elements",
        "ordinary",
        "rarity",
        "subtypes",
        "trap",
        "uniqueOrLegendary",
    ];
    if elements.iter().count() != 1
        || !object.contains_key("activatedProgram")
        || object.keys().any(|field| !plain.contains(&field.as_str()))
    {
        return Err(FactError::new(
            format!("{path}.trap"),
            "requires one element, an activated program and nothing else",
        ));
    }
    Ok(true)
}

/// At the start of its controller's turn a site may pull; at the end it may submerge.
fn parse_site_turn_program(
    object: &Map<String, Value>,
    path: &str,
    entry: crate::ability::EntryContext,
) -> Result<Option<std::sync::Arc<crate::ability::AbilityProgram>>, FactError> {
    use crate::ability::{Effect, EntryContext};
    let (field, boundary) = if entry == EntryContext::SiteTurnStart {
        ("atStartOfControllerTurnProgram", "start-of-turn")
    } else {
        ("atEndOfControllerTurnProgram", "end-of-turn")
    };
    let Some(program) = parse_turn_program(object, path, field, boundary, entry, |_| false)? else {
        return Ok(None);
    };
    let settled = program.selection.is_none()
        && program.effects.iter().all(|effect| {
            if entry == EntryContext::SiteTurnStart {
                matches!(effect, Effect::May { .. } | Effect::Pull { .. })
            } else {
                matches!(effect, Effect::If { .. } | Effect::Submerge { .. })
            }
        });
    if settled {
        Ok(Some(program))
    } else {
        Err(FactError::new(
            format!("{path}.{field}"),
            format!("has a step that is unsupported for a site's {boundary} program"),
        ))
    }
}

/// Admits only the operations whose behaviour with a site as the source is settled.
fn parse_site_genesis_program(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<std::sync::Arc<crate::ability::AbilityProgram>>, FactError> {
    use crate::ability::{
        Effect, EntryContext, Quantity, SelectionSpec, UnitArea, UnitKind, UnitSet,
    };

    let Some(value) = object.get("genesisProgram") else {
        return Ok(None);
    };
    let error = |message: String| FactError::new(format!("{path}.genesisProgram"), message);
    if object
        .keys()
        .any(|field| field.starts_with("genesis") && field != "genesisProgram")
    {
        return Err(error(
            "cannot be mixed with legacy Genesis effects".to_owned(),
        ));
    }
    let program: crate::ability::AbilityProgram =
        serde_json::from_value(value.clone()).map_err(|cause| error(cause.to_string()))?;
    program.validate().map_err(error)?;
    program.admit(EntryContext::SiteGenesis).map_err(error)?;
    // One step of a unit in the site's water. Validation ties the step to that target.
    if matches!(program.effects[..], [Effect::Step { .. }]) && !program.optional_selection {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // It asks nothing here and touches no unit: the cast is offered once the site has settled.
    if matches!(
        program.effects[..],
        [Effect::RaiseDamageNearby { .. }
            | Effect::CastFromCollection { .. }
            | Effect::CastMarkedFromCollection { .. }
            | Effect::CastCard { .. }
            | Effect::ReactivateGenesis { .. }
            | Effect::UseTrapAgain { .. }
            | Effect::BreakWardsNearby {}
            | Effect::ProvideAffinity { .. }
            | Effect::ShieldNearby {}]
    ) && program.selection.is_none()
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // Everybody in the column is moved at once.
    if matches!(
        program.effects[..],
        [
            Effect::ChooseDirection { sideways: true, .. },
            Effect::Special {
                what: crate::ability::Special::SlideColumn
            }
        ]
    ) && program.selection.is_none()
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // Cards outside the realm are picked and moved, or arms nearby are destroyed.
    if program.selection.is_none()
        && program.effects.iter().all(|effect| {
            use crate::ability::Special;
            matches!(
                effect,
                Effect::ChooseCard { .. }
                    | Effect::MoveCard { .. }
                    | Effect::May { .. }
                    | Effect::Special {
                        what: Special::HoldCard
                            | Special::RaiseBoth
                            | Special::DestroyArmsNear
                            | Special::TradeHeldCard
                            | Special::RevealOpponentHand
                    }
            )
        })
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // A mana buys something small: a token here, or a mark for a minion nearby.
    if program.selection.is_none()
        && program.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Special {
                    what: crate::ability::Special::PayOne
                }
            )
        })
        && program.effects.iter().all(|effect| {
            matches!(
                effect,
                Effect::May { .. }
                    | Effect::Special {
                        what: crate::ability::Special::PayOne
                    }
                    | Effect::ConjureToken {
                        destination: crate::ability::TokenDestination::Source,
                        ..
                    }
                    | Effect::ChooseUnit(_)
                    | Effect::Tap {
                        recipients: UnitSet::Chosen
                    }
                    | Effect::GiveWard {
                        recipients: UnitSet::Chosen
                    }
            )
        })
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // One of several affinities.
    if program.selection.is_none()
        && program.effects.iter().all(|effect| {
            matches!(
                effect,
                Effect::May { .. }
                    | Effect::ProvideAffinity { .. }
                    | Effect::Special {
                        what: crate::ability::Special::Done
                    }
            )
        })
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // A card from elsewhere enters here.
    if matches!(
        program.effects[..],
        [
            Effect::ChooseCard { .. },
            Effect::BringInCard {
                at: crate::ability::ChosenCardPlace::Source
            }
        ]
    ) && program.selection.is_none()
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // Nothing is picked, and nothing that happens to these waits on an answer.
    if program.selection.is_none()
        && program.effects.iter().all(|effect| {
            matches!(
                effect,
                Effect::LoseLife { .. }
                    | Effect::Heal { .. }
                    | Effect::Draw { .. }
                    | Effect::If {
                        condition: crate::ability::Condition::FewerSitesThanOpponent(_),
                        ..
                    }
                    | Effect::Tap {
                        recipients: UnitSet::Query(_)
                    }
                    | Effect::Untap {
                        recipients: UnitSet::Query(_)
                    }
                    | Effect::SkipNextUntap {
                        recipients: UnitSet::Query(_)
                    }
                    | Effect::GiveStealth {
                        recipients: UnitSet::Query(_)
                    }
                    | Effect::GiveWard {
                        recipients: UnitSet::Query(_)
                    }
            )
        })
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    // A minion nearby, chosen as the program resolves, gains a mark. Nothing waits on it.
    if let [
        Effect::ChooseUnit(choice),
        Effect::GiveStealth {
            recipients: UnitSet::Chosen,
        }
        | Effect::GiveWard {
            recipients: UnitSet::Chosen,
        },
    ] = program.effects[..]
        && program.selection.is_none()
        && choice.kind == Some(UnitKind::Minion)
        && choice.allied_only
        && !choice.exclude_source
    {
        return Ok(Some(std::sync::Arc::new(program)));
    }
    if !matches!(program.selection, Some(SelectionSpec::Site { .. })) {
        return Err(error(
            "requires site selection for site Genesis programs".to_owned(),
        ));
    }
    for (index, effect) in program.effects.iter().enumerate() {
        let settled = matches!(
            effect,
            Effect::Damage {
                recipients: UnitSet::Query(cohort),
                amount: Quantity::Fixed(_),
                disables: None,
            } if cohort.area == UnitArea::Location
                && cohort.kind == Some(UnitKind::Minion)
                // The declared site's surface, or every level of it.
                && matches!(
                    cohort.relation,
                    None | Some(crate::ability::SpatialRelation::SourceSite)
                )
                && cohort.subtype.is_none()
                && cohort.without_keyword.is_none()
                && !cohort.disabled
                && !cohort.exclude_source
        );
        if !settled {
            return Err(error(format!(
                "effects[{index}] is unsupported for site Genesis programs"
            )));
        }
    }
    Ok(Some(std::sync::Arc::new(program)))
}

#[expect(
    clippy::too_many_lines,
    reason = "the site effect list intentionally mirrors the fail-closed Site contract"
)]
fn parse_site(object: &Map<String, Value>, path: &str) -> Result<SiteFacts, FactError> {
    reject_unknown(object, SITE_FIELDS, path)?;
    let elements = parse_elements(object, path)?;
    let affinity = parse_site_affinity(object, elements, path)?;
    let genesis_gain_mana =
        optional_bounded_integer(object, "genesisGainMana", 1, MAX_COMBAT_STAT, path)?
            .map(compact_u8);
    let genesis_gain_mana_if_only_controlled_copy =
        fixed_integer(object, "genesisGainManaIfOnlyControlledCopy", 1, path)?;
    let genesis_gain_mana_per_site =
        parse_site_count_query(object, "genesisGainManaPerSite", path)?;

    let genesis_discard_top_spells = fixed_integer(object, "genesisDiscardTopSpells", 2, path)?;
    let genesis_draw_spell_per_adjacent_same_card =
        optional_bool(object, "genesisDrawSpellPerAdjacentSameCard", path)?;

    let genesis_enemies_lose_stealth = true_only(object, "genesisEnemiesLoseStealth", path)?;
    let genesis_heal_nearby_avatars = fixed_integer(object, "genesisHealNearbyAvatars", 3, path)?;
    let genesis_cast_minions_up_to_power_two_to_any_site_this_turn = optional_bool(
        object,
        "genesisCastMinionsUpToPowerTwoToAnySiteThisTurn",
        path,
    )?;
    let genesis_immobilize_nearby_until_next_turn =
        true_only(object, "genesisImmobilizeNearbyUntilNextTurn", path)?;
    let genesis_may_bottom_next_spell = true_only(object, "genesisMayBottomNextSpell", path)?;
    let genesis_pay_one_mana_to_summon_token =
        parse_reference(object, "genesisPayOneManaToSummonToken", path)?;
    let genesis_reorder_next_spells = fixed_integer(object, "genesisReorderNextSpells", 3, path)?;
    let site_entry_effect = match object.get("siteEntryEffect") {
        None => None,
        Some(Value::String(value)) if value == "grantStealthToEnteringMinion" => {
            Some(SiteEntryEffect::GrantStealthToEnteringMinion)
        }
        Some(_) => {
            return Err(FactError::new(
                format!("{path}.siteEntryEffect"),
                "must be grantStealthToEnteringMinion",
            ));
        }
    };
    let site_entry_usage = match object.get("siteEntryUsage") {
        None => SiteEntryUsage::EveryEntry,
        Some(Value::String(value)) if value == "firstEntry" => SiteEntryUsage::FirstEntry,
        Some(_) => {
            return Err(FactError::new(
                format!("{path}.siteEntryUsage"),
                "must be firstEntry",
            ));
        }
    };
    if site_entry_usage == SiteEntryUsage::FirstEntry && site_entry_effect.is_none() {
        return Err(FactError::new(
            format!("{path}.siteEntryUsage"),
            "requires siteEntryEffect",
        ));
    }
    Ok(SiteFacts {
        moment: parse_moment(object, crate::ability::StaticHost::Site, path)?,
        lent: parse_lent(object, crate::ability::StaticHost::Site, path)?,
        activated_program: parse_activated_program(object, path)?,
        subtypes: parse_subtypes(object, path)?,
        affinity,
        airborne_minions_atop_move_freely_away: true_only(
            object,
            "airborneMinionsAtopMoveFreelyAway",
            path,
        )?,
        blocks_ground_minion_entry_while_minion_atop: true_only(
            object,
            "blocksGroundMinionEntryWhileMinionAtop",
            path,
        )?,
        cannot_be_moved_destroyed_or_modified: true_only(
            object,
            "cannotBeMovedDestroyedOrModified",
            path,
        )?,
        connects_burrowed_allies: optional_bool(object, "connectsBurrowedAllies", path)?,
        elements,
        fly_to_nearby_void_once_per_turn_at_air_threshold: fixed_integer(
            object,
            "flyToNearbyVoidOncePerTurnAtAirThreshold",
            3,
            path,
        )?,
        genesis_discard_top_spells,
        genesis_draw_spell_per_adjacent_same_card,
        genesis_enemies_lose_stealth,
        genesis_gain_mana,
        genesis_gain_mana_per_site,
        genesis_gain_mana_if_only_controlled_copy,
        genesis_heal_nearby_avatars,
        genesis_immobilize_nearby_until_next_turn,
        genesis_cast_minions_up_to_power_two_to_any_site_this_turn,
        genesis_may_bottom_next_spell,
        genesis_pay_one_mana_to_summon_token,
        genesis_program: parse_site_genesis_program(object, path)?,
        at_start_of_controller_turn_program: parse_site_turn_program(
            object,
            path,
            crate::ability::EntryContext::SiteTurnStart,
        )?,
        at_end_of_controller_turn_program: parse_site_turn_program(
            object,
            path,
            crate::ability::EntryContext::SiteTurnEnd,
        )?,
        genesis_reorder_next_spells,
        is_river: true_only(object, "isRiver", path)?,
        is_tower: true_only(object, "isTower", path)?,
        disabled_here_until_leaving: true_only(object, "disabledHereUntilLeaving", path)?,
        minions_here_gain_voidwalk_until_leaving_void: true_only(
            object,
            "minionsHereGainVoidwalkUntilLeavingVoid",
            path,
        )?,
        ordinary: true_only(object, "ordinary", path)?,
        rarity: parse_listed_rarity(object, path)?,
        ordinary_minion_mana_discount: fixed_integer(
            object,
            "ordinaryMinionManaDiscount",
            1,
            path,
        )?,
        playable_at_realm_corner: parse_play_program(object, path)?,
        prevents_units_with_power_at_least_from_entering: optional_bounded_integer(
            object,
            "preventsUnitsWithPowerAtLeastFromEntering",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(compact_u8),
        evens_affinity: parse_evened_elements(object, path)?,
        ranged_units_here_range_bonus: fixed_integer(object, "rangedUnitsHereRangeBonus", 1, path)?,
        sacrifice_to_destroy_nearby_site: true_only(object, "sacrificeToDestroyNearbySite", path)?,
        ward: true_only(object, "ward", path)?,
        static_program: parse_static_program(object, crate::ability::StaticHost::Site, path)?,
        site_entry_effect,
        site_entry_usage,
        unique_or_legendary: true_only(object, "uniqueOrLegendary", path)?,
        trap: parse_trap(object, path, elements)?,
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "the effect list intentionally mirrors the fail-closed Artifact contract"
)]
/// Where an Artifact enters when it is cast: loose underwater at a water site its caster
/// controls, which the opponent picks. Every word is fixed because nothing else is settled.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CastEntry {
    region: CastEntryRegion,
    site: CastEntrySite,
    chosen_by: CastEntryChooser,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum CastEntryRegion {
    Underwater,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum CastEntrySite {
    ControlledWater,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum CastEntryChooser {
    Opponent,
}

fn parse_cast_entry(
    object: &Map<String, Value>,
    token: bool,
    path: &str,
) -> Result<Option<CastEntry>, FactError> {
    let Some(value) = object.get("castEntry") else {
        return Ok(None);
    };
    let error = |message: String| FactError::new(format!("{path}.castEntry"), message);
    // Serde would read an enum word from {"underwater":null} too.
    if token
        || !value
            .as_object()
            .is_some_and(|entry| entry.values().all(Value::is_string))
    {
        return Err(error("must be words on a card that can be cast".to_owned()));
    }
    serde_json::from_value(value.clone())
        .map(Some)
        .map_err(|cause| error(cause.to_string()))
}

fn parse_artifact(object: &Map<String, Value>, path: &str) -> Result<ArtifactFacts, FactError> {
    reject_unknown(object, ARTIFACT_FIELDS, path)?;
    let static_program = parse_static_program(object, crate::ability::StaticHost::Artifact, path)?;
    let token = true_only(object, "token", path)?;
    let nearby_must_attack = true_only(object, "nearbyMinionsMustAttackIfAble", path)?;
    let nearby_double = true_only(object, "nearbyStrikesAgainstUnitsDealDoubleDamage", path)?;
    let legacy_bearer_power = fixed_integer(object, "grantsBearerPower", 2, path)?;
    let bearer_power_bonus =
        optional_bounded_integer(object, "bearerPowerBonus", 1, MAX_COMBAT_STAT, path)?
            .map(compact_u8);
    if legacy_bearer_power && bearer_power_bonus.is_some() {
        return Err(FactError::new(
            path,
            "grantsBearerPower and bearerPowerBonus cannot both be defined",
        ));
    }
    let bearer_spellcaster_elements = object
        .contains_key("bearerSpellcasterElements")
        .then(|| parse_element_set(object, "bearerSpellcasterElements", path))
        .transpose()?;
    if bearer_spellcaster_elements == Some(ElementSet::empty()) {
        return Err(FactError::new(
            format!("{path}.bearerSpellcasterElements"),
            "must contain at least one element",
        ));
    }
    let bearer_unit_strike = object
        .get("bearerUnitStrike")
        .map(|value| parse_bearer_unit_strike(value, path))
        .transpose()?;
    let elements = object
        .contains_key("elements")
        .then(|| parse_elements(object, path))
        .transpose()?;
    let subtypes = parse_subtypes(object, path)?;
    let rarity = parse_optional_rarity(object, path)?;
    let exclusive = [
        true_only(object, "atEndOfControllerTurnUntapNearbyAllies", path)?
            .then_some(ArtifactEffect::AtEndOfControllerTurnUntapNearbyAllies),
        optional_bounded_integer(
            object,
            "atEndOfEachTurnSiteControllerLosesLife",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(|value| ArtifactEffect::AtEndOfEachTurnSiteControllerLosesLife(compact_u8(value))),
        optional_bounded_integer(
            object,
            "atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(|value| {
            ArtifactEffect::AtStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn(compact_u8(value))
        }),
        true_only(
            object,
            "bearerControllerChoosesExtraRandomOutcome",
            path,
        )?
        .then_some(ArtifactEffect::BearerControllerChoosesExtraRandomOutcome),
        true_only(object, "returnToOwnerHandAfterEachTurn", path)?
            .then_some(ArtifactEffect::ReturnToOwnerHandAfterEachTurn),
        legacy_bearer_power.then_some(ArtifactEffect::GrantsBearerPowerTwo),
        true_only(object, "grantsBearerLethal", path)?
            .then_some(ArtifactEffect::GrantsBearerLethal),
        true_only(
            object,
            "sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves",
            path,
        )?
        .then_some(
            ArtifactEffect::SacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves,
        ),
        true_only(object, "sacrificeToCastOrdinaryFromCollection", path)?
            .then_some(ArtifactEffect::SacrificeToCastOrdinaryFromCollection),
        optional_bounded_integer(object, "surfacedSacrificeToDraw", 1, 10, path)?
            .map(|value| ArtifactEffect::SurfacedSacrificeToDraw(compact_u8(value))),
        true_only(
            object,
            "tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps",
            path,
        )?
        .then_some(
            ArtifactEffect::TapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps,
        ),
        fixed_integer(
            object,
            "tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps",
            3,
            path,
        )?
        .then_some(
            ArtifactEffect::TapBearerAndAnotherAllyHereToDamageTargetWithinTwoStepsThree,
        ),
        fixed_integer(
            object,
            "tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath",
            4,
            path,
        )?
        .then_some(
            ArtifactEffect::TapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPathFour,
        ),
    ];
    let cast_entry = parse_cast_entry(object, token, path)?;
    let exclusive_count = exclusive.iter().filter(|effect| effect.is_some()).count();
    if exclusive_count > 1 {
        return Err(FactError::new(
            path,
            "must define exactly one supported effect",
        ));
    }
    if exclusive_count == 1 && (nearby_must_attack || nearby_double) {
        return Err(FactError::new(
            path,
            "competing artifact effects are unsupported",
        ));
    }
    if exclusive_count == 0
        && !nearby_must_attack
        && !object.contains_key("whenProgram")
        && !object.contains_key("lentProgram")
        && !nearby_double
        && bearer_unit_strike.is_none()
        && static_program.is_none()
        && bearer_power_bonus.is_none()
        && bearer_spellcaster_elements.is_none()
        && cast_entry.is_none()
    {
        return Err(FactError::new(
            path,
            "must define exactly one supported effect",
        ));
    }
    let effect = if let Some(effect) = exclusive.into_iter().flatten().next() {
        effect
    } else if nearby_must_attack {
        ArtifactEffect::NearbyMinionsMustAttackIfAble
    } else if nearby_double {
        ArtifactEffect::NearbyStrikesAgainstUnitsDealDoubleDamage
    } else {
        ArtifactEffect::PassiveModifiers
    };
    Ok(ArtifactFacts {
        moment: parse_moment(object, crate::ability::StaticHost::Artifact, path)?,
        lent: parse_lent(object, crate::ability::StaticHost::Artifact, path)?,
        static_program,
        bearer_power_bonus: bearer_power_bonus.or(legacy_bearer_power.then_some(2)),
        bearer_spellcaster_elements,
        bearer_unit_strike,
        cannot_be_carried: true_only(object, "cannotBeCarried", path)?,
        cast_entry,
        elements,
        effect,
        mana_cost: match object.get("manaCost") {
            Some(Value::Null) if token => None,
            _ => Some(required_nonnegative_integer(
                object,
                "manaCost",
                MAX_SAFE_INTEGER,
                path,
            )?),
        },
        token,
        nearby_strikes_against_units_deal_double_damage: nearby_double,
        rarity,
        subtypes,
        thresholds: parse_thresholds(object, path)?,
    })
}

fn parse_bearer_unit_strike(value: &Value, path: &str) -> Result<BearerUnitStrike, FactError> {
    let object = object(value, &format!("{path}.bearerUnitStrike"))?;
    let nested_path = format!("{path}.bearerUnitStrike");
    reject_unknown(
        object,
        &["damageBonus", "firstStrike", "destroyAfterStrike"],
        &nested_path,
    )?;
    let damage_bonus =
        optional_bounded_integer(object, "damageBonus", 1, MAX_COMBAT_STAT, &nested_path)?
            .map_or(0, compact_u8);
    let first_strike = true_only(object, "firstStrike", &nested_path)?;
    let destroy_after_strike = true_only(object, "destroyAfterStrike", &nested_path)?;
    if damage_bonus == 0 && !first_strike && !destroy_after_strike {
        return Err(FactError::new(
            nested_path,
            "must define at least one bearer unit-strike modifier",
        ));
    }
    Ok(BearerUnitStrike {
        damage_bonus,
        first_strike,
        destroy_after_strike,
    })
}

/// The two different elements a site evens out its controller's affinity for.
fn parse_evened_elements(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<(Element, Element)>, FactError> {
    let Some(value) = object.get("evensAffinity") else {
        return Ok(None);
    };
    serde_json::from_value::<[Element; 2]>(value.clone())
        .ok()
        .filter(|[one, other]| one != other)
        .map(|[one, other]| Some((one, other)))
        .ok_or_else(|| {
            FactError::new(
                format!("{path}.evensAffinity"),
                "must be two different elements",
            )
        })
}

/// What the card does all the time it is in the realm.
fn parse_static_program(
    object: &Map<String, Value>,
    host: crate::ability::StaticHost,
    path: &str,
) -> Result<Option<std::sync::Arc<crate::ability::StaticProgram>>, FactError> {
    let Some(value) = object.get("staticProgram") else {
        return Ok(None);
    };
    crate::ability::StaticProgram::from_json(value)
        .and_then(|program| {
            program
                .admit(host)
                .map(|()| Some(std::sync::Arc::new(program)))
        })
        .map_err(|error| FactError::new(format!("{path}.staticProgram"), error))
}

fn parse_aura(object: &Map<String, Value>, path: &str) -> Result<AuraFacts, FactError> {
    reject_unknown(object, AURA_FIELDS, path)?;
    let static_program = parse_static_program(object, crate::ability::StaticHost::Aura, path)?;
    let effect = one_effect(
        [
            true_only(object, "disableMinionsAndArtifactsAtopAffectedSites", path)?
                .then_some(AuraEffect::DisableMinionsAndArtifactsAtopAffectedSites),
            true_only(object, "silenceMinionsAtAffectedSites", path)?.then_some(AuraEffect::SilenceMinionsAtAffectedSites),
            true_only(object, "silenceAffectedSitesAndArtifactsThere", path)?.then_some(AuraEffect::SilenceAffectedSitesAndArtifactsThere),
            true_only(object, "affectedSitesAreFlooded", path)?
                .then_some(AuraEffect::AffectedSitesAreFlooded),
            true_only(
                object,
                "affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold",
                path,
            )?
            .then_some(AuraEffect::AffectedSitesAreNotWaterSitesAndProvideNoWaterThreshold),
            true_only(
                object,
                "affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities",
                path,
            )?
            .then_some(
                AuraEffect::AffectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities,
            ),
            fixed_integer(
                object,
                "atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep",
                3,
                path,
            )?
            .then_some(
                AuraEffect::AtEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStepThree,
            ),
            fixed_integer(
                object,
                "atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent",
                3,
                path,
            )?
            .then_some(
                AuraEffect::AtEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacentThree,
            ),
            true_only(
                object,
                "immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns",
                path,
            )?
            .then_some(
                AuraEffect::ImmobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns,
            ),
            true_only(
                object,
                "atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf",
                path,
            )?
            .then_some(AuraEffect::AtStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf),
            parse_aura_enters_place(object, path)?,
            true_only(object, "shelterAffectedSitesUntilControllerTurn", path)?
                .then_some(AuraEffect::ShelterAffectedSitesUntilControllerTurn),
            parse_eruption(object, path)?,
            parse_scorch(object, path)?,
            (static_program.is_some() || object.contains_key("lentProgram"))
                .then_some(AuraEffect::Continuous),
        ],
        path,
    )?;
    Ok(AuraFacts {
        moment: parse_moment(object, crate::ability::StaticHost::Aura, path)?,
        lent: parse_lent(object, crate::ability::StaticHost::Aura, path)?,
        rarity: parse_listed_rarity(object, path)?,
        static_program,
        ordinary: true_only(object, "ordinary", path)?,
        elements: object
            .contains_key("elements")
            .then(|| parse_elements(object, path))
            .transpose()?,
        effect,
        mana_cost: required_nonnegative_integer(object, "manaCost", MAX_SAFE_INTEGER, path)?,
        thresholds: parse_thresholds(object, path)?,
    })
}

/// The damage at the Aura's own site, beside it and at its corners.
fn parse_eruption(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<AuraEffect>, FactError> {
    let Some(value) = object.get("atStartOfControllerTurnErupt") else {
        return Ok(None);
    };
    serde_json::from_value::<[u8; 3]>(value.clone())
        .ok()
        .filter(|amounts| !amounts.contains(&0))
        .map(|amounts| Some(AuraEffect::AtStartOfControllerTurnErupt(amounts)))
        .ok_or_else(|| {
            FactError::new(
                format!("{path}.atStartOfControllerTurnErupt"),
                "must be three amounts of 1-255",
            )
        })
}

/// The damage to surface minions inside the Aura's squares and to all others.
fn parse_scorch(object: &Map<String, Value>, path: &str) -> Result<Option<AuraEffect>, FactError> {
    let Some(value) = object.get("atEndOfEachTurnScorchThenMoveWest") else {
        return Ok(None);
    };
    serde_json::from_value::<[u8; 2]>(value.clone())
        .ok()
        .filter(|amounts| !amounts.contains(&0))
        .map(|amounts| Some(AuraEffect::AtEndOfEachTurnScorchThenMoveWest(amounts)))
        .ok_or_else(|| {
            FactError::new(
                format!("{path}.atEndOfEachTurnScorchThenMoveWest"),
                "must be two amounts of 1-255",
            )
        })
}

/// The one entry ability an Aura can have so far.
fn parse_aura_enters_place(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<AuraEffect>, FactError> {
    use crate::ability::{CardSet, Effect, EnteredPlace, EnteringWho, EntryLimit, TargetWord};
    let Some((ability, error)) = read_enters_place(object, path)? else {
        return Ok(None);
    };
    let supported = ability.who == EnteringWho::Minion
        && ability.place == EnteredPlace::AffectedWaterSite
        && ability.limit == EntryLimit::EveryTime
        && ability.program.selection.is_none()
        && !ability.program.optional_selection
        && matches!(
            &ability.program.effects[..],
            [
                Effect::Submerge {
                    recipients: CardSet::Target(TargetWord::Entered)
                },
                Effect::ReturnSourceToHand {}
            ]
        );
    if !supported {
        return Err(error(
            "an Aura may only submerge a minion that enters an affected water site, each time, \
             and then return to hand"
                .to_owned(),
        ));
    }
    Ok(Some(
        AuraEffect::AtMinionEntersAffectedWaterSiteSubmergeItThenReturnSelf,
    ))
}

fn parse_damage_grid(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<[u8; 5]>, FactError> {
    let field = "damageUnitsAboveAndBelowTargetSiteByManhattanDistance";
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let values = value.as_array().ok_or_else(|| {
        FactError::new(
            format!("{path}.{field}"),
            "must contain five supported positive damage values",
        )
    })?;
    if values.len() != 5 {
        return Err(FactError::new(
            format!("{path}.{field}"),
            "must contain five supported positive damage values",
        ));
    }
    let mut damage = [0; 5];
    for (index, value) in values.iter().enumerate() {
        let Some(amount) = safe_integer(value) else {
            return Err(FactError::new(
                format!("{path}.{field}"),
                "must contain five supported positive damage values",
            ));
        };
        if !(1..=100).contains(&amount) {
            return Err(FactError::new(
                format!("{path}.{field}"),
                "must contain five supported positive damage values",
            ));
        }
        damage[index] = match u8::try_from(amount) {
            Ok(amount) => amount,
            Err(_) => unreachable!("damage was already bounded to u8"),
        };
    }
    Ok(Some(damage))
}

#[expect(
    clippy::too_many_lines,
    reason = "the effect list intentionally mirrors the fail-closed Magic contract"
)]
fn parse_magic(object: &Map<String, Value>, path: &str) -> Result<MagicFacts, FactError> {
    reject_unknown(object, MAGIC_FIELDS, path)?;
    let program = if let Some(value) = object.get("effectProgram") {
        reject_unknown(
            object,
            &[
                "cardType",
                "manaCost",
                "thresholds",
                "elements",
                "effectProgram",
                "rarity",
                "ordinary",
                "alsoCastBy",
                "castFromCemeteryThenBanished",
                "discardCardAsAdditionalCost",
                "payLifeAsAdditionalCost",
            ],
            path,
        )?;
        let program: crate::ability::AbilityProgram = serde_json::from_value(value.clone())
            .map_err(|error| FactError::new(format!("{path}.effectProgram"), error.to_string()))?;
        program
            .validate()
            .map_err(|error| FactError::new(format!("{path}.effectProgram"), error))?;
        program
            .admit(crate::ability::EntryContext::Magic)
            .map_err(|error| FactError::new(format!("{path}.effectProgram"), error))?;
        Some(std::sync::Arc::new(program))
    } else {
        None
    };

    let target_nearby = optional_bool(object, "targetNearby", path)?;
    let untap_target_minion_after_damage = true_only(object, "untapTargetMinionAfterDamage", path)?;
    let damage_target =
        optional_bounded_integer(object, "damageTargetUnit", 1, MAX_COMBAT_STAT, path)?;
    if object.contains_key("targetNearby") && damage_target.is_none() {
        return Err(FactError::new(
            format!("{path}.targetNearby"),
            "requires damageTargetUnit",
        ));
    }
    if untap_target_minion_after_damage && damage_target.is_none() {
        return Err(FactError::new(
            format!("{path}.untapTargetMinionAfterDamage"),
            "requires damageTargetUnit",
        ));
    }

    let discard_card = true_only(object, "discardCardAsAdditionalCost", path)?;
    let discard_site = true_only(object, "discardSiteAsAdditionalCost", path)?;
    let destroy_site = true_only(object, "destroyTargetSite", path)?;
    let damage_grid = parse_damage_grid(object, path)?;
    let craterize = discard_site && destroy_site && damage_grid.is_some();
    if (discard_site || damage_grid.is_some()) && !craterize {
        return Err(FactError::new(
            path,
            "site-destruction grid damage facts must be defined together",
        ));
    }
    if discard_card && discard_site {
        return Err(FactError::new(
            path,
            "competing additional discard costs are unsupported",
        ));
    }
    let pay_life_as_additional_cost =
        optional_bounded_integer(object, "payLifeAsAdditionalCost", 1, MAX_COMBAT_STAT, path)?
            .map(compact_u8);
    if pay_life_as_additional_cost.is_some() && (discard_card || discard_site) {
        return Err(FactError::new(
            path,
            "competing additional costs are unsupported",
        ));
    }

    let allied_token_reference =
        parse_reference(object, "summonTokenToAlliedMinionThenDrawSpell", path)?;
    let token_reference = parse_reference(
        object,
        "summonTokenToEachControlledSiteBorderingEnemySite",
        path,
    )?;
    let effect = one_effect(
        [
            program.map(MagicEffect::Program),
            true_only(
                object,
                "banishDemonAndUndeadMinionsAtLocationWithinTwoSteps",
                path,
            )?
            .then_some(MagicEffect::BanishDemonAndUndeadMinionsAtLocationWithinTwoSteps),
            true_only(object, "burrowAllMinionsAndArtifactsAtTargetLandSite", path)?
                .then_some(MagicEffect::BurrowAllMinionsAndArtifactsAtTargetLandSite),
            true_only(object, "burrowTargetAdjacentMinion", path)?
                .then_some(MagicEffect::BurrowTargetAdjacentMinion),
            true_only(object, "burrowTargetMinionOrArtifact", path)?
                .then_some(MagicEffect::BurrowTargetMinionOrArtifact),
            true_only(object, "damageChainNearbyUnits", path)?
                .then_some(MagicEffect::DamageChainNearbyUnits),
            fixed_integer(object, "damageEachAbovegroundMinion", 1, path)?
                .then_some(MagicEffect::DamageEachAbovegroundMinionOne),
            optional_bounded_integer(
                object,
                "damageEachUnitAtLocationWithinTwoSteps",
                1,
                MAX_COMBAT_STAT,
                path,
            )?
            .map(|amount| MagicEffect::DamageEachUnitAtLocationWithinTwoSteps(compact_u8(amount))),
            optional_bounded_integer(
                object,
                "damageRandomUnitAtLocation",
                1,
                MAX_COMBAT_STAT,
                path,
            )?
            .map(|amount| MagicEffect::DamageRandomUnitAtLocation(compact_u8(amount))),
            damage_target.map(|amount| MagicEffect::DamageTargetUnit {
                amount: compact_u8(amount),
                target_nearby,
                untap_target_minion_after_damage,
            }),
            true_only(
                object,
                "destroyArtifactsAndAurasAtLocationWithinTwoSteps",
                path,
            )?
            .then_some(MagicEffect::DestroyArtifactsAndAurasAtLocationWithinTwoSteps),
            true_only(object, "destroyMinionsAtWaterSiteWithinTwoSteps", path)?
                .then_some(MagicEffect::DestroyMinionsAtWaterSiteWithinTwoSteps),
            fixed_integer(object, "destroyOwnArtifactAtLocationForAreaDamage", 3, path)?
                .then_some(MagicEffect::DestroyOwnArtifactAtLocationForAreaDamage(3)),
            true_only(
                object,
                "destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps",
                path,
            )?
            .then_some(MagicEffect::DestroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps),
            true_only(object, "destroyTargetArtifact", path)?
                .then_some(MagicEffect::DestroyTargetArtifact),
            true_only(object, "destroyTargetAura", path)?.then_some(MagicEffect::DestroyTargetAura),
            (destroy_site && damage_grid.is_none()).then_some(MagicEffect::DestroyTargetSite),
            damage_grid.map(MagicEffect::DestroyTargetSiteWithDamageGrid),
            true_only(
                object,
                "disableTargetMinionWithinTwoStepsUntilDamaged",
                path,
            )?
            .then_some(MagicEffect::DisableTargetMinionWithinTwoStepsUntilDamaged),
            true_only(object, "disableTargetNearbyMinionUntilNextTurn", path)?
                .then_some(MagicEffect::DisableTargetNearbyMinionUntilNextTurn),
            optional_bounded_integer(object, "drawSites", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::DrawSites(compact_u8(count))),
            true_only(object, "drawSiteThenMayPlayLandSite", path)?
                .then_some(MagicEffect::DrawSiteThenMayPlayLandSite),
            true_only(object, "drawSiteThenMayPlayWaterSite", path)?
                .then_some(MagicEffect::DrawSiteThenMayPlayWaterSite),
            optional_bounded_integer(object, "drawSpells", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::DrawSpells(compact_u8(count))),
            true_only(object, "fightAllyWithAdjacentEnemy", path)?
                .then_some(MagicEffect::FightAllyWithAdjacentEnemy),
            true_only(object, "gainControlOfTargetEnemyMinionThisTurn", path)?
                .then_some(MagicEffect::GainControlOfTargetEnemyMinionThisTurn),
            true_only(
                object,
                "gainControlOfTargetEnemyMinionUntilStealthLost",
                path,
            )?
            .then_some(MagicEffect::GainControlOfTargetEnemyMinionUntilStealthLost),
            true_only(object, "gainControlOfTargetNearbyMinion", path)?
                .then_some(MagicEffect::GainControlOfTargetNearbyMinion),
            true_only(object, "grantAirborneToAllyThisTurn", path)?
                .then_some(MagicEffect::GrantAirborneToAllyThisTurn),
            true_only(object, "grantAirborneToAllyThisTurnThenDrawSpell", path)?
                .then_some(MagicEffect::GrantAirborneToAllyThisTurnThenDrawSpell),
            true_only(object, "grantAirborneToTargetMinion", path)?
                .then_some(MagicEffect::GrantAirborneToTargetMinion),
            true_only(object, "grantChargeToAllyThisTurn", path)?
                .then_some(MagicEffect::GrantChargeToAllyThisTurn),
            true_only(object, "grantDoubleDamageToAllyNextStrikeThisTurn", path)?
                .then_some(MagicEffect::GrantDoubleDamageToAllyNextStrikeThisTurn),
            true_only(object, "grantFirstStrikeToAllyThisTurn", path)?
                .then_some(MagicEffect::GrantFirstStrikeToAllyThisTurn),
            true_only(object, "grantLethalToAllyThisTurn", path)?
                .then_some(MagicEffect::GrantLethalToAllyThisTurn),
            true_only(object, "grantLethalToAllyThisTurnThenDrawSpell", path)?
                .then_some(MagicEffect::GrantLethalToAllyThisTurnThenDrawSpell),
            true_only(object, "grantMovementOneToAllyThisTurnThenDrawSpell", path)?
                .then_some(MagicEffect::GrantMovementOneToAllyThisTurnThenDrawSpell),
            fixed_integer(object, "grantPowerToAllyThisTurn", 2, path)?
                .then_some(MagicEffect::GrantPowerTwoToAllyThisTurn),
            true_only(object, "grantPowerTwoToAllyThisTurnThenDrawSpell", path)?
                .then_some(MagicEffect::GrantPowerTwoToAllyThisTurnThenDrawSpell),
            true_only(object, "grantRangedToAllyThisTurn", path)?
                .then_some(MagicEffect::GrantRangedToAllyThisTurn),
            true_only(object, "grantStealthToAlliedMinionsThenDrawSpell", path)?
                .then_some(MagicEffect::GrantStealthToAlliedMinionsThenDrawSpell),
            true_only(
                object,
                "grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell",
                path,
            )?
            .then_some(MagicEffect::GrantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell),
            true_only(object, "grantStealthToTargetMinion", path)?
                .then_some(MagicEffect::GrantStealthToTargetMinion),
            true_only(object, "grantWardToTargetMinion", path)?
                .then_some(MagicEffect::GrantWardToTargetMinion),
            true_only(object, "wardEachAlliedMinionAtTargetWaterSite", path)?
                .then_some(MagicEffect::WardEachAlliedMinionAtTargetWaterSite),
            true_only(object, "wardNearbyMinionOrSite", path)?
                .then_some(MagicEffect::WardNearbyMinionOrSite),
            optional_bounded_integer(object, "healController", 1, MAX_COMBAT_STAT, path)?
                .map(|amount| MagicEffect::HealController(compact_u8(amount))),
            optional_bounded_integer(object, "healTargetMinion", 1, MAX_COMBAT_STAT, path)?
                .map(|amount| MagicEffect::HealTargetMinion(compact_u8(amount))),
            true_only(object, "killMortalMinionsAtLocationWithinTwoSteps", path)?
                .then_some(MagicEffect::KillMortalMinionsAtLocationWithinTwoSteps),
            true_only(object, "killTargetMinion", path)?.then_some(MagicEffect::KillTargetMinion),
            true_only(object, "killTargetWoundedMinion", path)?
                .then_some(MagicEffect::KillTargetWoundedMinion),
            true_only(object, "leapAttackAlly", path)?.then_some(MagicEffect::LeapAttackAlly),
            true_only(object, "lureEnemyMinionOneStepCloser", path)?
                .then_some(MagicEffect::LureEnemyMinionOneStepCloser),
            optional_bounded_integer(object, "millSites", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::MillSites(compact_u8(count))),
            optional_bounded_integer(object, "millSpells", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::MillSpells(compact_u8(count))),
            optional_bounded_integer(object, "targetPlayerDrawsSites", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::TargetPlayerDrawsSites(compact_u8(count))),
            optional_bounded_integer(object, "targetPlayerDrawsSpells", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::TargetPlayerDrawsSpells(compact_u8(count))),
            true_only(object, "returnMinionFromOwnCemetery", path)?
                .then_some(MagicEffect::ReturnMinionFromOwnCemetery),
            true_only(
                object,
                "returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell",
                path,
            )?
            .then_some(MagicEffect::ReturnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell),
            true_only(object, "returnTargetArtifactFromOwnCemetery", path)?
                .then_some(MagicEffect::ReturnTargetArtifactFromOwnCemetery),
            true_only(object, "returnTargetAuraFromOwnCemetery", path)?
                .then_some(MagicEffect::ReturnTargetAuraFromOwnCemetery),
            true_only(object, "returnTargetMagicFromOwnCemetery", path)?
                .then_some(MagicEffect::ReturnTargetMagicFromOwnCemetery),
            true_only(object, "returnTargetArtifactToOwnerHand", path)?
                .then_some(MagicEffect::ReturnTargetArtifactToOwnerHand),
            true_only(object, "returnTargetAuraToOwnerHand", path)?
                .then_some(MagicEffect::ReturnTargetAuraToOwnerHand),
            true_only(object, "returnTargetMinionToOwnerHand", path)?
                .then_some(MagicEffect::ReturnTargetMinionToOwnerHand),
            true_only(object, "returnTargetSiteFromOwnCemetery", path)?
                .then_some(MagicEffect::ReturnTargetSiteFromOwnCemetery),
            true_only(object, "returnTargetSiteToOwnerHand", path)?
                .then_some(MagicEffect::ReturnTargetSiteToOwnerHand),
            true_only(object, "allyStrikesEachEnemyAtItsLocation", path)?
                .then_some(MagicEffect::AllyStrikesEachEnemyAtItsLocation),
            true_only(object, "allyTakesUpToTwoSteps", path)?
                .then_some(MagicEffect::AllyTakesUpToTwoSteps),
            true_only(object, "allySubmergesTargetNearbyMinion", path)?
                .then_some(MagicEffect::AllySubmergesTargetNearbyMinion),
            true_only(object, "submergeTargetMinion", path)?
                .then_some(MagicEffect::SubmergeTargetMinion),
            true_only(object, "summonRandomMinionFromAnyCemetery", path)?
                .then_some(MagicEffect::SummonRandomMinionFromAnyCemetery),
            allied_token_reference.map(MagicEffect::SummonTokenToAlliedMinionThenDrawSpell),
            token_reference.map(MagicEffect::SummonTokenToEachControlledSiteBorderingEnemySite),
            optional_bounded_integer(object, "targetPlayerDiscardsCards", 1, MAX_DECK_CARDS, path)?
                .map(|count| MagicEffect::TargetPlayerDiscardsCards(compact_u8(count))),
            optional_bounded_integer(object, "targetPlayerGainsLife", 1, MAX_COMBAT_STAT, path)?
                .map(|amount| MagicEffect::TargetPlayerGainsLife(compact_u8(amount))),
            optional_bounded_integer(object, "targetPlayerLosesLife", 1, MAX_COMBAT_STAT, path)?
                .map(|amount| MagicEffect::TargetPlayerLosesLife(compact_u8(amount))),
            true_only(object, "silenceAndTapNearbyMinionThenMayDrawSpell", path)?
                .then_some(MagicEffect::SilenceAndTapNearbyMinionThenMayDrawSpell),
            true_only(object, "tapTargetMinion", path)?.then_some(MagicEffect::TapTargetMinion),
            true_only(object, "teleportAllyToTargetSite", path)?
                .then_some(MagicEffect::TeleportAllyToTargetSite),
            true_only(object, "teleportNearbyAllyThenDrawCard", path)?
                .then_some(MagicEffect::TeleportNearbyAllyThenDrawCard),
            true_only(
                object,
                "teleportTargetMinionArtifactOrAuraOneDiagonal",
                path,
            )?
            .then_some(MagicEffect::TeleportTargetMinionArtifactOrAuraOneDiagonal),
            true_only(object, "untapTargetMinion", path)?.then_some(MagicEffect::UntapTargetMinion),
        ],
        path,
    )?;
    Ok(MagicFacts {
        rarity: parse_listed_rarity(object, path)?,
        ordinary: true_only(object, "ordinary", path)?,
        also_cast_by: parse_also_cast_by(object, path)?,
        elements: object
            .contains_key("elements")
            .then(|| parse_elements(object, path))
            .transpose()?,
        cast_from_cemetery_then_banished: true_only(object, "castFromCemeteryThenBanished", path)?,
        discard_card_as_additional_cost: discard_card,
        effect,
        mana_cost: required_nonnegative_integer(object, "manaCost", MAX_SAFE_INTEGER, path)?,
        pay_life_as_additional_cost,
        thresholds: parse_thresholds(object, path)?,
    })
}

fn parse_also_cast_by(object: &Map<String, Value>, path: &str) -> Result<Vec<String>, FactError> {
    let Some(value) = object.get("alsoCastBy") else {
        return Ok(Vec::new());
    };
    let names: Option<Vec<String>> = value.as_array().and_then(|names| {
        names
            .iter()
            .map(|name| name.as_str().map(str::to_owned))
            .collect()
    });
    names
        .filter(|names| {
            (1..=4).contains(&names.len())
                && names.windows(2).all(|pair| pair[0] < pair[1])
                && names.iter().all(|name| (1..=32).contains(&name.len()))
        })
        .ok_or_else(|| {
            FactError::new(
                format!("{path}.alsoCastBy"),
                "must list 1-4 subtypes once each, in order",
            )
        })
}

fn at_most_one<T>(
    effects: impl IntoIterator<Item = Option<T>>,
    path: &str,
    problem: &str,
) -> Result<Option<T>, FactError> {
    let mut effects = effects.into_iter().flatten();
    let effect = effects.next();
    if effects.next().is_some() {
        return Err(FactError::new(path, problem));
    }
    Ok(effect)
}

fn parse_alternative_summon_payment(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<AlternativeSummonPayment>, FactError> {
    at_most_one(
        [
            true_only(object, "discardRandomCardInsteadOfMana", path)?
                .then_some(AlternativeSummonPayment::DiscardRandomCardInsteadOfMana),
            fixed_integer(
                object,
                "sacrificeMinionAtSummoningLocationForManaDiscount",
                2,
                path,
            )?
            .then_some(
                AlternativeSummonPayment::SacrificeMinionAtSummoningLocationForManaDiscountTwo,
            ),
        ],
        path,
        "competing alternative summon payments are unsupported",
    )
}

fn parse_end_turn_stealth(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<EndTurnStealth>, FactError> {
    at_most_one(
        [
            optional_bool(object, "gainsStealthAtEndOfTurn", path)?
                .then_some(EndTurnStealth::Always),
            optional_bool(object, "gainsStealthAtEndOfTurnIfNoEnemiesNearby", path)?
                .then_some(EndTurnStealth::IfNoEnemiesNearby),
        ],
        path,
        "simultaneous unconditional and conditional end-turn Stealth are unsupported",
    )
}

fn parse_movement_restriction(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<BasicMovementRestriction>, FactError> {
    at_most_one(
        [
            optional_bool(object, "movesOnlyForward", path)?
                .then_some(BasicMovementRestriction::ForwardOnly),
            optional_bool(object, "movesOnlySideways", path)?
                .then_some(BasicMovementRestriction::SidewaysOnly),
        ],
        path,
        "cannot move only forward and only sideways",
    )
}

fn parse_required_cast_region(
    object: &Map<String, Value>,
    path: &str,
    burrowing: bool,
    submerge: bool,
) -> Result<Option<RequiredCastRegion>, FactError> {
    let underground = optional_bool(object, "mustBeCastBurrowed", path)?;
    let underwater = optional_bool(object, "mustBeCastSubmerged", path)?;
    if underground && !burrowing {
        return Err(FactError::new(
            format!("{path}.mustBeCastBurrowed"),
            "requires Burrowing",
        ));
    }
    if underwater && !submerge {
        return Err(FactError::new(
            format!("{path}.mustBeCastSubmerged"),
            "requires Submerge",
        ));
    }
    at_most_one(
        [
            underground.then_some(RequiredCastRegion::Underground),
            underwater.then_some(RequiredCastRegion::Underwater),
        ],
        path,
        "cannot require both burrowed and submerged casting",
    )
}

fn parse_damage_source_filter(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<DamageSourceFilter>, FactError> {
    let Some(value) = object.get("preventsDamageFrom") else {
        return Ok(None);
    };
    let filter = match value.as_str() {
        Some("ranged-strikes") => DamageSourceFilter::RangedStrikes,
        Some("magic") => DamageSourceFilter::Magic(None),
        Some("earth-magic") => DamageSourceFilter::Magic(Some(Element::Earth)),
        Some("fire-magic") => DamageSourceFilter::Magic(Some(Element::Fire)),
        Some("water-magic") => DamageSourceFilter::Magic(Some(Element::Water)),
        Some("air-magic") => DamageSourceFilter::Magic(Some(Element::Air)),
        _ => {
            return Err(FactError::new(
                format!("{path}.preventsDamageFrom"),
                "must be a supported damage source filter",
            ));
        }
    };
    Ok(Some(filter))
}

fn parse_damage_prevention(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<DamagePrevention>, FactError> {
    at_most_one(
        [
            parse_damage_source_filter(object, path)?.map(DamagePrevention::PreventsDamageFrom),
            optional_bounded_integer(object, "takesLessDamage", 1, MAX_COMBAT_STAT, path)?
                .map(|amount| DamagePrevention::TakesLessDamage(compact_u8(amount))),
            optional_bounded_integer(
                object,
                "preventsDamageFromUnitsWithPowerAtLeast",
                1,
                MAX_COMBAT_STAT,
                path,
            )?
            .map(|power| {
                DamagePrevention::PreventsDamageFromUnitsWithPowerAtLeast(compact_u8(power))
            }),
            optional_bool(object, "ward", path)?.then_some(DamagePrevention::Ward),
        ],
        path,
        "competing damage prevention effects are unsupported",
    )
}

fn parse_nearby_damage_prevention(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<NearbyDamagePrevention>, FactError> {
    let Some(value) = object.get("nearbyDamagePrevention") else {
        return Ok(None);
    };
    let nested_path = format!("{path}.nearbyDamagePrevention");
    let grant = value
        .as_object()
        .ok_or_else(|| FactError::new(&nested_path, "must be an object"))?;
    reject_unknown(
        grant,
        &[
            "alliedOnly",
            "recipientSubtype",
            "takesLessDamage",
            "preventsDamageFrom",
            "preventsDamageFromUnitsWithPowerAtLeast",
        ],
        &nested_path,
    )?;
    Ok(Some(NearbyDamagePrevention {
        allied_only: true_only(grant, "alliedOnly", &nested_path)?,
        recipient_subtype: grant
            .get("recipientSubtype")
            .map(|value| {
                value
                    .as_str()
                    .filter(|name| valid_subtype_name(name))
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        FactError::new(
                            &nested_path,
                            "recipientSubtype must be a nonempty subtype name of at most 64 bytes",
                        )
                    })
            })
            .transpose()?,
        prevention: parse_damage_prevention(grant, &nested_path)?
            .ok_or_else(|| FactError::new(&nested_path, "must contain one prevention selector"))?,
    }))
}

fn parse_provides(object: &Map<String, Value>, path: &str) -> Result<Option<Element>, FactError> {
    let Some(value) = object.get("provides") else {
        return Ok(None);
    };
    value
        .as_str()
        .and_then(Element::parse)
        .map(Some)
        .ok_or_else(|| FactError::new(format!("{path}.provides"), "must be a supported element"))
}

/// Legacy end-of-turn clauses whose order against an authored program would be a guess.
const LEGACY_END_OF_TURN_FIELDS: &[&str] = &[
    "atEndOfControllerTurnControllerGainsLife",
    "atEndOfControllerTurnControllerLosesLife",
    "atEndOfControllerTurnDamageEachOtherUnitHere",
    "diesAtEndOfControllerTurn",
    "gainsStealthAtEndOfTurn",
    "gainsStealthAtEndOfTurnIfNoEnemiesNearby",
    "untapsAtEndOfControllerTurn",
];

fn parse_turn_program(
    object: &Map<String, Value>,
    path: &str,
    field: &str,
    boundary: &str,
    entry: crate::ability::EntryContext,
    is_legacy: impl Fn(&str) -> bool,
) -> Result<Option<std::sync::Arc<crate::ability::AbilityProgram>>, FactError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let path = format!("{path}.{field}");
    if object.keys().any(|field| is_legacy(field)) {
        return Err(FactError::new(
            path,
            format!("cannot be mixed with legacy {boundary} effects"),
        ));
    }
    let program: crate::ability::AbilityProgram = serde_json::from_value(value.clone())
        .map_err(|error| FactError::new(path.clone(), error.to_string()))?;
    program
        .validate()
        .map_err(|error| FactError::new(path.clone(), error))?;
    program
        .admit(entry)
        .map_err(|error| FactError::new(path, error))?;
    Ok(Some(std::sync::Arc::new(program)))
}

type EntersPlaceError = Box<dyn Fn(String) -> FactError>;

/// An ability for entering a place, with its program, and how to report what it can't do.
fn read_enters_place(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<(crate::ability::EntersPlaceAbility, EntersPlaceError)>, FactError> {
    let Some(value) = object.get("atEntersPlaceProgram") else {
        return Ok(None);
    };
    let path = format!("{path}.atEntersPlaceProgram");
    let error = move |message: String| FactError::new(path.clone(), message);
    let ability: crate::ability::EntersPlaceAbility =
        serde_json::from_value(value.clone()).map_err(|cause| error(cause.to_string()))?;
    ability.program.validate().map_err(&error)?;
    ability
        .program
        .admit(crate::ability::EntryContext::EntersPlace)
        .map_err(&error)?;
    Ok(Some((ability, Box::new(error))))
}

/// A minion's ability for entering a place.
fn parse_enters_place(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<crate::ability::EntersPlaceAbility>, FactError> {
    use crate::ability::{EnteredPlace, EnteringWho, EntryLimit};
    let Some((ability, error)) = read_enters_place(object, path)? else {
        return Ok(None);
    };
    // Both could trigger from one arrival, and nothing tells the two apart when ordering them.
    if object.keys().any(|field| field.starts_with("genesis")) {
        return Err(error("cannot be combined with Genesis effects".to_owned()));
    }
    if ability.who == EnteringWho::Enemy {
        use crate::ability::Effect;
        if ability.place != EnteredPlace::OwnSiteNearby
            || ability.limit != EntryLimit::EveryTime
            || ability.program.selection.is_some()
            || !matches!(
                ability.program.effects[..],
                [Effect::May { then: 1 }, Effect::Emerge {}]
            )
            || object.get("burrowing") != Some(&Value::Bool(true))
            || object.contains_key("occupiesSquareArea")
        {
            return Err(error(
                "a one-square minion with Burrowing may only come up, each time, where an enemy enters a site of its controller near it".to_owned(),
            ));
        }
        return Ok(Some(ability));
    }
    if ability.who != EnteringWho::Itself
        || ability.place != EnteredPlace::Corner
        || ability.limit != EntryLimit::FirstPerPlace
    {
        return Err(error(
            "a minion may only watch the first time it enters each corner itself".to_owned(),
        ));
    }
    // Only draws so far: anything that moves or kills in the middle of a step is not worked out.
    let draws = ability.program.effects.iter().all(|effect| {
        matches!(
            effect,
            crate::ability::Effect::May { .. }
                | crate::ability::Effect::Draw { .. }
                | crate::ability::Effect::DrawCard { .. }
        )
    });
    if !draws || ability.program.selection.is_some() {
        return Err(error("only draws are supported".to_owned()));
    }
    Ok(Some(ability))
}

/// One printed activated ability: what its controller pays, how often, and what it does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActivatedAbility {
    /// Taps the unit itself.
    pub taps: bool,
    /// Mana paid.
    pub mana: u8,
    /// Usable once each turn by the same object.
    pub once_per_turn: bool,
    /// Usable once by the same object while it stays in the realm.
    pub once_per_game: bool,
    /// Ends the minion's own Stealth, which it must have.
    pub breaks_stealth: bool,
    /// Banishes every dead minion of this element from its controller's own cemetery.
    pub banishes_dead: Option<Element>,
    /// Banishes one dead minion, which its controller names, from either cemetery.
    pub banishes_one_dead: bool,
    /// Sacrifices the source itself, which stays in the realm until the ability has resolved.
    pub sacrifices_self: bool,
    /// It works only from its owner's cemetery, which it leaves for good as part of the cost.
    pub banishes_self: bool,
    /// Affinity its controller must have, all of it at once, to use it, without spending any.
    pub requires_affinity: Thresholds,
    pub program: std::sync::Arc<crate::ability::AbilityProgram>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawActivatedAbility {
    #[serde(default)]
    cost: Vec<RawActivationCost>,
    #[serde(default)]
    limit: Option<RawActivationLimit>,
    #[serde(default)]
    requires: Option<Value>,
    program: crate::ability::AbilityProgram,
}

#[derive(serde::Deserialize)]
#[serde(tag = "cost", rename_all = "kebab-case", deny_unknown_fields)]
enum RawActivationCost {
    Tap {},
    BreakStealth {},
    /// The card banishes itself from its owner's cemetery, the only place it works from.
    BanishSelfFromCemetery {},
    SacrificeSelf {},
    Mana {
        amount: u8,
    },
    BanishOneDead {
        kind: RawBanishedKind,
    },
    BanishDead {
        kind: RawBanishedKind,
        element: Element,
    },
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawActivationRequirement {
    affinity: Element,
    at_least: u8,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawBanishedKind {
    Minion,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RawActivationLimit {
    OncePerGame,
    OncePerTurn,
}

/// One element is written as an object, and two or more as a list of them.
fn parse_required_affinity(value: Value) -> Result<Thresholds, String> {
    let several = value.is_array();
    let entries = match value {
        Value::Array(entries) => entries,
        one => vec![one],
    };
    if several && entries.len() < 2 {
        return Err("requires must list at least two elements".to_owned());
    }
    let mut required = Thresholds::default();
    for entry in entries {
        if !entry.is_object() {
            return Err("requires must be an object or a list of objects".to_owned());
        }
        let RawActivationRequirement { affinity, at_least } =
            serde_json::from_value(entry).map_err(|cause| cause.to_string())?;
        if !(1..=20).contains(&at_least) {
            return Err("requires.atLeast must be 1-20".to_owned());
        }
        if required.get(affinity) > 0 {
            return Err("requires must name each element once".to_owned());
        }
        required.0[affinity.index()] = u64::from(at_least);
    }
    Ok(required)
}

fn parse_activated_program(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<ActivatedAbility>, FactError> {
    let Some(value) = object.get("activatedProgram") else {
        return Ok(None);
    };
    let error = |message: String| FactError::new(format!("{path}.activatedProgram"), message);
    let card_type = object.get("cardType").and_then(Value::as_str);
    let on_site = card_type == Some("site");
    if object.contains_key("tapToDamageEachUnitAtAdjacentLocation") {
        return Err(error(
            "cannot be mixed with the legacy area damage activation".to_owned(),
        ));
    }
    let raw: RawActivatedAbility =
        serde_json::from_value(value.clone()).map_err(|cause| error(cause.to_string()))?;
    let mut ability = ActivatedAbility {
        taps: false,
        mana: 0,
        once_per_turn: matches!(raw.limit, Some(RawActivationLimit::OncePerTurn)),
        once_per_game: matches!(raw.limit, Some(RawActivationLimit::OncePerGame)),
        breaks_stealth: false,
        banishes_dead: None,
        banishes_one_dead: false,
        sacrifices_self: false,
        banishes_self: false,
        requires_affinity: raw
            .requires
            .map_or_else(|| Ok(Thresholds::default()), parse_required_affinity)
            .map_err(error)?,
        program: std::sync::Arc::new(raw.program),
    };
    for cost in raw.cost {
        match cost {
            RawActivationCost::Tap {} if !ability.taps => ability.taps = true,
            RawActivationCost::BanishSelfFromCemetery {} if !ability.banishes_self => {
                ability.banishes_self = true;
            }
            RawActivationCost::BreakStealth {} if !ability.breaks_stealth => {
                ability.breaks_stealth = true;
            }
            RawActivationCost::SacrificeSelf {} if !ability.sacrifices_self => {
                ability.sacrifices_self = true;
            }
            RawActivationCost::Mana { amount }
                if ability.mana == 0 && (1..=20).contains(&amount) =>
            {
                ability.mana = amount;
            }
            RawActivationCost::BanishOneDead {
                kind: RawBanishedKind::Minion,
            } if !ability.banishes_one_dead => ability.banishes_one_dead = true,
            RawActivationCost::BanishDead {
                kind: RawBanishedKind::Minion,
                element,
            } if ability.banishes_dead.is_none() => ability.banishes_dead = Some(element),
            _ => {
                return Err(error(
                    "cost must list each cost at most once, with a mana payment of 1-20".to_owned(),
                ));
            }
        }
    }
    let transforms = on_site && ability.program.source_form().is_some();
    let goes = ability.program.effects.iter().any(|effect| {
        matches!(
            effect,
            crate::ability::Effect::Special {
                what: crate::ability::Special::SacrificeSelf
            }
        )
    });
    if !transforms
        && !goes
        && !ability.taps
        && ability.mana == 0
        && ability.banishes_dead.is_none()
        && !ability.banishes_one_dead
        && !ability.sacrifices_self
        && !ability.banishes_self
        && !ability.breaks_stealth
        && !ability.once_per_turn
        && !ability.once_per_game
    {
        return Err(error("needs a cost or a once-per-turn limit".to_owned()));
    }
    let trap = on_site && object.contains_key("trap");
    if trap != (on_site && ability.once_per_game) {
        return Err(error("once-per-game goes with a Trap".to_owned()));
    }
    if card_type != Some("minion")
        && (ability.breaks_stealth || (ability.once_per_game && !trap) || ability.banishes_one_dead)
    {
        return Err(error(
            "break-stealth, banish-one-dead and once-per-game are supported only on minions"
                .to_owned(),
        ));
    }
    if ability.banishes_self {
        check_cemetery_activation(&ability, card_type).map_err(error)?;
    }
    if !on_site && ability.sacrifices_self {
        return Err(error(
            "sacrifice-self is supported only on sites".to_owned(),
        ));
    }
    ability
        .program
        .validate_paid_with(ability.banishes_dead)
        .map_err(error)?;
    if ability.program.effects.iter().any(
        |effect| matches!(effect, crate::ability::Effect::Special { what } if what.needs_lender()),
    ) {
        return Err(error("only a lent ability can name who lent it".to_owned()));
    }
    ability
        .program
        .admit(if on_site {
            crate::ability::EntryContext::SiteActivated
        } else {
            crate::ability::EntryContext::Activated
        })
        .map_err(error)?;
    if trap {
        check_trap(&ability).map_err(error)?;
    } else if on_site {
        check_site_activation(&ability).map_err(error)?;
    }
    // An Avatar has life, not damage, so all of its damage is no amount.
    if ability.program.heals_source_by_damage() && card_type != Some("minion") {
        return Err(error(
            "healing the source by its damage requires a minion source".to_owned(),
        ));
    }
    if card_type != Some("minion")
        && matches!(
            ability.program.selection,
            Some(crate::ability::SelectionSpec::Unit { power: Some(_), .. })
        )
    {
        return Err(error(
            "a target with less power than the source requires a minion source".to_owned(),
        ));
    }
    // The rules do not say what happens to such a flood once its source has left the realm.
    if ability.program.floods_until_used_again() && card_type != Some("avatar") {
        return Err(error(
            "a flood until used again requires an avatar source".to_owned(),
        ));
    }
    Ok(Some(ability))
}

/// A card in a cemetery stands nowhere, so its ability may only choose a unit anywhere and change
/// it.
fn check_cemetery_activation(
    ability: &ActivatedAbility,
    card_type: Option<&str>,
) -> Result<(), String> {
    use crate::ability::{Effect, SpatialRelation, UnitSet};

    if card_type != Some("minion") {
        return Err("banish-self-from-cemetery is supported only on minions".to_owned());
    }
    if ability.taps
        || ability.breaks_stealth
        || ability.banishes_dead.is_some()
        || ability.banishes_one_dead
        || ability.once_per_turn
        || ability.once_per_game
    {
        return Err("banish-self-from-cemetery goes with mana only".to_owned());
    }
    if ability.program.selection.is_some() {
        return Err("declared selection is unsupported from a cemetery".to_owned());
    }
    for (index, effect) in ability.program.effects.iter().enumerate() {
        let settled = match effect {
            Effect::ChooseUnit(spec) => {
                spec.relation == SpatialRelation::Anywhere && !spec.exclude_source
            }
            Effect::GiveStealth { recipients } | Effect::Grant { recipients, .. } => {
                *recipients == UnitSet::Chosen
            }
            _ => false,
        };
        if !settled {
            return Err(format!("effects[{index}] is unsupported from a cemetery"));
        }
    }
    Ok(())
}

/// A Trap costs mana at most. Its operations have to work with a site as their source.
fn check_trap(ability: &ActivatedAbility) -> Result<(), String> {
    use crate::ability::{Effect, Quantity};

    if ability.taps || ability.banishes_dead.is_some() || ability.sacrifices_self {
        return Err("a Trap costs mana only".to_owned());
    }
    for (index, effect) in ability.program.effects.iter().enumerate() {
        let settled = matches!(
            effect,
            Effect::ChooseSite { .. }
                | Effect::ChooseUnit(_)
                | Effect::ChooseDirection { .. }
                | Effect::Projectile { .. }
                | Effect::Throw { .. }
                | Effect::RollFromCollection { .. }
                | Effect::SwapSites { .. }
                | Effect::CarryForward { .. }
                | Effect::Damage {
                    amount: Quantity::Fixed(_),
                    disables: None,
                    ..
                }
                | Effect::Destroy { .. }
                | Effect::Tap { .. }
                | Effect::SkipNextUntap { .. }
        );
        if !settled {
            return Err(format!("effects[{index}] is unsupported for a Trap"));
        }
    }
    Ok(())
}

/// A site turns into its form and leaves Rubble in one go, so its square is never void. The change
/// ends the ability, which is why it needs neither a cost nor a limit.
fn check_site_transformation(ability: &ActivatedAbility) -> Result<(), String> {
    use crate::ability::Effect;

    if ability.taps
        || ability.mana > 0
        || ability.banishes_dead.is_some()
        || ability.sacrifices_self
        || ability.once_per_turn
    {
        return Err("a site that transforms has no cost or limit".to_owned());
    }
    match &ability.program.effects[..] {
        [Effect::TransformSelf { .. }, Effect::PlaceRubble { .. }] => Ok(()),
        _ => {
            Err("a site that transforms does only transform-self and then place-rubble".to_owned())
        }
    }
}

/// A site is no unit: it has nothing to tap. It may choose and flood a site for free, or damage
/// the units at the sites near it, and only for that may it sacrifice itself.
fn check_site_activation(ability: &ActivatedAbility) -> Result<(), String> {
    use crate::ability::{Effect, Quantity, UnitArea, UnitSet};

    if ability.program.effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::TransformSelf { .. } | Effect::PlaceRubble { .. }
        )
    }) {
        return check_site_transformation(ability);
    }
    if ability.taps || ability.mana > 0 || ability.banishes_dead.is_some() {
        return Err("cost is unsupported for site activated programs".to_owned());
    }
    if ability.program.selection.is_some() {
        return Err("declared selection is unsupported for site activated programs".to_owned());
    }
    for (index, effect) in ability.program.effects.iter().enumerate() {
        let settled = match effect {
            Effect::ChooseSite { .. }
            | Effect::ChooseUnit(_)
            | Effect::FloodSite { .. }
            | Effect::Push { .. }
            | Effect::Step { .. }
            | Effect::SwapSites { .. }
            | Effect::Throw { .. } => !ability.sacrifices_self,
            Effect::Damage {
                recipients: UnitSet::Query(cohort),
                amount: Quantity::Fixed(_),
                disables: None,
            } => {
                cohort.area == UnitArea::SitesNearSource
                    && cohort.subtype.is_none()
                    && cohort.without_keyword.is_none()
                    && !cohort.disabled
                    && !cohort.exclude_source
            }
            _ => false,
        };
        if !settled {
            return Err(format!(
                "effects[{index}] is unsupported for site activated programs"
            ));
        }
    }
    Ok(())
}

/// Admits only the operations whose behaviour inside a Deathrite is settled. A Deathrite
/// resolves while its source and every other dying minion are still in the realm, so
/// operations that enter, move or settle realm objects stay closed until they are proved here.
fn parse_deathrite_program(
    object: &Map<String, Value>,
    path: &str,
) -> Result<Option<std::sync::Arc<crate::ability::AbilityProgram>>, FactError> {
    use crate::ability::AbilityProgram;

    let Some(value) = object.get("deathriteProgram") else {
        return Ok(None);
    };
    let error = |message: String| FactError::new(format!("{path}.deathriteProgram"), message);
    if object
        .keys()
        .any(|field| field.starts_with("deathrite") && field != "deathriteProgram")
    {
        return Err(error(
            "cannot be mixed with legacy Deathrite effects".to_owned(),
        ));
    }
    let program: AbilityProgram =
        serde_json::from_value(value.clone()).map_err(|cause| error(cause.to_string()))?;
    program.validate().map_err(error)?;
    program
        .admit(crate::ability::EntryContext::Deathrite)
        .map_err(error)?;
    check_deathrite_steps(&program).map_err(error)?;
    Ok(Some(std::sync::Arc::new(program)))
}

/// The operations and combinations a Deathrite program may use, each with settled timing.
fn check_deathrite_steps(program: &crate::ability::AbilityProgram) -> Result<(), String> {
    use crate::ability::{Effect, Quantity, TokenDestination};

    if matches!(
        program.effects[..],
        [Effect::May { then: 1 }, Effect::WardSourceSite {}]
    ) {
        return Ok(());
    }
    if matches!(
        program.effects[..],
        [Effect::Special {
            what: crate::ability::Special::OpponentDiscardsRandom
        }]
    ) {
        return Ok(());
    }
    let mut damaged = false;
    let mut drawn_after_damage = 0_u8;
    for (index, effect) in program.effects.iter().enumerate() {
        // Deaths from one damage step wait for the rest of the program. How a second wave, or
        // the pause between several draws, orders against them is not settled.
        match effect {
            Effect::Damage { .. } if damaged => {
                return Err(format!(
                    "effects[{index}] repeats damage, which is unsupported for Deathrite programs"
                ));
            }
            Effect::Damage {
                amount: Quantity::Fixed(_),
                ..
            } => damaged = true,
            Effect::Damage { .. } => {
                return Err(format!(
                    "effects[{index}] computes its amount, which is unsupported for Deathrite programs"
                ));
            }
            Effect::Draw { count, .. } if damaged => {
                drawn_after_damage = drawn_after_damage.saturating_add(*count);
            }
            Effect::DrawCard { count } if damaged => {
                drawn_after_damage = drawn_after_damage.saturating_add(*count);
            }
            _ => {}
        }
        if drawn_after_damage > 1 {
            return Err(format!(
                "effects[{index}] draws several cards after damage, which is unsupported for Deathrite programs"
            ));
        }
        if !matches!(
            effect,
            Effect::BindUnitSet { .. }
                | Effect::ChooseUnit(_)
                | Effect::ChooseCard { .. }
                | Effect::Special {
                    what: crate::ability::Special::LookNextFive
                        | crate::ability::Special::LookedToBottomShuffled,
                }
                | Effect::BringInCard { .. }
                | Effect::MoveCard { .. }
                | Effect::Damage { .. }
                | Effect::Draw { .. }
                | Effect::DrawCard { .. }
                | Effect::Heal { .. }
                | Effect::LoseLife { .. }
                | Effect::Mill { .. }
                | Effect::SummonToken {
                    destination: TokenDestination::Source
                        | TokenDestination::EachAdjacentToSource
                        | TokenDestination::EachBorderingSource,
                    ..
                }
                | Effect::Untap { .. }
                | Effect::GiveWard { .. }
                | Effect::WardSourceSite {}
                | Effect::Strike {
                    striker: crate::ability::Striker::Source,
                    die: None,
                    ..
                }
        ) {
            return Err(format!(
                "effects[{index}] is unsupported for Deathrite programs"
            ));
        }
    }
    // Tokens can die as they enter. How that wave orders against deaths from other steps of the
    // same program is not settled.
    if program.effects.len() > 1
        && let Some(index) = program
            .effects
            .iter()
            .position(|effect| matches!(effect, Effect::SummonToken { .. }))
    {
        return Err(format!(
            "effects[{index}] shares a Deathrite program with other steps, which is unsupported for tokens"
        ));
    }
    // A draw or damage can end the game partway, and what then happens to the other clauses
    // is not settled.
    let can_end_game = |effect: &Effect| {
        matches!(
            effect,
            Effect::Damage { .. } | Effect::Draw { .. } | Effect::DrawCard { .. }
        )
    };
    if program.effects.len() > 1
        && program
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Strike { .. }))
        && !matches!(
            &*program.effects,
            [Effect::ChooseUnit(_), Effect::Strike { .. }]
        )
    {
        return Err("a Deathrite that strikes does nothing else".to_owned());
    }
    if program.effects.iter().any(can_end_game)
        && let Some(index) = program.effects.iter().position(|effect| {
            matches!(
                effect,
                Effect::Heal { .. } | Effect::LoseLife { .. } | Effect::Mill { .. }
            )
        })
    {
        return Err(format!(
            "effects[{index}] shares a Deathrite program with a draw or damage, which is unsupported"
        ));
    }
    Ok(())
}

/// A form has no cost, no threshold and no ability, and lists what it is.
fn check_form(object: &Map<String, Value>, path: &str) -> Result<(), FactError> {
    reject_unknown(object, FORM_FIELDS, path)?;
    if object.get("manaCost") != Some(&Value::Null) {
        return Err(FactError::new(
            format!("{path}.manaCost"),
            "must be null for the form of a site",
        ));
    }
    if parse_thresholds(object, path)?.canonical() != [0; 4] {
        return Err(FactError::new(
            format!("{path}.thresholds"),
            "must be zero for the form of a site",
        ));
    }
    for field in ["elements", "subtypes"] {
        if !object.contains_key(field) {
            return Err(FactError::new(
                format!("{path}.{field}"),
                "is required for the form of a site",
            ));
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the flat minion schema mirrors one external validation contract"
)]
fn parse_minion(object: &Map<String, Value>, path: &str) -> Result<MinionFacts, FactError> {
    reject_unknown(object, MINION_FIELDS, path)?;
    let form = true_only(object, "form", path)?;
    if form {
        check_form(object, path)?;
    }
    let elements = object
        .contains_key("elements")
        .then(|| parse_elements(object, path))
        .transpose()?;
    let subtypes = parse_subtypes(object, path)?;
    let demon = subtype_predicate(object, subtypes.as_deref(), "demon", "Demon", path)?;
    let mortal = subtype_predicate(object, subtypes.as_deref(), "mortal", "Mortal", path)?;
    let undead = subtype_predicate(object, subtypes.as_deref(), "undead", "Undead", path)?;
    let static_program = if object.contains_key("staticProgram") {
        // One representation per card: the legacy continuous power facts lower into the
        // same effects, so a card that authors a program must author all of them there.
        if [
            "otherControlledMortalsPowerBonus",
            "otherNearbyAlliesPowerBonus",
        ]
        .iter()
        .any(|field| object.contains_key(*field))
        {
            return Err(FactError::new(
                format!("{path}.staticProgram"),
                "cannot be mixed with legacy continuous power effects",
            ));
        }
        parse_static_program(object, crate::ability::StaticHost::Minion, path)?
    } else {
        None
    };
    let genesis_program = if let Some(value) = object.get("genesisProgram") {
        if object
            .keys()
            .any(|field| field.starts_with("genesis") && field != "genesisProgram")
        {
            return Err(FactError::new(
                format!("{path}.genesisProgram"),
                "cannot be mixed with legacy Genesis effects",
            ));
        }
        let program: crate::ability::AbilityProgram = serde_json::from_value(value.clone())
            .map_err(|error| FactError::new(format!("{path}.genesisProgram"), error.to_string()))?;
        program
            .validate()
            .map_err(|error| FactError::new(format!("{path}.genesisProgram"), error))?;
        program
            .admit(crate::ability::EntryContext::Genesis)
            .map_err(|error| FactError::new(format!("{path}.genesisProgram"), error))?;
        Some(std::sync::Arc::new(program))
    } else {
        None
    };
    let at_end_of_controller_turn_program = parse_turn_program(
        object,
        path,
        "atEndOfControllerTurnProgram",
        "end-of-turn",
        crate::ability::EntryContext::TurnEnd,
        |field| LEGACY_END_OF_TURN_FIELDS.contains(&field),
    )?;
    let at_start_of_controller_turn_program = parse_turn_program(
        object,
        path,
        "atStartOfControllerTurnProgram",
        "start-of-turn",
        crate::ability::EntryContext::TurnStart,
        |field| field.starts_with("atStartOf") && field != "atStartOfControllerTurnProgram",
    )?;
    let after_surviving_damage_program = parse_turn_program(
        object,
        path,
        "afterSurvivingDamageProgram",
        "after-surviving-damage",
        crate::ability::EntryContext::SurvivedDamage,
        |_| false,
    )?;
    if let Some(program) = &after_surviving_damage_program {
        program.validate_after_surviving_damage().map_err(|error| {
            FactError::new(format!("{path}.afterSurvivingDamageProgram"), error)
        })?;
    }
    let airborne = optional_bool(object, "airborne", path)?;
    let alternative_summon_payment = parse_alternative_summon_payment(object, path)?;
    let at_end_of_controller_turn_controller_gains_life = optional_bounded_integer(
        object,
        "atEndOfControllerTurnControllerGainsLife",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_end_of_controller_turn_controller_loses_life = optional_bounded_integer(
        object,
        "atEndOfControllerTurnControllerLosesLife",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_end_of_controller_turn_damage_each_other_unit_here = optional_bounded_integer(
        object,
        "atEndOfControllerTurnDamageEachOtherUnitHere",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    if [
        at_end_of_controller_turn_controller_gains_life,
        at_end_of_controller_turn_controller_loses_life,
        at_end_of_controller_turn_damage_each_other_unit_here,
    ]
    .into_iter()
    .flatten()
    .count()
        > 1
    {
        // One printed ability resolves as one trigger; separate ones are ordered separately.
        return Err(FactError::new(
            path,
            "end-of-turn life and damage facts cannot be combined: write one ability as \
             atEndOfControllerTurnProgram",
        ));
    }
    let at_start_of_controller_turn_controller_gains_life = optional_bounded_integer(
        object,
        "atStartOfControllerTurnControllerGainsLife",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_controller_gains_mana = optional_bounded_integer(
        object,
        "atStartOfControllerTurnControllerGainsMana",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_controller_loses_life = optional_bounded_integer(
        object,
        "atStartOfControllerTurnControllerLosesLife",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_damage_each_other_unit_here = optional_bounded_integer(
        object,
        "atStartOfControllerTurnDamageEachOtherUnitHere",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_draw_sites = optional_bounded_integer(
        object,
        "atStartOfControllerTurnDrawSites",
        1,
        MAX_DECK_CARDS,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_draw_spells = optional_bounded_integer(
        object,
        "atStartOfControllerTurnDrawSpells",
        1,
        MAX_DECK_CARDS,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_mill_sites = optional_bounded_integer(
        object,
        "atStartOfControllerTurnMillSites",
        1,
        MAX_DECK_CARDS,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_mill_spells = optional_bounded_integer(
        object,
        "atStartOfControllerTurnMillSpells",
        1,
        MAX_DECK_CARDS,
        path,
    )?
    .map(compact_u8);
    let at_start_of_controller_turn_lure_nearby_enemy_minion =
        true_only(object, "atStartOfControllerTurnLureNearbyEnemyMinion", path)?;
    let at_start_of_controller_turn_teleport_to_random_site_or_void = true_only(
        object,
        "atStartOfControllerTurnTeleportToRandomSiteOrVoid",
        path,
    )?;
    let burrowing = optional_bool(object, "burrowing", path)?;
    let joined_edges = JoinedEdges {
        top_bottom: optional_bool(object, "connectsTopBottom", path)?,
        sides: optional_bool(object, "connectsSides", path)?,
    };
    if joined_edges.sides && object.contains_key("occupiesSquareArea") {
        return Err(FactError::new(
            format!("{path}.connectsSides"),
            "is not supported for a minion that occupies several squares",
        ));
    }
    let projectiles_join_top_bottom = true_only(object, "projectilesConnectTopBottom", path)?;
    let damage_prevention = parse_damage_prevention(object, path)?;
    let end_turn_stealth = parse_end_turn_stealth(object, path)?;
    let gains_power_ranged_and_spellcaster_atop_tower =
        fixed_integer(object, "gainsPowerRangedAndSpellcasterAtopTower", 2, path)?;
    let genesis_damage_each_other_unit_here =
        fixed_integer(object, "genesisDamageEachOtherUnitHere", 1, path)?;
    let genesis_disable_self_until_damaged =
        true_only(object, "genesisDisableSelfUntilDamaged", path)?;
    let genesis_draw_site = optional_bool(object, "genesisDrawSite", path)?;
    let genesis_draw_spells =
        optional_bounded_integer(object, "genesisDrawSpells", 1, MAX_DECK_CARDS, path)?
            .map(compact_u8);
    let genesis_each_player_controlled_by_previous_player_next_turn = true_only(
        object,
        "genesisEachPlayerControlledByPreviousPlayerNextTurn",
        path,
    )?;
    let genesis_gain_control_of_tapped_minions_here_until_this_leaves = true_only(
        object,
        "genesisGainControlOfTappedMinionsHereUntilThisLeaves",
        path,
    )?;
    let genesis_heal_controller = fixed_integer(object, "genesisHealController", 2, path)?;
    let genesis_lose_controller_life = fixed_integer(object, "genesisLoseControllerLife", 2, path)?;
    let genesis_may_damage_target_adjacent_unit =
        fixed_integer(object, "genesisMayDamageTargetAdjacentUnit", 2, path)?;
    let genesis_strike_each_enemy_here = true_only(object, "genesisStrikeEachEnemyHere", path)?;
    let genesis_untap_adjacent_allies = true_only(object, "genesisUntapAdjacentAllies", path)?;
    let may_ranged_strike_once_during_basic_movement =
        true_only(object, "mayRangedStrikeOnceDuringBasicMovement", path)?;
    let may_step_after_ranged_strike = true_only(object, "mayStepAfterRangedStrike", path)?;
    let movement_restriction = parse_movement_restriction(object, path)?;
    let occupies_square_area_two = fixed_integer(object, "occupiesSquareArea", 2, path)?;
    let occupies_outer_squares = true_only(object, "occupiesOuterSquares", path)?;
    if occupies_outer_squares
        && let Some(field) = object.iter().find_map(|(field, value)| {
            (!OUTER_SQUARES_FIELDS.contains(&field.as_str()) && *value != Value::Bool(false))
                .then_some(field)
        })
    {
        // Nothing can change it, so what another ability would do there is unsettled.
        return Err(FactError::new(
            format!("{path}.occupiesOuterSquares"),
            format!("cannot be combined with {field}"),
        ));
    }
    if occupies_square_area_two
        && static_program
            .as_ref()
            .is_some_and(|program| program.counts_connected_sites())
    {
        // Its cells could touch two bodies of water or of land, and no rule says which one counts.
        return Err(FactError::new(
            format!("{path}.staticProgram"),
            "connected sites need a source that occupies one site",
        ));
    }
    let ordinary = true_only(object, "ordinary", path)?;
    let ranged = optional_bool(object, "ranged", path)?;
    let shoots_drag_projectile = optional_bool(object, "shootsDragProjectile", path)?;
    let site_provides_no_threshold = true_only(object, "siteProvidesNoThreshold", path)?;
    let spellcaster = optional_bool(object, "spellcaster", path)?;
    let spellcaster_elements = object
        .contains_key("spellcasterElements")
        .then(|| parse_element_set(object, "spellcasterElements", path))
        .transpose()?;
    if spellcaster_elements == Some(ElementSet::empty()) {
        return Err(FactError::new(
            format!("{path}.spellcasterElements"),
            "must not be empty",
        ));
    }
    if spellcaster_elements.is_some() && !spellcaster {
        return Err(FactError::new(
            format!("{path}.spellcasterElements"),
            "requires spellcaster: true",
        ));
    }
    let stealth = optional_bool(object, "stealth", path)?;
    let submerge = optional_bool(object, "submerge", path)?;
    let required_cast_region = parse_required_cast_region(object, path, burrowing, submerge)?;
    let summon_to_any_site = optional_bool(object, "summonToAnySite", path)?;
    let must_attack_a_unit_if_able = true_only(object, "mustAttackAUnitIfAble", path)?;
    let cannot_be_targeted_by_magic = optional_bool(object, "cannotBeTargetedByMagic", path)?;
    let must_be_cast_away_from_allies = optional_bool(object, "mustBeCastAwayFromAllies", path)?;
    if must_be_cast_away_from_allies
        && ["burrowing", "submerge", "voidwalk", "occupiesSquareArea"]
            .iter()
            .any(|field| object.contains_key(*field))
    {
        return Err(FactError::new(
            format!("{path}.mustBeCastAwayFromAllies"),
            "is supported only for a one-square minion of the surface",
        ));
    }
    let must_be_cast_to_outer_column = optional_bool(object, "mustBeCastToOuterColumn", path)?;
    let must_be_cast_to_water_site = optional_bool(object, "mustBeCastToWaterSite", path)?;
    let tap_to_shoot_projectile_damage = optional_bounded_integer(
        object,
        "tapToShootProjectileDamage",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let token = true_only(object, "token", path)?;
    let enters_carrying = parse_reference_list(object, "entersCarrying", path, 32)?;
    if static_program
        .as_ref()
        .is_some_and(|program| program.modifies_power())
        && object.contains_key("disabledUnlessAdjacentAlliedSpellcaster")
        && !spellcaster
        && (burrowing
            || submerge
            || !enters_carrying.is_empty()
            || gains_power_ranged_and_spellcaster_atop_tower)
    {
        // The region it enters, the Tower it lands on and what it carries each decide whether it
        // enters disabled, and the forecast of its entry power knows none of them. Every power
        // effect is refused, also one that could not reach the minion itself.
        return Err(FactError::new(
            format!("{path}.staticProgram"),
            "a minion that needs a Spellcaster and changes power must have one way to enter",
        ));
    }
    let voidwalk = optional_bool(object, "voidwalk", path)?;
    let landbound = optional_bool(object, "landbound", path)?;
    let outerbound = optional_bool(object, "outerbound", path)?;
    let untaps_at_first_damage_each_turn = true_only(object, "untapsAtFirstDamageEachTurn", path)?;
    let is_bear = true_only(object, "isBear", path)?;
    let name_words = parse_name_words(object, path)?;
    let may_carry = object
        .get("mayCarry")
        .map(|value| {
            serde_json::from_value::<UnitCarrying>(value.clone())
                .ok()
                .filter(|_| value.is_object())
                .ok_or_else(|| FactError::new(format!("{path}.mayCarry"), "is not understood"))
        })
        .transpose()?;
    let cast_place = object
        .get("castPlace")
        .map(|value| {
            serde_json::from_value::<CastPlace>(value.clone())
                .map_err(|_| FactError::new(format!("{path}.castPlace"), "is not a known place"))
        })
        .transpose()?;
    if cast_place.is_some()
        && ["voidwalk", "occupiesSquareArea", "occupiesOuterSquares"]
            .iter()
            .any(|field| object.contains_key(*field))
    {
        return Err(FactError::new(
            format!("{path}.castPlace"),
            "is supported only for a one-square minion without Voidwalk",
        ));
    }
    let also_artifact = true_only(object, "alsoArtifact", path)?;
    let cannot_be_disabled = true_only(object, "cannotBeDisabled", path)?;
    let nearby_allies_unaffected_by_sites =
        true_only(object, "nearbyAlliesUnaffectedBySites", path)?;
    let cannot_be_forcibly_moved = true_only(object, "cannotBeForciblyMoved", path)?;
    // One memory of the turn's first damage, and no order between two answers to it.
    if untaps_at_first_damage_each_turn
        && (after_surviving_damage_program.is_some()
            || object.get("staticProgram").is_some_and(|program| {
                program["effects"].as_array().is_some_and(|effects| {
                    effects
                        .iter()
                        .any(|effect| effect["op"] == "prevent-damage")
                })
            }))
    {
        return Err(FactError::new(
            format!("{path}.untapsAtFirstDamageEachTurn"),
            "cannot be combined with another answer to damage",
        ));
    }
    let waterbound = optional_bool(object, "waterbound", path)?;
    if static_program
        .as_ref()
        .is_some_and(|program| program.floods_own_site())
        && (burrowing
            || occupies_square_area_two
            || landbound
            || waterbound
            || object.contains_key("disabledUnlessAdjacentAlliedSpellcaster"))
    {
        // Which of several sites it floods is unsettled, and so is terrain that would decide
        // whether its own source has abilities.
        return Err(FactError::new(
            format!("{path}.staticProgram"),
            "a flood needs a source that occupies one site, cannot burrow, and does not depend on where it is",
        ));
    }
    if site_provides_no_threshold
        && (landbound
            || waterbound
            || object.contains_key("disabledUnlessAdjacentAlliedSpellcaster"))
    {
        // The site's affinity would decide whether the minion has the ability that removes it.
        return Err(FactError::new(
            format!("{path}.siteProvidesNoThreshold"),
            "needs a minion whose abilities do not depend on where it is",
        ));
    }
    if outerbound && (landbound || waterbound) {
        return Err(FactError::new(
            path,
            "Outerbound with Landbound or Waterbound is unsupported",
        ));
    }
    if landbound && waterbound {
        return Err(FactError::new(
            path,
            "Landbound with Waterbound is unsupported",
        ));
    }

    let ranged_steps = optional_bounded_integer(object, "rangedSteps", 2, 5, path)?
        .map(|steps| u8::try_from(steps).expect("bounded"));
    if ranged_steps.is_some() && !ranged {
        return Err(FactError::new(
            format!("{path}.rangedSteps"),
            "requires ranged",
        ));
    }
    if may_ranged_strike_once_during_basic_movement && !ranged {
        return Err(FactError::new(
            format!("{path}.mayRangedStrikeOnceDuringBasicMovement"),
            "requires ranged",
        ));
    }
    if at_start_of_controller_turn_teleport_to_random_site_or_void && !voidwalk {
        return Err(FactError::new(
            format!("{path}.atStartOfControllerTurnTeleportToRandomSiteOrVoid"),
            "requires voidwalk",
        ));
    }
    let deathrite_damage_each_unit_here = optional_bounded_integer(
        object,
        "deathriteDamageEachUnitHere",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    let discard_spell_to_damage_random_other_unit_here = optional_bounded_integer(
        object,
        "discardSpellToDamageRandomOtherUnitHere",
        1,
        MAX_COMBAT_STAT,
        path,
    )?
    .map(compact_u8);
    Ok(MinionFacts {
        moment: parse_moment(object, crate::ability::StaticHost::Minion, path)?,
        lent: parse_lent(object, crate::ability::StaticHost::Minion, path)?,
        rarity: parse_listed_rarity(object, path)?,
        form,
        disabled_unless_adjacent_allied_spellcaster: true_only(
            object,
            "disabledUnlessAdjacentAlliedSpellcaster",
            path,
        )?,
        airborne,
        alternative_summon_payment,
        at_end_of_controller_turn_controller_gains_life,
        at_end_of_controller_turn_controller_loses_life,
        at_end_of_controller_turn_damage_each_other_unit_here,
        at_end_of_controller_turn_program,
        after_surviving_damage_program,
        at_start_of_controller_turn_program,
        at_enters_place: parse_enters_place(object, path)?,
        at_start_of_controller_turn_controller_gains_life,
        at_start_of_controller_turn_controller_gains_mana,
        at_start_of_controller_turn_controller_loses_life,
        at_start_of_controller_turn_damage_each_other_unit_here,
        at_start_of_controller_turn_draw_sites,
        at_start_of_controller_turn_draw_spells,
        at_start_of_controller_turn_mill_sites,
        at_start_of_controller_turn_mill_spells,
        at_start_of_controller_turn_lure_nearby_enemy_minion,
        at_start_of_controller_turn_teleport_to_random_site_or_void,
        attack: compact_u8(required_nonnegative_integer(
            object,
            "attack",
            MAX_COMBAT_STAT,
            path,
        )?),
        burrowing,
        cannot_attack_sites: optional_bool(object, "cannotAttackSites", path)?,
        cannot_defend: optional_bool(object, "cannotDefend", path)?,
        cannot_defend_or_intercept: optional_bool(object, "cannotDefendOrIntercept", path)?,
        charge: optional_bool(object, "charge", path)?,
        joined_edges,
        projectiles_join_top_bottom,
        damage_prevention,
        nearby_damage_prevention: parse_nearby_damage_prevention(object, path)?,
        deathrite_damage_each_unit_here,
        deathrite_draw_site: optional_bool(object, "deathriteDrawSite", path)?,
        deathrite_draw_spells: optional_bool(object, "deathriteDrawSpells", path)?,
        deathrite_heal: optional_bounded_integer(
            object,
            "deathriteHeal",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(compact_u8),
        deathrite_lose_life_per_nearby_site_controlled: fixed_integer(
            object,
            "deathriteLoseLifePerNearbySiteControlled",
            1,
            path,
        )?,
        deathrite_mill_sites: optional_bool(object, "deathriteMillSites", path)?,
        deathrite_mill_spells: optional_bool(object, "deathriteMillSpells", path)?,
        activated_program: parse_activated_program(object, path)?,
        deathrite_program: parse_deathrite_program(object, path)?,
        defense: compact_u8(required_nonnegative_integer(
            object,
            "defense",
            MAX_COMBAT_STAT,
            path,
        )?),
        enters_carrying,
        demon,
        elements,
        dies_at_end_of_controller_turn: true_only(object, "diesAtEndOfControllerTurn", path)?,
        does_not_untap_during_controllers_start_phase: true_only(
            object,
            "doesNotUntapDuringControllersStartPhase",
            path,
        )?,
        enemies_must_attack_this_if_able: true_only(object, "enemiesMustAttackThisIfAble", path)?,
        discard_spell_to_damage_random_other_unit_here,
        end_turn_stealth,
        gains_power_ranged_and_spellcaster_atop_tower,
        genesis_damage_each_other_unit_here,
        genesis_disable_self_until_damaged,
        genesis_draw_site,
        genesis_draw_spells,
        genesis_program,
        genesis_each_player_controlled_by_previous_player_next_turn,
        genesis_gain_control_of_tapped_minions_here_until_this_leaves,
        genesis_heal_controller,
        genesis_lose_controller_life,
        genesis_may_damage_target_adjacent_unit,
        genesis_strike_each_enemy_here,
        genesis_untap_adjacent_allies,
        immobile: optional_bool(object, "immobile", path)?,
        lance_count: optional_bounded_integer(object, "lanceCount", 1, 3, path)?.map(compact_u8),
        landbound,
        outerbound,
        at_leaves_site_damage_each_unit_there: optional_bounded_integer(
            object,
            "atLeavesSiteDamageEachUnitThere",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(compact_u8),
        untaps_at_first_damage_each_turn,
        also_artifact,
        is_bear,
        cast_place,
        cast_from_cemetery: true_only(object, "castFromCemetery", path)?,
        may_carry,
        steals_artifacts_costing: optional_bounded_integer(
            object,
            "picksUpCarriedArtifactsCosting",
            1,
            MAX_COMBAT_STAT,
            path,
        )?
        .map(compact_u8),
        name_words,
        cannot_be_disabled,
        nearby_allies_unaffected_by_sites,
        cannot_be_forcibly_moved,
        cannot_be_immobilized: true_only(object, "cannotBeImmobilized", path)?,
        lethal: optional_bool(object, "lethal", path)?,
        heals_controller_for_strike_damage: optional_bool(
            object,
            "healsControllerForStrikeDamage",
            path,
        )?,
        mana_cost: match object.get("manaCost") {
            Some(Value::Null) if token || form => None,
            _ => Some(required_nonnegative_integer(
                object,
                "manaCost",
                MAX_SAFE_INTEGER,
                path,
            )?),
        },
        may_ranged_strike_once_during_basic_movement,
        may_step_after_ranged_strike,
        mortal,
        movement_bonus: optional_bounded_integer(object, "movementBonus", 1, 3, path)?
            .map(compact_u8),
        movement_restriction,
        must_attack_a_unit_if_able,
        must_be_cast_to_outer_column,
        must_be_cast_away_from_allies,
        cannot_be_targeted_by_magic,
        must_be_cast_to_water_site,
        nearby_avatars_may_discard_card_to_gain_control_of_this: true_only(
            object,
            "nearbyAvatarsMayDiscardCardToGainControlOfThis",
            path,
        )?,
        nearby_enemies_permanently_lose_stealth: true_only(
            object,
            "nearbyEnemiesPermanentlyLoseStealth",
            path,
        )?,
        occupies_outer_squares,
        occupies_square_area_two,
        ordinary,
        other_controlled_mortals_power_bonus: fixed_integer(
            object,
            "otherControlledMortalsPowerBonus",
            1,
            path,
        )?,
        other_nearby_allies_power_bonus: fixed_integer(
            object,
            "otherNearbyAlliesPowerBonus",
            1,
            path,
        )?,
        turns_from_hand: parse_turns_from_hand(object, path)?,
        disables_resting_minions_ahead: true_only(
            object,
            "disablesRestingMinionsHereAndAhead",
            path,
        )?,
        excess_attack_damage_hits_site: true_only(object, "excessAttackDamageHitsSite", path)?,
        collection_mark: true_only(object, "collectionMark", path)?,
        seals_realm_edges: true_only(object, "sealsRealmEdges", path)?,
        static_program,
        provides: parse_provides(object, path)?,
        ranged,
        ranged_steps,
        required_cast_region,
        shoots_drag_projectile,
        site_provides_no_threshold,
        spellcaster,
        spellcaster_elements,
        stealth,
        strikes_first_while_attacking: optional_bool(object, "strikesFirstWhileAttacking", path)?,
        strikes_first_while_defending: optional_bool(object, "strikesFirstWhileDefending", path)?,
        submerge,
        subtypes,
        summon_to_any_site,
        tap_for_mana: optional_bounded_integer(object, "tapForMana", 1, MAX_COMBAT_STAT, path)?
            .map(compact_u8),
        tap_to_damage_each_unit_at_adjacent_location: fixed_integer(
            object,
            "tapToDamageEachUnitAtAdjacentLocation",
            2,
            path,
        )?,
        tap_to_shoot_projectile_damage,
        thresholds: parse_thresholds(object, path)?,
        token,
        undead,
        untaps_at_end_of_controller_turn: true_only(object, "untapsAtEndOfControllerTurn", path)?,
        voidwalk,
        waterbound,
    })
}
