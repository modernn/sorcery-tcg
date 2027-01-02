import { canonicalJson, type JsonValue } from '../authority/canonical-json.ts';
import { identityHash } from '../authority/hash.ts';
import {
  deepFreeze,
  type EngineActionRequest,
  type EngineAttempt,
  type EngineLegalAction,
  type EngineRandomDraw,
  type EngineReceipt,
  type EngineRejection,
  type EngineSeat,
  type StateHash,
} from './contract.ts';
import {
  createRustGameSession,
  rustLegalGameActions,
  rustObserveGame,
  rustReplayGame,
  rustStepGame,
  rustVerifyGameReplay,
} from './rust-legality-sync.ts';

const MAX_COLLECTION_CARDS = 10;
const MAX_DECK_CARDS = 200;
const MAX_COMBAT_STAT = 100;
const DAMAGE_PREVENTION_SOURCES = [
  'ranged-strikes',
  'magic',
  'earth-magic',
  'fire-magic',
  'water-magic',
  'air-magic',
] as const;
type DamagePreventionSource = typeof DAMAGE_PREVENTION_SOURCES[number];
type NearbyDamagePrevention = Readonly<{
  alliedOnly?: true;
  recipientSubtype?: string;
  takesLessDamage?: number;
  preventsDamageFrom?: DamagePreventionSource;
  preventsDamageFromUnitsWithPowerAtLeast?: number;
}>;

export type GameSeat = EngineSeat;
export type DeckZone = 'atlas' | 'spellbook';
export type RealmCell = `${'A' | 'B' | 'C' | 'D' | 'E'}${1 | 2 | 3 | 4}`;
export type GameElement = 'air' | 'earth' | 'fire' | 'water';
export type GameThresholds = Readonly<Record<GameElement, number>>;
/** The one entry ability an Aura can have so far. */
export type AuraEntersPlaceAbility = Readonly<{
  limit: 'every-time';
  place: 'affected-water-site';
  program: Readonly<{
    effects: readonly [
      Readonly<{ op: 'submerge'; recipients: 'entered' }>,
      Readonly<{ op: 'return-source-to-hand' }>,
    ];
  }>;
  who: 'minion';
}>;
const AURA_ENTERS_PLACE: AuraEntersPlaceAbility = {
  limit: 'every-time',
  place: 'affected-water-site',
  program: { effects: [{ op: 'submerge', recipients: 'entered' }, { op: 'return-source-to-hand' }] },
  who: 'minion',
};
/** While burrowed it may come up where an enemy enters a site of its controller near it. */
const AMBUSH = {
  limit: 'every-time',
  place: 'own-site-nearby',
  program: { effects: [{ op: 'may', then: 1 }, { op: 'emerge' }] },
  who: 'enemy',
} as const;
export type GameRegion = 'surface' | 'underground' | 'underwater' | 'void';
export type TwoByTwoArea = readonly [RealmCell, RealmCell, RealmCell, RealmCell];

/** `adjacent-sites`, `bordering-sites`, `source-site` and `source-rivers` (joined `isRiver` sites) reach every level, and are only for a site. */
type EffectProgramRelation = 'anywhere' | 'nearby' | 'adjacent' | 'here'
  | 'adjacent-sites' | 'bordering-sites' | 'source-site' | 'source-rivers' | Readonly<{ measured: number }>;
type EffectProgramUnitSelection = Readonly<{
  kind: 'unit';
  /** Only one player's units, seen from the source's controller. */
  controller?: 'enemy' | 'allied';
  /** Only a minion that is disabled now. */
  disabled?: true;
  /** Also a minion that is Immobile now; goes with `disabled`. */
  orImmobile?: true;
  /** Only minions with this printed subtype; `Evil` is any Demon, Monster or Undead. */
  subtype?: string | null;
  /** Leaves the source itself out, for "another" unit; needs a source in the realm. */
  excludeSource?: boolean;
  /** Only for a minion target of a minion's own ability. */
  power?: 'less-than-source';
  /** `source-body-of-water` is only for a site's Genesis: any region of the water it is in. */
  relation: EffectProgramRelation | 'source-body-of-water';
  unitKind?: 'avatar' | 'minion' | null;
}>;
type EffectProgramLocationSelection = Readonly<{
  kind: 'location';
  relation: EffectProgramRelation;
  orNear?: Readonly<{ kind: 'minion'; controller: 'allied'; subtype: string }>;
}>;
/** A site, Rubble included; a `location` query then finds the units atop it. */
type EffectProgramSiteSelection = Readonly<{
  kind: 'site';
  relation: EffectProgramRelation;
  /** Only sites that are water now, flooded ones included; Magic only. */
  terrain?: 'water' | null;
}>;
/** A carried artifact is a target of its own. Only `submerge` and `destroy-cards` can act on such a target. */
type SpecialOperation = 'opponent-discards-random' | 'near-avatars-discard-random' | 'steal-random-spell'
  | 'destroy-random-artifact' | 'destroy-everything' | 'destroy-noble' | 'destroy-below' | 'destroy-arms-near'
  | 'banish-site' | 'shuffle-in-card' | 'hold-card' | 'raise-both' | 'sacrifice-card' | 'sacrifice-card-or-skip'
  | 'push-all' | 'slide-column' | 'recall-chosen' | 'haul-target' | 'face-forward' | 'advance'
  | 'burrow-source' | 'hold-site' | 'swap-held-site'
  | 'sacrifice-card-then-done' | 'done' | 'done-if-chosen' | 'done-unless-chosen' | 'done-unless-three-dead'
  | 'draw-per-void-minion' | 'draw-per-unique-ally' | 'draw-per-rarity' | 'draw-per-undead-or-instrument'
  | 'each-draws-per-faerie' | 'lose-per-evil' | 'fill-life' | 'halve-most-life' | 'shuffle-spellbook'
  | 'reveal-opponent-hand' | 'reveal-top-spell' | 'look-top-seven' | 'take-looked' | 'looked-to-bottom'
  | 'trade-held-card' | 'pay-one' | 'hold-unit' | 'fight-held' | 'ward-chosen-site' | 'transform-chosen-site'
  | 'life-pays-next-spell' | 'host-next-dragon' | 'gain-one-mana' | 'draw-shown-for-pain' | 'throw-lender'
  | 'roll-for-spells' | 'destroy-chosen-card' | 'banish-chosen-artifact' | 'shot-ahead' | 'haul-hit'
  | 'sacrifice-all-for-power' | 'discard-both' | 'ask-again' | 'random-boon' | 'witching-hour' | 'take-warded-near'
  | 'sacrifice-self' | 'set-off-genesis' | 'untap-source' | 'double-next-strike' | 'look-next-five' | 'looked-to-bottom-shuffled';
type EffectProgramCardSelection = Readonly<{
  kind: 'minion-or-artifact';
  /** Limits the minions, but no artifact, to those that are disabled now. */
  disabled?: true;
  relation: EffectProgramRelation;
}>;
type EffectProgramSelection =
  | EffectProgramUnitSelection
  | EffectProgramLocationSelection
  | EffectProgramSiteSelection
  | EffectProgramCardSelection;
/** Minions and artifacts together; artifacts are not units. */
type EffectProgramCards = 'target' | Readonly<{
  /** `source-site` is only for an end-of-turn program. */
  query: Readonly<{ area: 'realm' | 'location' | 'source-site'; kind: 'minion-or-artifact' | 'minion' }>;
}>;
type EffectProgramDestroyedCards = 'target' | Readonly<{
  query: Readonly<{ area: 'near-source'; kind: 'artifact-or-disabled-minion' }>;
}>;
type EffectProgramUnitArea = 'source' | 'location' | 'chosen-site' | 'source-body-of-water'
  /** `above-source`: right above a source under a site, only for continuous effects. */
  | 'sites-near-source' | 'above-source' | 'others-near-chosen' | 'impact' | Readonly<{
  realm: Readonly<{ region?: GameRegion | null }>;
}>;
type EffectProgramUnitCohort = Readonly<{
  area: EffectProgramUnitArea;
  kind?: 'avatar' | 'minion' | null;
  controller?: 'any' | 'allied' | 'enemy';
  excludeSource?: boolean;
  excludeCaster?: boolean;
  relation?: EffectProgramRelation | null;
  subtype?: string | null;
  orSubtype?: string | null;
  withoutKeyword?: 'submerge' | null;
  /** Only minions that are disabled now. */
  disabled?: true;
}>;
type EffectProgramSiteQuery = Readonly<{
  area: 'realm' | 'near-controller-avatar' | 'near-source';
  adjacentTo?: 'water';
  controller: 'any' | 'allied' | 'enemy';
}>;
type EffectProgramQuantity = number
  | Readonly<{ count: EffectProgramUnitCohort; sites?: never }>
  | Readonly<{ count?: never; sites: EffectProgramSiteQuery }>
  | EffectProgramBanishedQuantity;
type EffectProgramBanishedQuantity = Readonly<{
  banishedThreshold: GameElement;
  count?: never;
  sites?: never;
}>;
type EffectProgramRecipients = 'target' | 'chosen' | 'bearer'
  | Readonly<{ query: EffectProgramUnitCohort }>
  | Readonly<{ bound: number }>;
type EffectDuration = 'this-turn' | 'until-your-next-turn';
const STATIC_ACTS = ['strike-back', 'be-attacked', 'be-defended', 'targets-be-defended', 'defend-alone', 'untap',
  'be-hit-by-projectiles', 'submerge-or-surface', 'leave', 'be-targeted-by-magic', 'be-damaged-by-magic'] as const;
type StaticAct = (typeof STATIC_ACTS)[number];
/** `bearer` is whoever carries the source, an artifact. */
type StaticRecipients = 'self' | 'bearer' | EffectProgramUnitCohort;
/** Continuous rules that only a card or two have. */
type StaticSpecial = 'kill-below-near'
  | 'hold-near-allies'
  | 'unchangeable'
  | 'shun-ordinary'
  | 'cast-all-but-fire'
  | 'cast-all-but-ordinary'
  | 'trap-avatars'
  | 'first-knight-cheaper'
  | 'lethal-to-evil'
  | 'allies-break-sites'
  | 'evil-costs-life'
  | 'gaze-beside'
  | 'enduring'
  | 'dies-for-bearer'
  | 'barricade'
  | 'undefended-first-attack'
  | 'stop-projectiles'
  | 'bar-summons-ahead'
  | 'bar-void-exit'
  | 'fix-own-site'
  | 'spare-near-sites'
  | 'stop-enemy-projectiles'
  | 'bar-allies'
  | 'keep-near-allies-dry';
type StaticEffect = Readonly<{ op: 'special'; what: StaticSpecial }> | Readonly<{
  amount: number;
  op: 'mod-power';
  per?: Readonly<{ bodyOfWater: 'source' }>
    | Readonly<{ connectedLand: 'source' }>
    | Readonly<{ sourceSites: Readonly<{ element?: GameElement; relation: 'adjacent' | 'nearby' }> }>
    | Readonly<{ wards: 'realm' }>
    | Readonly<{ voids: 'source-row' }>
    | Readonly<{ count: EffectProgramUnitCohort }>
    | Readonly<{ sites: EffectProgramSiteQuery }>
    | Readonly<{ cemetery: Readonly<{ cardId?: string; subtype?: string }> }>;
  recipients: StaticRecipients;
}> | Readonly<{
  keyword: 'airborne' | 'charge' | 'lethal' | 'burrowing' | 'submerge' | 'voidwalk' | 'spellcaster';
  op: 'grant-keyword';
  recipients: StaticRecipients;
  /** Burrowing only: a minion may already be summoned underground there. */
  whileSummoned?: true;
}> | Readonly<{
  op: 'no-power';
  recipients: StaticRecipients;
}> | Readonly<{
  op: 'grant-ranged';
  recipients: StaticRecipients;
  steps: number;
}> | Readonly<{
  amount: number;
  op: 'mod-movement';
  recipients: StaticRecipients;
}> | Readonly<{
  op: 'gain-control';
  recipients: EffectProgramUnitCohort;
}> | Readonly<{
  from?: Readonly<{ site: Readonly<{ subtype: string }> }>;
  limit?: 'first-each-turn';
  op: 'prevent-damage';
  recipients: 'self';
}> | Readonly<{
  from: Readonly<{ element: GameElement }>;
  op: 'replace-damage';
  recipients: 'self';
  with: Readonly<{ amount: number; duration: 'this-turn'; gain: 'power' }>;
}> | Readonly<{
  act: StaticAct;
  op: 'cannot';
  recipients: StaticRecipients;
}> | Readonly<{
  act: 'be-attacked';
  op: 'sites-cannot';
  sites: 'source' | 'near-source';
}> | Readonly<{
  border: 'into-source' | 'ahead-of-source';
  controller?: 'any' | 'allied' | 'enemy';
  op: 'no-crossing';
}> | Readonly<{
  between: 'water' | 'empty-land' | 'sideways';
  op: 'free-steps';
  recipients: StaticRecipients;
}> | Readonly<{
  edges: 'top-bottom' | 'sides' | 'both';
  op: 'joined-edges';
  recipients: StaticRecipients;
}> | Readonly<{ op: 'linked-to-void' }> | Readonly<{
  elements?: readonly GameElement[];
  mana?: number;
  op: 'provide';
  opponent?: true;
  per?: Readonly<{ count: EffectProgramUnitCohort }>;
}> | Readonly<{
  cards: Readonly<{ kind: 'minion' | 'spell'; rarity?: CardRarity }>;
  less?: number;
  more?: number;
  op: 'change-costs';
  to?: 'source' | 'near-source';
}> | Readonly<{
  /** Both players may; otherwise only the source's controller. */
  anyone?: true;
  cards?: Readonly<{ orNameWords?: readonly string[]; subtype: string }>;
  noThreshold?: true;
  op: 'open-sites';
  sites: 'source';
}> | Readonly<{
  amount: number;
  op: 'lose-power';
  recipients: StaticRecipients;
}> | Readonly<{
  keyword: 'airborne' | 'charge' | 'stealth';
  op: 'lose-keyword';
  recipients: StaticRecipients;
}> | Readonly<{
  mark: 'stealth' | 'ward';
  op: 'strip-mark';
  recipients: StaticRecipients;
  sites?: true;
}> | Readonly<{
  how: 'silenced' | 'disabled';
  op: 'suppress';
  recipients: StaticRecipients;
}> | Readonly<{
  how: 'silenced' | 'disabled';
  op: 'suppress-site';
  sites: 'source' | 'ahead-of-source' | 'others-near-source';
}> | Readonly<{
  op: 'flood';
  site: 'source';
}>;
const POSITION_CONDITIONS = ['enemy-turn', 'lost-life-this-turn', 'ally-died-last-enemy-turn', 'alone-furthest-forward',
  'no-enemy-here', 'no-allied-ward-adjacent', 'bearer-is-minion'] as const;
const CARD_ZONES = ['collection', 'hand', 'own-cemetery', 'any-cemetery', 'opponent-cemetery', 'spellbook', 'atlas',
  'same-cemetery', 'own-dead-this-turn', 'own-realm', 'hand-or-spellbook', 'hand-cemetery-or-spellbook',
  'looked', 'collection-like-held', 'any-realm', 'walls-and-monuments-beside'] as const;
type CardZone = (typeof CARD_ZONES)[number];
/** Cards outside the realm; each field given must hold. */
type CardFilter = Readonly<{
  /** Only minions with Airborne. */
  airborne?: true;
  card?: string;
  /** Only Evil minions. */
  evil?: true;
  kind?: 'artifact' | 'aura' | 'magic' | 'minion' | 'site' | 'spell';
  /** Only minions whose printed cost is at most this. */
  maxCost?: number;
  orNameWords?: readonly string[];
  rarity?: CardRarity;
  subtypes?: readonly string[];
}>;
const CAST_PLACES = ['site-without-enemies', 'under-any-site', 'own-site-with-enemy', 'burrowed'] as const;
type CastPlace = (typeof CAST_PLACES)[number];
type CardRarity = 'ordinary' | 'exceptional' | 'elite' | 'unique';
/** What sets a `whenProgram` off. */
type Moment =
  | Readonly<{ 'minion-dies-nearby': Readonly<{ drowned?: true; enemy?: true }> }>
  | Readonly<{ 'source-damaged': Readonly<Record<string, never>> }>
  | Readonly<{ 'player-draws': Readonly<{ opponent?: true }> }>
  | Readonly<{ 'bearer-casts-magic-on-ally': Readonly<Record<string, never>> }>
  | Readonly<{ 'caster-casts': Readonly<Record<string, never>> }>
  | Readonly<{ 'kills-in-attack': Readonly<Record<string, never>> }>
  | Readonly<{ 'comes-up': Readonly<Record<string, never>> }>
  | Readonly<{ 'first-fight': Readonly<Record<string, never>> }>;
/** An ability that triggers when something happens; the event's place or unit counts as chosen. */
type MomentAbility = Readonly<{ program: EffectProgram; when: Moment }>;
/** An ability units near a card have because of it; they tap to use it. */
type LentAbility = Readonly<{
  program: EffectProgram;
  subtype?: string;
  to: 'allies-at-site' | 'bearer' | 'here' | 'minions-in-area' | 'others-at-site';
}>;
/** Conditions of an `if` that are only yes or no. */
const PLAIN_CONDITIONS: ReadonlySet<string> = new Set([
  'fewer-sites-than-opponent', 'opponent-holds-more-cards', 'source-carries-artifact',
]);
type StaticProgram = Readonly<{
  condition?: 'source-has-ward' | 'source-has-stealth' | 'source-attacking'
    /** Read all the time: its controller's cemetery holds a site or a minion with `isBear`. */
    | 'cemetery-has-site-or-bear'
    | (typeof POSITION_CONDITIONS)[number]
    | Readonly<{ 'any-cemetery-has': string }>
    | Readonly<{ 'own-back-row-away-from': readonly string[] }>;
  effects: readonly StaticEffect[];
}>;
type SummonTokenEffect = Readonly<{
  controller?: 'controller' | 'opponent';
  count: number;
  destination: 'source' | 'chosen' | 'target' | 'location' | 'chosen-location'
    | 'each-adjacent-to-source' | 'each-bordering-source' | 'instead-of-target';
  op: 'summon-token';
  token: string;
}>;
type ConjureTokenEffect = Readonly<{
  count: number;
  destination: 'source' | 'chosen' | 'target' | 'location' | 'chosen-location';
  op: 'conjure-token';
  placement?: 'loose' | 'carried';
  token: string;
}>;
/** When cast, it enters loose underwater at a water site its caster controls; the opponent picks. */
type ArtifactCastEntry = Readonly<{ chosenBy: 'opponent'; region: 'underwater'; site: 'controlled-water' }>;
type EffectProgramModifier =
  | 'airborne' | 'cannot-be-disabled' | 'cannot-be-intercepted' | 'takes-no-damage' | 'charge' | 'first-strike' | 'lethal' | 'next-strike-double'
  | 'movement' | 'power' | 'ranged' | 'silence' | 'spellcaster';
type EffectProgramEffect =
  | Readonly<{ id: number; op: 'bind-unit-set'; query: EffectProgramUnitCohort }>
  | Readonly<{ amount: EffectProgramQuantity; op: 'damage'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'untap'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'tap'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'skip-next-untap'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'banish'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'destroy'; recipients: EffectProgramRecipients }>
  | Readonly<{
    amount: number | Readonly<{ bodyOfWater: 'recipient' }> | Readonly<{ damage: 'recipient' }>;
    op: 'heal-units';
    recipients: EffectProgramRecipients | 'source';
  }>
  | Readonly<{ amount: number; op: 'heal'; who: 'controller' | 'opponent' }>
  | Readonly<{ count: number; op: 'mill'; who: 'controller' | 'opponent'; zone: DeckZone }>
  | Readonly<{
    amount: number | Readonly<{ count?: never; sites: EffectProgramSiteQuery }>
      | EffectProgramBanishedQuantity;
    op: 'lose-life';
    who: 'controller' | 'opponent' | 'each';
  }>
  | Readonly<{
    condition: Readonly<{ exists: Readonly<{ atLeast: number; query: EffectProgramUnitCohort }> }>
      | Readonly<{ 'target-declared': boolean }>
      | Readonly<{ 'source-surfaced': boolean }>
      /** The powers of the minions that match add up to at least this. */
      | Readonly<{ 'total-power': Readonly<{ atLeast: number; query: EffectProgramUnitCohort }> }>
      | Readonly<{ 'site-chosen': boolean }>
      /** Whether `sacrifice-site` of the source's own site did so. */
      | Readonly<{ 'site-sacrificed': boolean }>
      | Readonly<{ 'opponent-holds-more-cards': boolean }>
      | Readonly<{ 'fewer-sites-than-opponent': boolean }>
      | Readonly<{ 'source-carries-artifact': boolean }>;
    op: 'if';
    then: number;
  }>
  | Readonly<{ op: 'may'; then: number }>
  | Readonly<{ destination: 'source'; op: 'teleport'; recipients: 'target' }>
  | Readonly<{ op: 'surface'; recipients: 'source' }>
  | Readonly<{ count: number; from?: 'top' | 'bottom'; op: 'draw'; zone: DeckZone }>
  /** `another` offers only directions the program has not used yet. */
  | Readonly<{ op: 'choose-direction'; another?: boolean; lengthways?: boolean; sideways?: boolean }>
  | Readonly<{ op: 'shift-rows' }>
  | Readonly<{ op: 'snowball' }>
  | Readonly<{ op: 'snowfall'; amount: number; disables?: 'until-your-next-turn' }>
  /** Only for Magic: damage by column from the edge the direction leaves, to units atop sites. */
  | Readonly<{ op: 'damage-wave'; amounts: readonly number[] }>
  /** Only for a site's own ability. */
  | Readonly<{ op: 'throw'; recipients: 'chosen' | 'target'; site: 'chosen' }>
  /** Only for `atEntersPlaceProgram`: the burrowed source comes up where the enemy entered. */
  | Readonly<{ op: 'emerge' }>
  /** Only for a site's Genesis, alone: its controller may cast one named minion from the collection onto it. */
  | Readonly<{ op: 'cast-from-collection'; card: string; requires?: Readonly<{ affinity: GameElement; atLeast: number }> }>
  /** Only for a Trap, last: rolls one named artifact from the collection out of it in the chosen direction. */
  | Readonly<{ op: 'roll-from-collection'; card: string }>
  /** The controller may use one face-up Trap beside the source again, whoever has it, for less. */
  | Readonly<{ op: 'use-trap-again'; discount: number }>
  | Readonly<{ op: 'cast-marked-from-collection'; subtype: string }>
  | Readonly<{ op: 'pull-apart'; rubbleDamage: number }>
  | Readonly<{ op: 'shield-nearby' }>
  /** The Genesis of the controller's other nearby sites of this subtype happens again. */
  | Readonly<{ op: 'reactivate-genesis'; subtype: string }>
  /** Only for Magic: this turn each finished move of the unit burns everyone where it was. */
  | Readonly<{ op: 'fire-trail'; recipients: 'chosen'; amount: number }>
  /** Only for Magic: pick a two-by-two area and put its sites in any order. */
  | Readonly<{ op: 'rearrange-area' }>
  /** Only after `rearrange-area`: burrows the minions and artifacts atop that area. */
  | Readonly<{ op: 'burrow-area' }>
  /** Only for Magic: the site's controller loses life equal to the strike. */
  | Readonly<{ op: 'strike-own-site'; striker: 'chosen' }>
  /** Only for Magic: forced along the chosen direction, in its own layer, as far as it can go. */
  | Readonly<{ op: 'slide'; recipients: 'chosen' }>
  /** Only for a site's own ability: one forced step, never into the void. */
  | Readonly<{ op: 'push'; recipients: 'chosen' }>
  /** Only for a site's own ability: it changes places with the chosen site. */
  | Readonly<{ op: 'swap-sites'; site: 'chosen' }>
  /** Only for a site's own ability: sweeps surface units forward until the sites end. */
  | Readonly<{ op: 'carry-forward'; disables?: 'until-your-next-turn' }>
  | Readonly<{
    /** Omitted only before a damage-grid at the impact. */
    amount?: number | readonly number[] | EffectProgramBanishedQuantity;
    element?: GameElement;
    op: 'projectile';
    optionalDamage?: boolean;
    piercing?: boolean;
    /** How many steps it flies at most, 1-255. */
    range?: number;
  }>
  | Readonly<{
    op: 'strike';
    /** Rolls a die with this many sides and uses the result in place of the striker's power. */
    die?: number;
    recipients: EffectProgramRecipients | 'source';
    striker: 'source' | 'target' | 'chosen';
  }>
  | Readonly<{
    anchor: 'target' | 'impact' | 'shot-origin' | 'source';
    /** Strikes every layer of the sites in the grid, and nothing in the void. */
    atSites?: boolean;
    /** Disables every minion the damage was dealt to, in the same event. */
    disables?: 'until-your-next-turn';
    excludeCaster?: boolean;
    op: 'damage-grid';
    /** Printed on one side only: it turns with the chosen direction and is never mirrored. */
    oneSided?: true;
    squares: readonly Readonly<{ amount: number; forward: number; side: number }>[];
  }>
  | Readonly<{
    op: 'pull';
    recipients: EffectProgramRecipients;
    through: 'region';
    toward: 'source' | 'target';
  }>
  | Readonly<{
    /** No default: which one a printed card means is not settled for every card. */
    layer: 'any' | 'same';
    op: 'step';
    recipients: 'target';
    within: 'body-of-water';
  }>
  /** The target's own step that brings it closer to the source. */
  | Readonly<{ layer: 'same'; op: 'step'; recipients: 'target'; within: 'closer-to-source' }>
  /** The source's own step to the surface of water beside it; always the last operation. */
  | Readonly<{ layer: 'any'; op: 'step'; recipients: 'source'; within: 'adjacent-water-site' }>
  /** The unit's own step to wherever it can go; `-or-stay` lets it stay. */
  | Readonly<{
    layer: 'any' | 'same';
    op: 'step';
    recipients: 'source' | 'target' | 'chosen';
    within: 'anywhere' | 'anywhere-or-stay';
  }>
  /** The unit's own step away from the source, or onto its square. */
  | Readonly<{
    layer: 'any' | 'same';
    op: 'step';
    recipients: 'target' | 'chosen';
    within: 'away-from-source' | 'onto-source';
  }>
  /** Flying steps along a shortest way until the unit is where the target is. */
  | Readonly<{ layer: 'any'; op: 'step'; recipients: 'source' | 'chosen'; within: 'fly-to-target' }>
  /** The source teleports to another place in its layer, picked as this resolves. */
  | Readonly<{ op: 'teleport-source'; to: 'adjacent' | 'nearby' }>
  /** Every minion beside the target site steps onto it if it can, all together. */
  | Readonly<{
    layer: 'same';
    op: 'step';
    recipients: Readonly<{ query: Readonly<{ area: 'location'; kind: 'minion'; relation: 'adjacent' }> }>;
    within: 'onto-target';
  }>
  | SummonTokenEffect
  | ConjureTokenEffect
  | Readonly<{ op: 'choose-location'; relation: EffectProgramRelation }>
  | Readonly<{ op: 'choose-site';
    area: 'adjacent-to-source' | 'bordering-source' | 'near-source' | 'near-source-body-of-water' | 'adjacent-rubble' | 'allied' | 'other-than-target'
      /** With nothing at it at all. */
      | 'empty-in-own-back-row' | 'empty-near-source' | 'adjacent-without-avatar' | 'river-near-source' | 'desert-near-source';
  }>
  /** `source` is only for Genesis: the site the minion is at. */
  | Readonly<{ op: 'sacrifice-site'; site: 'chosen' | 'source' }>
  /** Plays the top atlas card onto the Rubble just chosen; always the last operation. */
  | Readonly<{ op: 'play-top-site'; site: 'chosen' }>
  | Readonly<{ op: 'return-to-hand'; recipients: 'chosen' }>
  | Readonly<{ op: 'destroy-cards'; recipients: EffectProgramDestroyedCards }>
  | Readonly<{ op: 'flood-site'; site: 'chosen'; duration: 'this-turn' | 'until-used-again' }>
  | Readonly<{
    /** Every matching site at once, read before any of them is water. */
    op: 'flood-sites';
    sites: Readonly<{ query: Readonly<{ area: 'realm'; controller: 'any'; adjacentTo: 'water' }> }>;
    duration: 'this-turn';
  }>
  /** A site turns into its minion form and leaves Rubble. The two steps come only together. */
  | Readonly<{ form: string; op: 'transform-self' }>
  | Readonly<{ at: 'source'; flooded?: boolean; op: 'place-rubble' }>
  | Readonly<{ op: 'submerge'; recipients: EffectProgramCards }>
  | Readonly<{
    alliedOnly?: boolean;
    excludeSource?: boolean;
    /** Only for Magic, with `alliedOnly`: a disabled enemy minion may be chosen too. */
    orDisabledEnemy?: boolean;
    ordinary?: boolean;
    /** The card says "target": an enemy with Stealth can't be chosen. */
    targets?: true;
    /** `target` measures from the declared location or site instead of the source. */
    from?: 'source' | 'target';
    op: 'choose-unit';
    optional?: boolean;
    relation: EffectProgramRelation;
    kind?: 'avatar' | 'minion' | null;
    /** Restricts the choice further. */
    only?: 'weaker-than-source' | 'stronger-than-target' | 'wounded' | 'elsewhere' | 'enemy' | 'evil' | 'beside-held'
      | 'enemy-beside-held' | 'at-shot';
    /** Only minions with this printed subtype; goes with kind `minion`. */
    subtype?: string | null;
  }>
  | Readonly<{
    amount: number;
    op: 'grant';
    modifier: EffectProgramModifier;
    /** `source` is only for power or movement of a unit's own ability. */
    recipients: EffectProgramRecipients | 'source';
    /** `no-end` goes with `cannot-be-disabled`, and only with it. */
    duration: EffectDuration | 'no-end';
  }>
  | Readonly<{
    op: 'disable';
    recipients: EffectProgramRecipients;
    duration: 'until-your-next-turn' | 'while-source-in-realm';
    swallows?: true;
  }>
  /** What the sites lose: abilities; abilities and affinity; or abilities, affinity and mana. */
  | Readonly<{
    duration: 'until-your-next-turn' | 'while-source-in-realm';
    how: 'silenced' | 'silenced-without-affinity' | 'disabled';
    op: 'suppress-sites';
    sites: 'near-source' | 'source' | 'target';
  }>
  /** Every damage dealt this turn to a unit nearby this site is raised; only a site's own Genesis. */
  | Readonly<{ amount: number; op: 'raise-damage-nearby' }>
  /** Until the turn ends, units move between these sites as if they were adjacent. */
  | Readonly<{ op: 'break-wards-nearby' }>
  /** An operation that only a card or two ask for. */
  | Readonly<{ op: 'special'; what: SpecialOperation }>
  /** One card outside the realm, for later operations; the only one there is taken unasked. */
  | Readonly<{ byOpponent?: true; cards: CardFilter; from: CardZone; op: 'choose-card'; optional?: true }>
  | Readonly<{ at: 'source' | 'near-source' | 'chosen' | 'chosen-site'; op: 'bring-in-card' }>
  | Readonly<{ op: 'move-card'; to: 'hand' | 'cemetery' | 'banished' | 'deck-top' | 'deck-bottom' }>
  /** Its player may cast one of these at its usual cost once everything else has settled. */
  | Readonly<{
    atSource?: true;
    bySource?: true;
    cards: CardFilter;
    from: CardZone;
    op: 'cast-card';
    thenBanished?: true;
  }>
  | Readonly<{ amount: number; op: 'damage-source-site' }>
  | Readonly<{ amount: number; op: 'raise-costs-next-turn' }>
  | Readonly<{ elements: readonly GameElement[]; op: 'provide-affinity' }>
  | Readonly<{
    controller?: 'any' | 'allied' | 'enemy';
    op: 'link-sites';
    sites: 'land' | 'water' | 'target-and-chosen';
  }>
  /** Draws a site or plays one from hand without tapping the Avatar; always the last operation. */
  | Readonly<{ op: 'draw-or-play-site' }>
  /** The source draws its controller's top spell, and only the source may cast it. */
  | Readonly<{ op: 'draw-held-spell' }>
  /** Banishes each site and plays the top of its controller's atlas there, one after another. */
  | Readonly<{ op: 'replace-sites'; sites: 'column-forward' }>
  | Readonly<{ op: 'give-stealth'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'give-ward'; recipients: EffectProgramRecipients }>
  | Readonly<{ op: 'ward-source-site' }>
  /** Several cards from either deck: the split is declared first, then they are drawn. */
  | Readonly<{ count?: number; op: 'draw-card' }>;
type EffectProgram = Readonly<{
  effects: readonly EffectProgramEffect[];
  optionalSelection?: boolean;
  selection?: EffectProgramSelection | null;
}>;

type RequiredAffinity = Readonly<{ affinity: GameElement; atLeast: number }>;
type ActivatedProgram = Readonly<{
  cost?: readonly (
    | Readonly<{ cost: 'tap' }>
    | Readonly<{ amount: number; cost: 'mana' }>
    | Readonly<{ cost: 'break-stealth' }>
    /** The card leaves its owner's cemetery for good, and its ability works only from there. */
    | Readonly<{ cost: 'banish-self-from-cemetery' }>
    | Readonly<{ cost: 'sacrifice-self' }>
    | Readonly<{ cost: 'banish-one-dead'; kind: 'minion' }>
    | Readonly<{ cost: 'banish-dead'; element: GameElement; kind: 'minion' }>
  )[];
  limit?: 'once-per-turn' | 'once-per-game' | null;
  program: EffectProgram;
  /** One element as an object; two or more, all needed at once, as a list. */
  requires?: RequiredAffinity | readonly RequiredAffinity[] | null;
}>;

type BearerUnitStrike = Readonly<{
  damageBonus?: number;
  destroyAfterStrike?: true;
  firstStrike?: true;
}>;
type ArtifactCharacteristics = Readonly<{
  /** Carried from below up to the surface, it is sacrificed and its bearer's controller draws that many cards. */
  surfacedSacrificeToDraw?: number;
  bearerSpellcasterElements?: readonly GameElement[];
  bearerPowerBonus?: number;
  staticProgram?: StaticProgram;
  whenProgram?: MomentAbility;
  lentProgram?: LentAbility;
  elements?: readonly GameElement[];
  rarity?: CardRarity;
  subtypes?: readonly string[];
}>;

function returnToOwnerHandAfterEachTurn(
  card: Extract<GameCardDefinition, { cardType: 'artifact' }>,
): true | undefined {
  if (!Object.prototype.hasOwnProperty.call(card, 'returnToOwnerHandAfterEachTurn')) {
    return undefined;
  }
  return (card as Extract<GameCardDefinition, { cardType: 'artifact' }> & {
    returnToOwnerHandAfterEachTurn?: true;
  }).returnToOwnerHandAfterEachTurn;
}

/** Legacy end-of-turn clauses whose order against an authored program would be a guess. */
const LEGACY_END_OF_TURN_FIELDS = [
  'atEndOfControllerTurnControllerGainsLife',
  'atEndOfControllerTurnControllerLosesLife',
  'atEndOfControllerTurnDamageEachOtherUnitHere',
  'diesAtEndOfControllerTurn',
  'gainsStealthAtEndOfTurn',
  'gainsStealthAtEndOfTurnIfNoEnemiesNearby',
  'untapsAtEndOfControllerTurn',
] as const;

/** Returns direct token references; callers follow the returned IDs transitively. */
type TokenRequirement = Readonly<{
  cardId: string;
  kind: 'artifact' | 'minion' | 'form';
  placement?: 'carried';
}>;

function tokenRequirements(card: GameCardDefinition): readonly TokenRequirement[] {
  const requirements: TokenRequirement[] = [];
  const addProgramRequirements = (effects: readonly EffectProgramEffect[]): void => {
    for (const effect of effects) {
      if (effect.op === 'summon-token') requirements.push({ cardId: effect.token, kind: 'minion' });
      if (effect.op === 'transform-self') requirements.push({ cardId: effect.form, kind: 'form' });
      if (effect.op === 'conjure-token') requirements.push({
        cardId: effect.token,
        kind: 'artifact',
        ...(effect.placement === 'carried' ? { placement: 'carried' as const } : {}),
      });
    }
  };
  if (card.cardType === 'magic') {
    if (card.summonTokenToAlliedMinionThenDrawSpell !== undefined) {
      requirements.push({ cardId: card.summonTokenToAlliedMinionThenDrawSpell, kind: 'minion' });
    }
    if (card.summonTokenToEachControlledSiteBorderingEnemySite !== undefined) {
      requirements.push({ cardId: card.summonTokenToEachControlledSiteBorderingEnemySite, kind: 'minion' });
    }
    if (card.effectProgram !== undefined) addProgramRequirements(card.effectProgram.effects);
  }
  if (card.cardType === 'site' && card.genesisPayOneManaToSummonToken !== undefined) {
    requirements.push({ cardId: card.genesisPayOneManaToSummonToken, kind: 'minion' });
  }
  if ((card.cardType === 'minion' || card.cardType === 'site') && card.genesisProgram !== undefined) {
    addProgramRequirements(card.genesisProgram.effects);
  }
  if (card.cardType === 'minion' && card.deathriteProgram !== undefined) {
    addProgramRequirements(card.deathriteProgram.effects);
  }
  if ((card.cardType === 'minion' || card.cardType === 'avatar' || card.cardType === 'site')
    && card.activatedProgram !== undefined) {
    addProgramRequirements(card.activatedProgram.program.effects);
  }
  if (card.cardType === 'minion' && card.atEndOfControllerTurnProgram !== undefined) {
    addProgramRequirements(card.atEndOfControllerTurnProgram.effects);
  }
  if (card.cardType === 'minion' && card.atStartOfControllerTurnProgram !== undefined) {
    addProgramRequirements(card.atStartOfControllerTurnProgram.effects);
  }
  if ('lentProgram' in card && card.lentProgram !== undefined) {
    addProgramRequirements(card.lentProgram.program.effects);
  }
  if ('whenProgram' in card && card.whenProgram !== undefined) {
    addProgramRequirements(card.whenProgram.program.effects);
  }
  if (card.cardType === 'minion' && card.entersCarrying !== undefined) {
    for (const cardId of card.entersCarrying) {
      requirements.push({ cardId, kind: 'artifact', placement: 'carried' });
    }
  }
  return requirements;
}

/** Returns direct token references; callers follow the returned IDs transitively. */
export function tokenDependencies(card: GameCardDefinition): readonly string[] {
  return [...new Set(tokenRequirements(card).map(({ cardId }) => cardId))].sort();
}

export type SiteCountQuery = Readonly<{
  controller?: 'any' | 'controlled' | 'enemy';
  occupant?: 'any' | 'enemyAtop';
  sameCard?: boolean;
  scope: 'adjacent' | 'nearby' | 'realm';
}>;

export type GameCardDefinition =
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    bearerUnitStrike?: BearerUnitStrike;
    bearerSpellcasterElements: readonly GameElement[];
    cardType: 'artifact';
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
    token?: true;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    bearerUnitStrike: BearerUnitStrike;
    cardType: 'artifact';
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
    token?: true;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    bearerPowerBonus: number;
    bearerUnitStrike?: BearerUnitStrike;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    returnToOwnerHandAfterEachTurn?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    bearerUnitStrike?: BearerUnitStrike;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    returnToOwnerHandAfterEachTurn: true;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    attack: number;
    cardType: 'avatar';
    defense: number;
    activatedProgram?: ActivatedProgram;
    drawSpell: boolean;
    earthSitePlayCreatesAdjacentRubble?: true;
    life: number;
    replaceAdjacentRubbleWithTopAtlasSite?: true;
    staticProgram?: StaticProgram;
    whenProgram?: MomentAbility;
    lentProgram?: LentAbility;
    tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn?: true;
    takesLessDamage?: number;
  }>
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower: 2;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal: true;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection: true;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves: true;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps: 3;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps: true;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath: 4;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife: number;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome: true;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble: true;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: true;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage: true;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies?: never;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn: number;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    atEndOfControllerTurnUntapNearbyAllies: true;
    atEndOfEachTurnSiteControllerLosesLife?: never;
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn?: never;
    bearerControllerChoosesExtraRandomOutcome?: never;
    cannotBeCarried?: true;
    castEntry?: ArtifactCastEntry;
    cardType: 'artifact';
    token?: true;
    bearerUnitStrike?: BearerUnitStrike;
    grantsBearerLethal?: never;
    grantsBearerPower?: never;
    manaCost: number | null;
    nearbyMinionsMustAttackIfAble?: never;
    nearbyStrikesAgainstUnitsDealDoubleDamage?: never;
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves?: never;
    sacrificeToCastOrdinaryFromCollection?: never;
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps?: never;
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps?: never;
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath?: never;
    thresholds: GameThresholds;
  }> & ArtifactCharacteristics
  | Readonly<{
    activatedProgram?: ActivatedProgram;
    /** May only offer a pull toward this site. */
    atStartOfControllerTurnProgram?: EffectProgram;
    /** May only submerge what is at this site, with a condition or without. */
    atEndOfControllerTurnProgram?: EffectProgram;
    /** Enters face down; its activated ability, usable once, springs it. */
    trap?: true;
    airborneMinionsAtopMoveFreelyAway?: true;
    blocksGroundMinionEntryWhileMinionAtop?: true;
    cannotBeMovedDestroyedOrModified?: true;
    cardType: 'site';
    connectsBurrowedAllies?: boolean;
    subtypes?: readonly string[];
    elements: readonly GameElement[];
    siteAffinity?: GameThresholds;
    flyToNearbyVoidOncePerTurnAtAirThreshold?: 3;
    genesisDiscardTopSpells?: 2;
    genesisDrawSpellPerAdjacentSameCard?: boolean;
    genesisCastMinionsUpToPowerTwoToAnySiteThisTurn?: boolean;
    genesisEnemiesLoseStealth?: true;
    genesisGainMana?: number;
    genesisGainManaPerSite?: SiteCountQuery;
    genesisGainManaIfOnlyControlledCopy?: 1;
    genesisHealNearbyAvatars?: 3;
    genesisImmobilizeNearbyUntilNextTurn?: true;
    genesisMayBottomNextSpell?: true;
    genesisPayOneManaToSummonToken?: string;
    genesisProgram?: EffectProgram;
    genesisReorderNextSpells?: 3;
    isRiver?: true;
    isTower?: true;
    minionsHereGainVoidwalkUntilLeavingVoid?: true;
    /** Disabled minions here stay disabled until they leave, and no longer. */
    disabledHereUntilLeaving?: true;
    ordinary?: true;
    ordinaryMinionManaDiscount?: 1;
    playProgram?: Readonly<{ allow: readonly [Readonly<{ at: 'realm-corner' }>] }>;
    preventsUnitsWithPowerAtLeastFromEntering?: number;
    evensAffinity?: readonly [GameElement, GameElement];
    rangedUnitsHereRangeBonus?: 1;
    sacrificeToDestroyNearbySite?: true;
    staticProgram?: StaticProgram;
    whenProgram?: MomentAbility;
    lentProgram?: LentAbility;
    /** It enters with a Ward. */
    ward?: true;
    siteEntryEffect?: 'grantStealthToEnteringMinion';
    siteEntryUsage?: 'firstEntry';
    uniqueOrLegendary?: true;
    rarity?: CardRarity;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    /** Nothing atop the sites can be attacked or intercepted; destroys itself as its controller's turn starts. */
    shelterAffectedSitesUntilControllerTurn?: true;
    staticProgram?: StaticProgram;
    whenProgram?: MomentAbility;
    lentProgram?: LentAbility;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: never;
    silenceMinionsAtAffectedSites?: never;
    silenceAffectedSitesAndArtifactsThere?: never;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    /** On one site: damage here, beside and at the corners as its controller's turn starts, then all here is destroyed. */
    atStartOfControllerTurnErupt: readonly [number, number, number];
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: never;
    silenceMinionsAtAffectedSites?: never;
    silenceAffectedSitesAndArtifactsThere?: never;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    /** At the end of every turn: damage to surface minions in its squares and to all others, then one column west. */
    atEndOfEachTurnScorchThenMoveWest: readonly [number, number];
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: never;
    silenceMinionsAtAffectedSites?: never;
    silenceAffectedSitesAndArtifactsThere?: never;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    /** Submerges a minion that enters an affected water site, then returns to hand. */
    atEntersPlaceProgram: AuraEntersPlaceAbility;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: never;
    silenceMinionsAtAffectedSites?: never;
    silenceAffectedSitesAndArtifactsThere?: never;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns: true;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep: 3;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf: true;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent: 3;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded: true;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities?: never;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold: true;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities: true;
    affectedSitesAreFlooded?: never;
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold?: never;
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep?: never;
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent?: never;
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf?: never;
    cardType: 'aura';
    elements?: readonly GameElement[];
    disableMinionsAndArtifactsAtopAffectedSites?: true;
    silenceMinionsAtAffectedSites?: true;
    silenceAffectedSitesAndArtifactsThere?: true;
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns?: never;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    thresholds: GameThresholds;
  }>
  | Readonly<{
    burrowAllMinionsAndArtifactsAtTargetLandSite?: true;
    burrowTargetAdjacentMinion?: true;
    burrowTargetMinionOrArtifact?: true;
    cardType: 'magic';
    elements?: readonly GameElement[];
    damageUnitsAboveAndBelowTargetSiteByManhattanDistance?: readonly [number, number, number, number, number];
    damageChainNearbyUnits?: true;
    damageEachAbovegroundMinion?: 1;
    damageEachUnitAtLocationWithinTwoSteps?: number;
    damageRandomUnitAtLocation?: number;
    damageTargetUnit?: number;
    discardCardAsAdditionalCost?: true;
    effectProgram?: EffectProgram;
    discardSiteAsAdditionalCost?: true;
    disableTargetMinionWithinTwoStepsUntilDamaged?: true;
    disableTargetNearbyMinionUntilNextTurn?: true;
    drawSites?: number;
    drawSiteThenMayPlayLandSite?: true;
    drawSiteThenMayPlayWaterSite?: true;
    drawSpells?: number;
    fightAllyWithAdjacentEnemy?: true;
    gainControlOfTargetEnemyMinionThisTurn?: true;
    gainControlOfTargetEnemyMinionUntilStealthLost?: true;
    gainControlOfTargetNearbyMinion?: true;
    grantAirborneToAllyThisTurn?: true;
    grantAirborneToAllyThisTurnThenDrawSpell?: true;
    grantChargeToAllyThisTurn?: true;
    grantDoubleDamageToAllyNextStrikeThisTurn?: true;
    grantFirstStrikeToAllyThisTurn?: true;
    grantLethalToAllyThisTurn?: true;
    grantLethalToAllyThisTurnThenDrawSpell?: true;
    grantMovementOneToAllyThisTurnThenDrawSpell?: true;
    grantPowerToAllyThisTurn?: 2;
    grantPowerTwoToAllyThisTurnThenDrawSpell?: true;
    grantRangedToAllyThisTurn?: true;
    grantStealthToAlliedMinionsThenDrawSpell?: true;
    grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell?: true;
    healController?: number;
    healTargetMinion?: number;
    banishDemonAndUndeadMinionsAtLocationWithinTwoSteps?: true;
    killMortalMinionsAtLocationWithinTwoSteps?: true;
    killTargetMinion?: true;
    killTargetWoundedMinion?: true;
    leapAttackAlly?: true;
    lureEnemyMinionOneStepCloser?: true;
    manaCost: number;
    ordinary?: true;
    rarity?: CardRarity;
    millSites?: number;
    millSpells?: number;
    payLifeAsAdditionalCost?: number;
    /** Minions with one of these subtypes may cast it too; listed once each, in order. */
    alsoCastBy?: readonly string[];
    /** Also castable from its owner's cemetery, and then it is banished. */
    castFromCemeteryThenBanished?: true;
    targetPlayerDiscardsCards?: number;
    targetPlayerDrawsSites?: number;
    targetPlayerDrawsSpells?: number;
    returnMinionFromOwnCemetery?: true;
    returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell?: true;
    returnTargetArtifactFromOwnCemetery?: true;
    returnTargetAuraFromOwnCemetery?: true;
    returnTargetMagicFromOwnCemetery?: true;
    returnTargetArtifactToOwnerHand?: true;
    returnTargetAuraToOwnerHand?: true;
    returnTargetMinionToOwnerHand?: true;
    returnTargetSiteFromOwnCemetery?: true;
    returnTargetSiteToOwnerHand?: true;
    allyStrikesEachEnemyAtItsLocation?: true;
    allySubmergesTargetNearbyMinion?: true;
    allyTakesUpToTwoSteps?: true;
    submergeTargetMinion?: true;
    summonRandomMinionFromAnyCemetery?: true;
    summonTokenToAlliedMinionThenDrawSpell?: string;
    summonTokenToEachControlledSiteBorderingEnemySite?: string;
    destroyArtifactsAndAurasAtLocationWithinTwoSteps?: true;
    destroyMinionsAtWaterSiteWithinTwoSteps?: true;
    destroyOwnArtifactAtLocationForAreaDamage?: 3;
    destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps?: true;
    destroyTargetArtifact?: true;
    destroyTargetAura?: true;
    destroyTargetSite?: true;
    grantStealthToTargetMinion?: true;
    grantWardToTargetMinion?: true;
    wardEachAlliedMinionAtTargetWaterSite?: true;
    wardNearbyMinionOrSite?: true;
    silenceAndTapNearbyMinionThenMayDrawSpell?: true;
    tapTargetMinion?: true;
    targetNearby?: boolean;
    targetPlayerGainsLife?: number;
    targetPlayerLosesLife?: number;
    teleportAllyToTargetSite?: true;
    teleportNearbyAllyThenDrawCard?: true;
    teleportTargetMinionArtifactOrAuraOneDiagonal?: true;
    thresholds: GameThresholds;
    untapTargetMinion?: true;
    untapTargetMinionAfterDamage?: true;
  }>
  | Readonly<{
    airborne?: boolean;
    attack: number;
    burrowing?: boolean;
    cardType: 'minion';
    disabledUnlessAdjacentAlliedSpellcaster?: true;
    cannotAttackSites?: boolean;
    charge?: boolean;
    cannotDefend?: boolean;
    cannotDefendOrIntercept?: boolean;
    connectsTopBottom?: boolean;
    connectsSides?: boolean;
    projectilesConnectTopBottom?: true;
    untapsAtFirstDamageEachTurn?: true;
    /** An artifact as well as a minion. Nobody can carry it as an artifact. */
    alsoArtifact?: true;
    isBear?: true;
    /** The units it may carry: one, or any number, and perhaps only weaker ones. */
    picksUpCarriedArtifactsCosting?: number;
    mayCarry?: Readonly<{ any?: true; weaker?: true; who: 'ally' | 'allied-minion' | 'minion' }>;
    /** Where it may or must be cast, besides what the other fields say. */
    castPlace?: CastPlace;
    castFromCemetery?: true;
    /** Words of its name that other cards ask about, unique and sorted. */
    nameWords?: readonly string[];
    cannotBeDisabled?: true;
    /** No area of another card keeps it from moving. */
    cannotBeImmobilized?: true;
    sealsRealmEdges?: true;
    collectionMark?: true;
    excessAttackDamageHitsSite?: true;
    disablesRestingMinionsHereAndAhead?: true;
    turnsFromHand?: Readonly<{ subtypes: readonly string[]; thresholds: GameThresholds }>;
    nearbyAlliesUnaffectedBySites?: true;
    /** It covers the whole edge of the realm, survives there, and nothing changes or moves it. */
    occupiesOuterSquares?: true;
    /** Nothing but its own steps moves it. */
    cannotBeForciblyMoved?: true;
    /** Each time it moves off a site it damages every unit there, on every layer. */
    atLeavesSiteDamageEachUnitThere?: number;
    deathriteDamageEachUnitHere?: number;
    deathriteHeal?: number;
    deathriteDrawSite?: boolean;
    deathriteDrawSpells?: boolean;
    deathriteLoseLifePerNearbySiteControlled?: 1;
    deathriteMillSites?: boolean;
    deathriteMillSpells?: boolean;
    deathriteProgram?: EffectProgram;
    defense: number;
    entersCarrying?: readonly string[];
    discardSpellToDamageRandomOtherUnitHere?: number;
    discardRandomCardInsteadOfMana?: true;
    diesAtEndOfControllerTurn?: true;
    enemiesMustAttackThisIfAble?: true;
    genesisDamageEachOtherUnitHere?: 1;
    genesisDisableSelfUntilDamaged?: true;
    genesisStrikeEachEnemyHere?: true;
    genesisUntapAdjacentAllies?: true;
    genesisMayDamageTargetAdjacentUnit?: 2;
    genesisDrawSpells?: number;
    genesisDrawSite?: boolean;
    genesisEachPlayerControlledByPreviousPlayerNextTurn?: true;
    genesisGainControlOfTappedMinionsHereUntilThisLeaves?: true;
    genesisProgram?: EffectProgram;
    nearbyAvatarsMayDiscardCardToGainControlOfThis?: true;
    genesisHealController?: 2;
    genesisLoseControllerLife?: 2;
    gainsPowerRangedAndSpellcasterAtopTower?: 2;
    gainsStealthAtEndOfTurn?: boolean;
    gainsStealthAtEndOfTurnIfNoEnemiesNearby?: boolean;
    immobile?: boolean;
    lanceCount?: 1 | 2 | 3;
    landbound?: boolean;
    /** Disabled while no part of it is on a square at the edge of the realm. */
    outerbound?: boolean;
    lethal?: boolean;
    healsControllerForStrikeDamage?: boolean;
    manaCost: number | null;
    elements?: readonly GameElement[];
    subtypes?: readonly string[];
    atEndOfControllerTurnControllerGainsLife?: number;
    atEndOfControllerTurnControllerLosesLife?: number;
    atEndOfControllerTurnDamageEachOtherUnitHere?: number;
    activatedProgram?: ActivatedProgram;
    atEndOfControllerTurnProgram?: EffectProgram;
    afterSurvivingDamageProgram?: EffectProgram;
    /** Triggers when this minion enters a corner of the realm, once for each corner. */
    atEntersPlaceProgram?: Readonly<{
      limit: 'first-per-place';
      place: 'corner';
      program: EffectProgram;
      who: 'self';
    }> | typeof AMBUSH;
    atStartOfControllerTurnProgram?: EffectProgram;
    atStartOfControllerTurnControllerGainsLife?: number;
    atStartOfControllerTurnControllerGainsMana?: number;
    atStartOfControllerTurnControllerLosesLife?: number;
    atStartOfControllerTurnDamageEachOtherUnitHere?: number;
    atStartOfControllerTurnDrawSites?: number;
    atStartOfControllerTurnDrawSpells?: number;
    atStartOfControllerTurnMillSites?: number;
    atStartOfControllerTurnMillSpells?: number;
    atStartOfControllerTurnLureNearbyEnemyMinion?: true;
    atStartOfControllerTurnTeleportToRandomSiteOrVoid?: true;
    mayRangedStrikeOnceDuringBasicMovement?: true;
    mayStepAfterRangedStrike?: true;
    demon?: true;
    mortal?: true;
    undead?: true;
    movementBonus?: 1 | 2 | 3;
    /** How many steps its printed Ranged reaches; requires `ranged`. */
    rangedSteps?: 2 | 3 | 4 | 5;
    movesOnlyForward?: boolean;
    movesOnlySideways?: boolean;
    mustAttackAUnitIfAble?: true;
    mustBeCastBurrowed?: boolean;
    mustBeCastSubmerged?: boolean;
    mustBeCastToWaterSite?: boolean;
    nearbyEnemiesPermanentlyLoseStealth?: true;
    nearbyDamagePrevention?: NearbyDamagePrevention;
    ordinary?: true;
    rarity?: CardRarity;
    occupiesSquareArea?: 2;
    otherControlledMortalsPowerBonus?: 1;
    otherNearbyAlliesPowerBonus?: 1;
    staticProgram?: StaticProgram;
    whenProgram?: MomentAbility;
    lentProgram?: LentAbility;
    preventsDamageFrom?: DamagePreventionSource;
    preventsDamageFromUnitsWithPowerAtLeast?: number;
    provides?: GameElement;
    ranged?: boolean;
    sacrificeMinionAtSummoningLocationForManaDiscount?: 2;
    tapToShootProjectileDamage?: number;
    shootsDragProjectile?: boolean;
    siteProvidesNoThreshold?: true;
    spellcaster?: boolean;
    spellcasterElements?: readonly GameElement[];
    stealth?: boolean;
    strikesFirstWhileAttacking?: boolean;
    strikesFirstWhileDefending?: boolean;
    submerge?: boolean;
    summonToAnySite?: boolean;
    /** Cast only where no ally, the avatar included, is nearby. */
    mustBeCastAwayFromAllies?: boolean;
    cannotBeTargetedByMagic?: boolean;
    mustBeCastToOuterColumn?: boolean;
    tapToDamageEachUnitAtAdjacentLocation?: 2;
    tapForMana?: number;
    takesLessDamage?: number;
    thresholds: GameThresholds;
    /** The minion form of a site, which is no card of its own. */
    form?: true;
    token?: true;
    doesNotUntapDuringControllersStartPhase?: true;
    untapsAtEndOfControllerTurn?: true;
    voidwalk?: boolean;
    waterbound?: boolean;
    ward?: boolean;
  }>;

export type GameDeckSpec = Readonly<{
  atlas: readonly string[];
  avatar: string;
  /** Up to ten spells outside the decks, which only a card can reach. */
  collection?: readonly string[];
  spellbook: readonly string[];
}>;

export type GameManifestInput = Readonly<{
  authority: Readonly<{
    contentHash: StateHash;
    mode: 'private-local' | 'synthetic';
    revisionId: string;
  }>;
  cards: Readonly<Record<string, GameCardDefinition>>;
  decks: Readonly<Record<GameSeat, GameDeckSpec>>;
  firstSeat: GameSeat;
  seed: number;
}>;

export type GameManifest = Readonly<GameManifestInput & {
  engineVersion: 'sorcery-core-v1';
  manifestId: StateHash;
  schemaVersion: 1;
}>;

type CardInstance = Readonly<{
  cardId: string;
  instanceId: StateHash;
  owner: GameSeat;
  source: 'atlas' | 'avatar' | 'collection' | 'spellbook' | 'token';
}>;

type SiteInstance = Readonly<CardInstance & {
  controller: GameSeat;
  lastFlightTurn?: number;
}>;

type AuraInstance = Readonly<CardInstance & {
  cells: readonly RealmCell[];
  controller: GameSeat;
  turnCounters: number;
  visitedCells?: readonly RealmCell[];
}>;

type RubbleInstance = Readonly<{
  controller: null;
  instanceId: StateHash;
  rubble: true;
}>;

type RealmSiteInstance = SiteInstance | RubbleInstance;

type DisableEffect = Readonly<{
  expiresAtSeat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type ImmobileArea = Readonly<{
  cells: readonly RealmCell[];
  expiresAtSeat?: GameSeat;
  minionsAtSitesOnly?: true;
  sourceInstanceId: StateHash;
  suppressesAirborne?: true;
}>;

export type TemporaryModifier = Readonly<{
  amount: number;
  kind: 'airborne' | 'cannot-be-disabled' | 'cannot-be-intercepted' | 'takes-no-damage' | 'charge' | 'first-strike' | 'lethal' | 'next-strike-double'
    | 'movement' | 'power' | 'ranged' | 'silence' | 'spellcaster';
  sourceInstanceId: StateHash;
  expiresAtSeat?: GameSeat;
}>;

type UnitInstance = Readonly<CardInstance & {
  // ponytail: intrinsic Lance marks omit Artifact transfer/drop; promote them to realm Artifacts when a supported card needs it.
  carriedLanceCount?: number;
  controller: GameSeat;
  damage: number;
  disableEffects?: readonly DisableEffect[];
  disabledUntilDamaged?: true;
  lastActivatedTurn?: number;
  lastDroppedArtifactsTurn?: number;
  lastInteractedTurn?: number;
  lastPickedUpArtifactsTurn?: number;
  location: RealmCell;
  occupiedCells?: TwoByTwoArea;
  planarGateVoidwalk?: true;
  region: GameRegion;
  stealthed: boolean;
  summoningSickness: boolean;
  tapped: boolean;
  temporaryModifiers?: readonly TemporaryModifier[];
  warded: boolean;
}>;

type ArtifactInstance = Readonly<CardInstance & (
  | Readonly<{ bearer: GameUnitRef; bearerCell?: RealmCell }>
  | Readonly<{ location: RealmCell; region: GameRegion }>
)>;

type GameUnitRef = Readonly<{
  instanceId: StateHash;
  kind: 'avatar' | 'minion';
  seat: GameSeat;
}>;

type GameLocation = Readonly<{ cell: RealmCell; region: GameRegion }>;

type ProjectileDirection = 'east' | 'north' | 'south' | 'west';

type CombatTarget = GameUnitRef | Readonly<{
  instanceId: StateHash;
  kind: 'site';
  seat: GameSeat;
}>;

type PendingCombat = Readonly<{
  allocations: readonly Readonly<{ amount: number; targetInstanceId: StateHash }>[];
  attacker: GameUnitRef;
  attackingSeat: GameSeat;
  cell: RealmCell;
  combatants: readonly GameUnitRef[];
  defenders: readonly GameUnitRef[];
  /** Present only when an effect started the fight, so nobody attacks or defends. */
  origin?: 'effect';
  originalTarget: CombatTarget | null;
  region?: 'underground' | 'underwater' | 'void';
  /** Combatants that already struck in the first window, while the attacker divides its damage. */
  struckFirst?: readonly StateHash[];
  targetRemoved: boolean;
}>;

type StrikeStats = Readonly<{
  additiveBonus: number;
  amount: number;
  consumedArtifacts: readonly Readonly<{ instanceId: StateHash; realmEntry: number }>[];
  currentPower: number;
  lanceCount: number;
  lethal: boolean;
}>;

type PendingDamageContinuation = Readonly<{
  kind: 'ranged-strike';
  returnPhase: GamePhase;
  seat: GameSeat;
  shooterInstanceId: StateHash;
  stepAfter: boolean;
  strike: StrikeStats;
  target: GameUnitRef;
}> | Readonly<{
  kind: 'effect-strikes';
  source: GameUnitRef;
  targets: readonly GameUnitRef[];
  strike: StrikeStats;
  revealSource: boolean;
  returnPhase: GamePhase;
  returnSeat: GameSeat;
}> | Readonly<{
  kind: 'fight-window';
  pending: PendingCombat;
  attackerStrikes: boolean;
  strikingCombatantIds: readonly StateHash[];
  continuation: JsonValue | null;
}>;

export type PendingDamageOrder = Readonly<{
  after: JsonValue | null;
  activeSeat: GameSeat;
  amount: number;
  currentDamageIndex: number;
  damage: readonly Readonly<{
    amount: number;
    striker: GameUnitRef;
    target: GameUnitRef;
  }>[];
  continuation: PendingDamageContinuation;
  remaining: readonly Readonly<{
    amount: number;
    choosingSeat: GameSeat;
    controller: GameSeat | null;
    damageIndex: number;
    operation: 'add' | 'double';
    owner: GameSeat;
    source: Readonly<{ instanceId: StateHash; realmEntry: number }>;
  }>[];
}>;

type PendingChainMagic = Readonly<{
  cardId: string;
  cardInstanceId: StateHash;
  casterInstanceId: StateHash;
  seat: GameSeat;
  targets: readonly GameUnitRef[];
}>;

type PendingCemeterySummon = Readonly<{
  cardInstanceId: StateHash;
  cardOwner: GameSeat;
  casterInstanceId: StateHash;
  seat: GameSeat;
  sourceMagicInstanceId: StateHash;
}>;

type PendingRandomOutcome = Readonly<{
  action: GameActionDescriptor;
  outcomeInstanceIds: readonly StateHash[];
  seat: GameSeat;
}>;

type PendingStartTurn = Readonly<{
  remainingTriggerInstanceIds: readonly StateHash[];
  seat: GameSeat;
}>;

type PendingDiscardCards = Readonly<{
  remaining: number;
  seat: GameSeat;
  sourceCardId: string;
  sourceInstanceId: StateHash;
  sourceOwner: GameSeat;
}>;

type PendingFilteredSitePlay = Readonly<{
  seat: GameSeat;
  sourceCardId: string;
  sourceInstanceId: StateHash;
  sourceOwner: GameSeat;
  water: boolean;
}>;

type PendingDeathriteSource = Readonly<{
  controller: GameSeat;
  currentPower: number;
  instanceId: StateHash;
  lethal: boolean;
  unit: UnitInstance;
}>;

type PendingDeathriteBatch = Readonly<{
  activeOrder: readonly PendingDeathriteSource[];
  activeRemaining: readonly PendingDeathriteSource[];
  nonActiveOrder: readonly PendingDeathriteSource[];
  nonActiveRemaining: readonly PendingDeathriteSource[];
  resolving: readonly PendingDeathriteSource[];
  stage: 'active-order' | 'non-active-order' | 'resolve';
}>;

type GamePhase = 'allocate' | 'artifact-entry' | 'attack' | 'cemetery-summon' | 'chain-magic' | 'damage-order' | 'trigger-order' | 'ability-choice' | 'defend' | 'discard-card' | 'draw' | 'end-turn-aura' | 'filtered-site-play' | 'genesis' | 'intercept' | 'main' | 'movement' | 'mulligan' | 'random-choice' | 'ranged-step' | 'route' | 'start-turn' | 'terminal';

type LeapAttackContinuation = Readonly<{
  ally: GameUnitRef;
  cardId: string;
  instanceId: StateHash;
  kind: 'leap-attack';
  owner: GameSeat;
  strikeLocation: GameLocation;
}>;

type PlaySiteDescriptor = Readonly<{
  cardId: string;
  cardInstanceId: StateHash;
  cell: RealmCell;
  createRubbleAt?: RealmCell;
  fromTopAtlas?: true;
  genesisTokenChoice?: 'decline' | 'defer' | 'pay-one-mana';
  kind: 'play-site';
}>;

type SiteGenesisContinuation = Readonly<{
  descriptor: PlaySiteDescriptor;
  genesisGainMana: number;
  genesisSpellDrawCount: number;
  kind: 'site-genesis';
  originStateVersion: number;
  seat: GameSeat;
}>;

type DragProjectileContinuation = Readonly<{
  fightOnArrival: boolean;
  kind: 'drag-projectile';
  path: readonly GameLocation[];
  pathIndex: number;
  shooter: GameUnitRef;
  target: GameUnitRef;
}>;

type DeathriteContinuation =
  | Readonly<{
    cardId: string;
    instanceId: StateHash;
    kind: 'blink';
    owner: GameSeat;
    seat: GameSeat;
    zone: DeckZone;
  }>
  | Readonly<{
    kind: 'end-turn';
    remainingInstanceIds: readonly StateHash[];
    seat: GameSeat;
  }>
  | Readonly<{
    attackerStrikesFirst: boolean;
    firstCombatantInstanceIds: readonly StateHash[];
    kind: 'first-strike';
    pending: PendingCombat;
  }>
  | DragProjectileContinuation
  | LeapAttackContinuation
  | SiteGenesisContinuation
  | Readonly<{
    caster: GameUnitRef;
    descriptor: SummonMinionDescriptor;
    kind: 'paid-summon';
    unit: UnitInstance;
  }>;

type PendingDeathrites = Readonly<{
  batches: readonly PendingDeathriteBatch[];
  continuation?: DeathriteContinuation;
  corpses: readonly UnitInstance[];
  deckLosers: readonly GameSeat[];
  deferredOutcomes?: readonly GameOutcome[];
  defeatedAvatars: readonly GameSeat[];
  returnDecisionSeat?: GameSeat;
  returnPhase?: GamePhase;
}>;

type PendingEndTurnAura = Readonly<{
  after?: JsonValue;
  auraInstanceId: StateHash;
  outcomeInstanceIds?: readonly StateHash[];
  remainingAuraInstanceIds?: readonly StateHash[];
  seat: GameSeat;
  stage: 'move' | 'random';
}>;

type PendingRoute = Readonly<{
  path: readonly GameLocation[];
  purpose: 'defend' | 'move-and-attack';
  unitInstanceId: StateHash;
}>;

type PendingBasicMovement = Readonly<{
  activationEmitted?: true;
  path: readonly GameLocation[];
  pathIndex: number;
  purpose: 'defend' | 'move-and-attack';
  rangedStrikeUsed: boolean;
  seat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type PendingGenesisSpell = Readonly<{
  seat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type PendingGenesisSpellOrder = Readonly<{
  count: number;
  seat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type PendingGenesisToken = Readonly<{
  cell: RealmCell;
  seat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type PendingRangedStep = Readonly<{
  seat: GameSeat;
  sourceInstanceId: StateHash;
}>;

type PlayerState = Readonly<{
  airThresholdsCastThisTurn?: number;
  castMinionsUpToPowerTwoToAnySiteTurn?: number;
  atlas: readonly CardInstance[];
  avatar: Readonly<{
    card: CardInstance;
    deathDoorTurn: number | null;
    lastActivatedTurn?: number;
    lastDroppedArtifactsTurn?: number;
    lastInteractedTurn?: number;
    lastPickedUpArtifactsTurn?: number;
    life: number;
    location: RealmCell;
    region: GameRegion;
    tapped: boolean;
    temporaryModifiers?: readonly TemporaryModifier[];
  }>;
  cemetery: readonly CardInstance[];
  collection?: readonly CardInstance[];
  domainEstablished: boolean;
  hand: Readonly<Record<DeckZone, readonly CardInstance[]>>;
  mana: number;
  manaDeficit?: number;
  mulliganComplete: boolean;
  spellbook: readonly CardInstance[];
}>;

export type GameTerminal =
  | Readonly<{ status: 'active' }>
  | Readonly<{
    loser: GameSeat;
    reason: 'avatar_defeated' | 'deck_empty';
    status: 'finished';
    winner: GameSeat;
  }>
  | Readonly<{
    reason: 'simultaneous_avatar_defeat' | 'simultaneous_defeat';
    result: 'draw';
    status: 'finished';
  }>;

/** Rust-owned PRNG state exposed in parsed session snapshots. */
export type EngineState = Readonly<{
  schemaVersion: 1;
  stateVersion: number;
  prng: Readonly<{
    algorithm: 'mulberry32-v1';
    draws: number;
    word: number;
  }>;
}>;

export type GameState = Readonly<{
  activeSeat: GameSeat;
  cards: Readonly<Record<string, GameCardDefinition>>;
  decisionSeat: GameSeat;
  engine: EngineState;
  pendingBasicMovement?: PendingBasicMovement | null;
  pendingRoute?: PendingRoute;
  pendingCemeterySummon?: PendingCemeterySummon;
  pendingChainMagic?: PendingChainMagic | null;
  pendingCombat: PendingCombat | null;
  pendingDamageOrder?: PendingDamageOrder | null;
  pendingDeathrites?: PendingDeathrites | null;
  pendingDiscardCards?: PendingDiscardCards;
  pendingArtifactEntry?: Readonly<{ cast: GameActionDescriptor; seat: GameSeat }>;
  pendingFilteredSitePlay?: PendingFilteredSitePlay;
  unresolvedCasters?: readonly Readonly<{ instanceId: StateHash; realmEntry: number }>[];
  pendingEndTurnAura?: PendingEndTurnAura | null;
  pendingGenesisSpell?: PendingGenesisSpell | null;
  pendingGenesisSpellOrder?: PendingGenesisSpellOrder | null;
  pendingGenesisToken?: PendingGenesisToken | null;
  pendingRandomOutcome?: PendingRandomOutcome | null;
  pendingRangedStep?: PendingRangedStep | null;
  pendingStartTurn?: PendingStartTurn;
  phase: GamePhase;
  players: Readonly<Record<GameSeat, PlayerState>>;
  realm: Readonly<{
    artifacts?: readonly ArtifactInstance[];
    auras?: readonly AuraInstance[];
    immobileAreas?: readonly ImmobileArea[];
    sites: Readonly<Partial<Record<RealmCell, RealmSiteInstance>>>;
    units: readonly UnitInstance[];
  }>;
  schemaVersion: 1;
  stateVersion: number;
  terminal: GameTerminal;
  turnNumber: number;
}>;

type ObservedPlayer = Readonly<{
  affinity: GameThresholds;
  airThresholdsCastThisTurn?: number;
  atlasCount: number;
  avatar: Readonly<{
    attack: number;
    cardId: string;
    deathDoorTurn: number | null;
    defense: number;
    immobile: boolean;
    instanceId: StateHash;
    life: number;
    location: RealmCell;
    region: GameRegion;
    tapped: boolean;
    temporaryModifiers?: readonly TemporaryModifier[];
  }>;
  cemetery: readonly Readonly<{ cardId: string; instanceId: StateHash }>[];
  /** The cards for their owner, their number for the opponent; absent when empty. */
  collection?: number | readonly Readonly<{ cardId: string; instanceId: StateHash }>[];
  domainEstablished: boolean;
  hand: Readonly<{
    atlas: number | readonly Readonly<{ cardId: string; instanceId: StateHash }>[];
    spellbook: number | readonly Readonly<{ cardId: string; instanceId: StateHash }>[];
  }>;
  mana: number;
  manaDeficit?: number;
  mulliganComplete: boolean;
  spellbookCount: number;
}>;

type ObservedFlood = Readonly<{
  duration: 'lasting' | 'this-turn' | 'until-used-again';
  sourceInstanceId: StateHash;
}>;

export type GameObservation = Readonly<{
  activeSeat: GameSeat;
  decisionSeat: GameSeat;
  pendingCombat: PendingCombat | null;
  pendingDamageOrder?: PendingDamageOrder | null;
  phase: GameState['phase'];
  players: Readonly<Record<GameSeat, ObservedPlayer>>;
  realm: Readonly<{
    artifacts?: readonly Readonly<{
      bearer?: GameUnitRef;
      cardId: string;
      controller: GameSeat | null;
      instanceId: StateHash;
      location: RealmCell;
      owner: GameSeat;
      region: GameRegion;
    }>[];
    auras?: readonly Readonly<{
      cardId: string;
      cells: readonly RealmCell[];
      controller: GameSeat;
      instanceId: StateHash;
      owner: GameSeat;
      turnCounters: number;
      visitedCells?: readonly RealmCell[];
    }>[];
    immobileAreas?: readonly ImmobileArea[];
    sites: Readonly<Partial<Record<RealmCell,
      | Readonly<{
        cardId: 'rubble';
        controller: null;
        elements: readonly [];
        floods?: readonly ObservedFlood[];
        instanceId: StateHash;
        rubble: true;
        water: boolean;
      }>
      | Readonly<{
        cardId: string;
        controller: GameSeat;
        elements: readonly GameElement[];
        floods?: readonly ObservedFlood[];
        subtypes?: readonly string[];
        instanceId: StateHash;
        /** The turn, when it used its ability in this one. */
        lastActivatedTurn?: number;
        owner: GameSeat;
        /** Whether it is a water site now, after every effect on it. */
        water: boolean;
      }>>>>;
    units: readonly Readonly<{
      airborne: boolean;
      attack: number;
      cardId: string;
      carriedLanceCount?: number;
      controller: GameSeat;
      damage: number;
      defense: number;
      disabled: boolean;
      immobile: boolean;
      instanceId: StateHash;
      location: RealmCell;
      occupiedCells?: TwoByTwoArea;
      owner: GameSeat;
      region: GameRegion;
      stealthed: boolean;
      summoningSickness: boolean;
      tapped: boolean;
      temporaryModifiers?: readonly TemporaryModifier[];
      token?: true;
      warded: boolean;
    }>[];
  }>;
  schemaVersion: 1;
  stateVersion: number;
  terminal: GameTerminal;
  turnNumber: number;
  viewer: GameSeat;
}>;

type MulliganDescriptor = Readonly<{
  atlasOrder: readonly string[];
  kind: 'mulligan';
  spellbookOrder: readonly string[];
}>;

type SummonMinionDescriptor = Readonly<{
  cardId: string;
  cardInstanceId: string;
  casterInstanceId: string;
  cell: RealmCell;
  cells?: TwoByTwoArea;
  kind: 'summon-minion';
  manaCost: number;
  paymentMode?: 'random-card-discard';
  region?: 'underground' | 'underwater' | 'void';
  sacrificedMinionInstanceIds?: readonly StateHash[];
}>;

type GameActionDescriptor =
  | MulliganDescriptor
  | Readonly<{ kind: 'draw-site' }>
  | Readonly<{ kind: 'draw-spell' }>
  | PlaySiteDescriptor
  | Readonly<{
    kind: 'replace-rubble-with-top-atlas-site';
    targetCell: RealmCell;
    targetRubbleInstanceId: StateHash;
  }>
  | Readonly<{
    choice: 'decline' | 'pay-one-mana';
    kind: 'resolve-genesis-token';
  }>
  | Readonly<{
    choice: 'bottom-next' | 'keep-next';
    kind: 'resolve-genesis-spell';
  }>
  | Readonly<{
    kind: 'resolve-genesis-spell-order';
    order: readonly number[];
  }>
  | Readonly<{
    kind: 'activate-site-destruction';
    sourceSiteInstanceId: StateHash;
    targetCell: RealmCell;
    targetSiteInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'fly-site';
    sourceSiteInstanceId: StateHash;
    targetCell: RealmCell;
  }>
  | Readonly<{
    bearer?: GameUnitRef;
    bearerCell?: RealmCell;
    cardId: string;
    cardInstanceId: string;
    casterInstanceId: string;
    cell?: RealmCell;
    kind: 'cast-artifact';
    manaCost: number;
  }>
  | SummonMinionDescriptor
  | Readonly<{
    cardId: string;
    cardInstanceId: string;
    casterInstanceId: StateHash;
    cells: readonly RealmCell[];
    kind: 'cast-aura';
  }>
  | Readonly<{
    cardId: string;
    cardInstanceId: StateHash;
    casterInstanceId: StateHash;
    discardCardInstanceId?: StateHash;
    kind: 'begin-chain-magic';
    target: GameUnitRef;
  }>
  | Readonly<{
    kind: 'extend-chain-magic';
    target: GameUnitRef;
  }>
  | Readonly<{ kind: 'resolve-chain-magic' }>
  | Readonly<{
    cardId: string;
    cardInstanceId: string;
    casterInstanceId: StateHash;
    cemeteryMinionInstanceId?: StateHash;
    discardCardInstanceId?: StateHash;
    discardSiteInstanceId?: StateHash;
    drawZone?: DeckZone;
    kind: 'cast-magic';
    ally?: GameUnitRef;
    allyDestination?: GameLocation;
    allyDestinationCells?: TwoByTwoArea;
    allyStrikeLocation?: GameLocation;
    target?: GameUnitRef;
    targets?: readonly GameUnitRef[];
    targetArtifactInstanceId?: StateHash;
    targetAuraInstanceId?: StateHash;
    targetLocation?: GameLocation;
    targetSiteInstanceId?: StateHash;
    temptedDestination?: GameLocation;
    temptedEnemy?: GameUnitRef;
  }>
  | Readonly<{ kind: 'draw'; zone: DeckZone }>
  | Readonly<{
    from: GameLocation;
    kind: 'move-and-attack';
    path: readonly GameLocation[];
    to: GameLocation;
    unitInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'plan-route';
    path: readonly GameLocation[];
    unitInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'continue-basic-movement';
    unitInstanceId: StateHash;
  }>
  | Readonly<{
    direction: ProjectileDirection;
    hit: GameUnitRef | null;
    kind: 'shoot-projectile';
    path: readonly GameLocation[];
    shooterInstanceId: StateHash;
  }>
  | Readonly<{
    direction: ProjectileDirection;
    hit: GameUnitRef | null;
    kind: 'shoot-damage-projectile';
    path: readonly GameLocation[];
    shooterInstanceId: StateHash;
  }>
  | Readonly<{
    choice: 'decline';
    kind: 'resolve-ranged-step';
    unitInstanceId: StateHash;
  }>
  | Readonly<{
    choice: 'step';
    from: GameLocation;
    kind: 'resolve-ranged-step';
    path: readonly GameLocation[];
    to: GameLocation;
    unitInstanceId: StateHash;
  }>
  | Readonly<{
    direction: ProjectileDirection;
    fightOnArrival: boolean;
    hit: GameUnitRef | null;
    kind: 'shoot-drag-projectile';
    path: readonly GameLocation[];
    shooterInstanceId: StateHash;
  }>
  | Readonly<{
    artifactInstanceIds: readonly StateHash[];
    cell?: RealmCell;
    kind: 'pick-up-artifacts';
    unit: GameUnitRef;
    unitInstanceIds?: readonly StateHash[];
  }>
  | Readonly<{
    artifactInstanceIds: readonly StateHash[];
    kind: 'drop-artifacts';
    unit: GameUnitRef;
    unitInstanceIds?: readonly StateHash[];
  }>
  | Readonly<{
    artifactInstanceId: StateHash;
    helper: GameUnitRef;
    kind: 'activate-artifact-damage';
    target: GameUnitRef;
  }>
  | Readonly<{
    artifactInstanceId: StateHash;
    discardCardInstanceId: StateHash;
    discardZone: DeckZone;
    helper: GameUnitRef;
    kind: 'activate-artifact-discard-area-damage';
    targetLocation: GameLocation;
  }>
  | Readonly<{
    artifactInstanceId: StateHash;
    direction: ProjectileDirection;
    kind: 'activate-artifact-roll-damage';
    path: readonly GameLocation[];
    pusher: GameUnitRef;
  }>
  | Readonly<{
    artifactInstanceId: StateHash;
    kind: 'activate-artifact-sacrifice-control';
    target: GameUnitRef;
  }>
  | Readonly<{
    discardCardInstanceId: StateHash;
    discardZone: DeckZone;
    kind: 'activate-discard-to-gain-control';
    minionInstanceId: StateHash;
  }>
  | Readonly<{ kind: 'decline-attack' }>
  | Readonly<{ kind: 'declare-attack'; target: CombatTarget }>
  | Readonly<{
    from: GameLocation;
    kind: 'defend';
    path: readonly GameLocation[];
    to: GameLocation;
    unitInstanceId: StateHash;
  }>
  | Readonly<{ kind: 'close-defend'; originalTargetParticipates: boolean }>
  | Readonly<{ kind: 'intercept'; unitInstanceId: StateHash }>
  | Readonly<{ kind: 'close-intercept' }>
  | Readonly<{ amount: number; kind: 'allocate-strike'; targetInstanceId: StateHash }>
  | Readonly<{ kind: 'choose-damage-modifier'; modifierIndex: number }>
  | Readonly<{
    banishedInstanceId?: StateHash;
    kind: 'activate-program';
    userInstanceId?: StateHash;
    sourceInstanceId: StateHash;
    target?: GameUnitRef;
    targetLocation?: GameLocation;
  }>
  | Readonly<{
    kind: 'activate-area-damage';
    sourceInstanceId: StateHash;
    targetLocation: GameLocation;
  }>
  | Readonly<{
    discardCardInstanceId: StateHash;
    kind: 'activate-discard-random-damage';
    sourceInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'activate-sparkmage';
    sourceInstanceId: StateHash;
    targetLocation: GameLocation;
  }>
  | Readonly<{
    kind: 'resolve-random-outcome';
    outcomeInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'resolve-start-turn-trigger';
    lureDestination?: GameLocation;
    lureTargetInstanceId?: StateHash;
    sourceInstanceId: StateHash;
  }>
  | Readonly<{
    cardInstanceId: StateHash;
    kind: 'discard-card';
    zone: DeckZone;
  }>
  | Readonly<{
    artifactInstanceId: StateHash;
    cell: RealmCell;
    kind: 'choose-artifact-entry';
  }>
  | Readonly<{
    kind: 'decline-filtered-site-play';
  }>
  | Readonly<{
    kind: 'order-triggers';
    sourceInstanceId: StateHash;
    triggerInstanceId?: StateHash;
  }>
  | Readonly<{
    kind: 'choose-ability';
    sourceInstanceId: StateHash;
    target?: GameUnitRef;
  }>
  | Readonly<{
    kind: 'choose-ability-location';
    sourceInstanceId: StateHash;
    location: GameLocation;
  }>
  | Readonly<{
    cardInstanceId?: StateHash;
    kind: 'choose-ability-card';
    sourceInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'choose-ability-direction';
    origin: RealmCell;
    shotDirection: 'east' | 'north' | 'south' | 'west';
    sourceInstanceId: StateHash;
  }>
  | Readonly<{
    accept: boolean;
    kind: 'choose-ability-may';
    sourceInstanceId: StateHash;
  }>
  | Readonly<{
    kind: 'choose-ability-draw-split';
    sites: number;
    sourceInstanceId: StateHash;
    spells: number;
  }>
  | Readonly<{
    kind: 'choose-ability-draw';
    sourceInstanceId: StateHash;
    zone: DeckZone;
  }>
  | Readonly<{
    auraInstanceId: StateHash;
    kind: 'resolve-end-turn-aura-random';
    outcomeInstanceId: StateHash;
  }>
  | Readonly<{
    auraInstanceId: StateHash;
    cells?: readonly RealmCell[];
    kind: 'resolve-end-turn-aura-move';
  }>
  | Readonly<{ amount: number; kind: 'activate-mana'; unitInstanceId: StateHash }>
  | Readonly<{ kind: 'end-turn' }>;

export type GameLegalAction = EngineLegalAction<GameActionDescriptor>;
export type GameActionRequest = EngineActionRequest;
export type GameReceipt = EngineReceipt;

export type GameSession = Readonly<{
  attempts: readonly EngineAttempt[];
  initialRandomDraws: readonly EngineRandomDraw[];
  manifest: GameManifest;
  state: GameState;
  transcript: readonly GameReceipt[];
}>;

export type GameStepResult =
  | Readonly<{ accepted: true; receipt: GameReceipt; session: GameSession }>
  | Readonly<{ accepted: false; reason: EngineRejection; session: GameSession }>;

type GameOutcome = Readonly<{ payload: JsonValue; type: string }>;

function asJson(value: unknown): JsonValue {
  return value as JsonValue;
}

function requireCardId(value: string, path: string): void {
  if (!value.trim() || value.length > 256) throw new RangeError(`${path} must be 1-256 characters`);
}

const SUPPORTED_CARD_FIELDS = {
  artifact: new Set(`
    bearerUnitStrike
    bearerPowerBonus bearerSpellcasterElements
    atEndOfControllerTurnUntapNearbyAllies
    atEndOfEachTurnSiteControllerLosesLife
    cannotBeCarried castEntry
    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn
    bearerControllerChoosesExtraRandomOutcome cardType
    elements
    grantsBearerLethal grantsBearerPower manaCost nearbyMinionsMustAttackIfAble
    nearbyStrikesAgainstUnitsDealDoubleDamage
    returnToOwnerHandAfterEachTurn
    sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves
    sacrificeToCastOrdinaryFromCollection surfacedSacrificeToDraw
    tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
    tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath thresholds token rarity staticProgram whenProgram lentProgram subtypes
  `.trim().split(/\s+/)),
  aura: new Set(`
    ordinary rarity
    affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
    affectedSitesAreFlooded
    affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold
    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep
    atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent
    atEntersPlaceProgram
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf atStartOfControllerTurnErupt
    atEndOfEachTurnScorchThenMoveWest cardType elements
    shelterAffectedSitesUntilControllerTurn staticProgram lentProgram
    immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns disableMinionsAndArtifactsAtopAffectedSites silenceMinionsAtAffectedSites silenceAffectedSitesAndArtifactsThere manaCost thresholds
  `.trim().split(/\s+/)),
  avatar: new Set(`
    activatedProgram attack cardType defense drawSpell earthSitePlayCreatesAdjacentRubble life
    replaceAdjacentRubbleWithTopAtlasSite staticProgram whenProgram
    tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn
    takesLessDamage
  `.trim().split(/\s+/)),
  magic: new Set(`
    ordinary rarity
    burrowAllMinionsAndArtifactsAtTargetLandSite burrowTargetAdjacentMinion burrowTargetMinionOrArtifact cardType elements
    damageChainNearbyUnits damageEachAbovegroundMinion damageEachUnitAtLocationWithinTwoSteps
    damageRandomUnitAtLocation damageTargetUnit disableTargetMinionWithinTwoStepsUntilDamaged
    disableTargetNearbyMinionUntilNextTurn
    damageUnitsAboveAndBelowTargetSiteByManhattanDistance discardCardAsAdditionalCost
    discardSiteAsAdditionalCost
    destroyArtifactsAndAurasAtLocationWithinTwoSteps destroyMinionsAtWaterSiteWithinTwoSteps effectProgram
    destroyOwnArtifactAtLocationForAreaDamage
    destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps
    destroyTargetArtifact destroyTargetAura destroyTargetSite
    fightAllyWithAdjacentEnemy gainControlOfTargetEnemyMinionThisTurn gainControlOfTargetEnemyMinionUntilStealthLost gainControlOfTargetNearbyMinion grantAirborneToAllyThisTurn
    grantAirborneToAllyThisTurnThenDrawSpell grantChargeToAllyThisTurn grantDoubleDamageToAllyNextStrikeThisTurn grantFirstStrikeToAllyThisTurn grantLethalToAllyThisTurn
    grantLethalToAllyThisTurnThenDrawSpell grantMovementOneToAllyThisTurnThenDrawSpell grantRangedToAllyThisTurn
    grantPowerToAllyThisTurn grantPowerTwoToAllyThisTurnThenDrawSpell grantStealthToAlliedMinionsThenDrawSpell grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell grantStealthToTargetMinion grantWardToTargetMinion wardEachAlliedMinionAtTargetWaterSite wardNearbyMinionOrSite healController healTargetMinion banishDemonAndUndeadMinionsAtLocationWithinTwoSteps killMortalMinionsAtLocationWithinTwoSteps killTargetMinion killTargetWoundedMinion leapAttackAlly drawSites drawSiteThenMayPlayLandSite drawSiteThenMayPlayWaterSite drawSpells
    alsoCastBy castFromCemeteryThenBanished lureEnemyMinionOneStepCloser manaCost millSites millSpells payLifeAsAdditionalCost returnMinionFromOwnCemetery returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell
    returnTargetArtifactFromOwnCemetery returnTargetAuraFromOwnCemetery returnTargetMagicFromOwnCemetery
    returnTargetArtifactToOwnerHand
    returnTargetAuraToOwnerHand
    returnTargetMinionToOwnerHand returnTargetSiteFromOwnCemetery returnTargetSiteToOwnerHand
    silenceAndTapNearbyMinionThenMayDrawSpell allyStrikesEachEnemyAtItsLocation allySubmergesTargetNearbyMinion allyTakesUpToTwoSteps submergeTargetMinion
    summonRandomMinionFromAnyCemetery summonTokenToAlliedMinionThenDrawSpell summonTokenToEachControlledSiteBorderingEnemySite
    tapTargetMinion targetNearby targetPlayerDiscardsCards targetPlayerDrawsSites targetPlayerDrawsSpells targetPlayerGainsLife targetPlayerLosesLife teleportAllyToTargetSite
    teleportNearbyAllyThenDrawCard teleportTargetMinionArtifactOrAuraOneDiagonal thresholds untapTargetMinion untapTargetMinionAfterDamage
  `.trim().split(/\s+/)),
  minion: new Set(`
    activatedProgram afterSurvivingDamageProgram atEntersPlaceProgram disabledUnlessAdjacentAlliedSpellcaster airborne atEndOfControllerTurnControllerGainsLife atEndOfControllerTurnControllerLosesLife atEndOfControllerTurnDamageEachOtherUnitHere atEndOfControllerTurnProgram atStartOfControllerTurnProgram atStartOfControllerTurnControllerGainsLife atStartOfControllerTurnControllerGainsMana atStartOfControllerTurnControllerLosesLife atStartOfControllerTurnDamageEachOtherUnitHere atStartOfControllerTurnDrawSites atStartOfControllerTurnDrawSpells atStartOfControllerTurnLureNearbyEnemyMinion atStartOfControllerTurnMillSites atStartOfControllerTurnMillSpells atStartOfControllerTurnTeleportToRandomSiteOrVoid attack burrowing cardType
    cannotAttackSites cannotDefend cannotDefendOrIntercept
    charge connectsSides connectsTopBottom projectilesConnectTopBottom untapsAtFirstDamageEachTurn isBear mayCarry picksUpCarriedArtifactsCosting castPlace castFromCemetery nameWords alsoArtifact occupiesOuterSquares cannotBeDisabled cannotBeImmobilized sealsRealmEdges collectionMark excessAttackDamageHitsSite disablesRestingMinionsHereAndAhead turnsFromHand nearbyAlliesUnaffectedBySites cannotBeForciblyMoved atLeavesSiteDamageEachUnitThere deathriteDamageEachUnitHere deathriteDrawSite deathriteDrawSpells deathriteHeal deathriteMillSites deathriteMillSpells deathriteProgram
    deathriteLoseLifePerNearbySiteControlled defense discardRandomCardInsteadOfMana
    discardSpellToDamageRandomOtherUnitHere diesAtEndOfControllerTurn enemiesMustAttackThisIfAble genesisDamageEachOtherUnitHere
    genesisDisableSelfUntilDamaged genesisDrawSite genesisDrawSpells genesisEachPlayerControlledByPreviousPlayerNextTurn genesisGainControlOfTappedMinionsHereUntilThisLeaves genesisHealController
    genesisLoseControllerLife genesisMayDamageTargetAdjacentUnit genesisProgram genesisStrikeEachEnemyHere genesisUntapAdjacentAllies
    gainsPowerRangedAndSpellcasterAtopTower gainsStealthAtEndOfTurn
    entersCarrying gainsStealthAtEndOfTurnIfNoEnemiesNearby immobile lanceCount landbound outerbound lethal healsControllerForStrikeDamage elements subtypes
    manaCost mayRangedStrikeOnceDuringBasicMovement mayStepAfterRangedStrike demon mortal undead movementBonus rangedSteps
    movesOnlyForward movesOnlySideways mustAttackAUnitIfAble
    cannotBeTargetedByMagic mustBeCastAwayFromAllies mustBeCastBurrowed mustBeCastSubmerged mustBeCastToOuterColumn mustBeCastToWaterSite
    nearbyAvatarsMayDiscardCardToGainControlOfThis nearbyDamagePrevention nearbyEnemiesPermanentlyLoseStealth occupiesSquareArea ordinary rarity otherControlledMortalsPowerBonus
    otherNearbyAlliesPowerBonus staticProgram whenProgram lentProgram preventsDamageFrom preventsDamageFromUnitsWithPowerAtLeast provides ranged
    sacrificeMinionAtSummoningLocationForManaDiscount shootsDragProjectile siteProvidesNoThreshold
    spellcaster spellcasterElements stealth strikesFirstWhileAttacking strikesFirstWhileDefending submerge summonToAnySite
    tapToDamageEachUnitAtAdjacentLocation tapToShootProjectileDamage tapForMana takesLessDamage thresholds token form
    doesNotUntapDuringControllersStartPhase untapsAtEndOfControllerTurn voidwalk ward waterbound
  `.trim().split(/\s+/)),
  site: new Set(`
    activatedProgram atEndOfControllerTurnProgram atStartOfControllerTurnProgram trap
    airborneMinionsAtopMoveFreelyAway blocksGroundMinionEntryWhileMinionAtop
    cannotBeMovedDestroyedOrModified cardType connectsBurrowedAllies elements siteAffinity
    flyToNearbyVoidOncePerTurnAtAirThreshold
    genesisDiscardTopSpells genesisDrawSpellPerAdjacentSameCard genesisCastMinionsUpToPowerTwoToAnySiteThisTurn genesisEnemiesLoseStealth
    genesisGainMana genesisGainManaIfOnlyControlledCopy genesisGainManaPerSite genesisHealNearbyAvatars
    genesisImmobilizeNearbyUntilNextTurn genesisMayBottomNextSpell genesisPayOneManaToSummonToken
    genesisProgram genesisReorderNextSpells
    isRiver isTower ordinary ordinaryMinionManaDiscount evensAffinity playProgram rangedUnitsHereRangeBonus sacrificeToDestroyNearbySite staticProgram whenProgram lentProgram ward subtypes
    siteEntryEffect siteEntryUsage
    minionsHereGainVoidwalkUntilLeavingVoid disabledHereUntilLeaving
    preventsUnitsWithPowerAtLeastFromEntering uniqueOrLegendary rarity
  `.trim().split(/\s+/)),
} satisfies Readonly<Record<GameCardDefinition['cardType'], ReadonlySet<string>>>;

function rejectUnknownCardFields(card: GameCardDefinition, path: string): void {
  const fields = SUPPORTED_CARD_FIELDS[card.cardType as keyof typeof SUPPORTED_CARD_FIELDS];
  if (!fields) throw new RangeError(`${path}.cardType is unsupported`);
  const unknown = Object.keys(card).find((field) => !fields.has(field));
  if (unknown) throw new RangeError(`${path}.${unknown} is unsupported`);
}

const EFFECT_FIELDS = {
  'banish': ['recipients'],
  'bind-unit-set': ['id', 'query'],
  'carry-forward': ['disables'],
  'cast-from-collection': ['card', 'requires'],
  'choose-direction': ['another', 'lengthways', 'sideways'],
  'shift-rows': [],
  'snowball': [],
  'snowfall': ['amount', 'disables'],
  'choose-location': ['relation'],
  'choose-site': ['area'],
  'choose-unit': ['alliedOnly', 'excludeSource', 'from', 'kind', 'only', 'optional', 'orDisabledEnemy', 'ordinary', 'relation', 'subtype', 'targets'],
  'conjure-token': ['count', 'destination', 'placement', 'token'],
  'damage': ['amount', 'disables', 'recipients'],
  'damage-grid': ['anchor', 'atSites', 'disables', 'excludeCaster', 'oneSided', 'squares'],
  'damage-wave': ['amounts'],
  'destroy': ['recipients'],
  'disable': ['duration', 'recipients', 'swallows'],
  'draw': ['count', 'from', 'zone'],
  'draw-card': ['count'],
  'draw-held-spell': [],
  'draw-or-play-site': [],
  'flood-site': ['duration', 'site'],
  'flood-sites': ['duration', 'sites'],
  'give-stealth': ['recipients'],
  'give-ward': ['recipients'],
  'grant': ['amount', 'duration', 'modifier', 'recipients'],
  'heal': ['amount', 'who'],
  'heal-units': ['amount', 'recipients'],
  'if': ['condition', 'then'],
  'lose-life': ['amount', 'who'],
  'may': ['then'],
  'mill': ['count', 'who', 'zone'],
  'place-rubble': ['at', 'flooded'],
  'projectile': ['amount', 'element', 'optionalDamage', 'piercing', 'range'],
  'pull': ['recipients', 'through', 'toward'],
  'skip-next-untap': ['recipients'],
  'push': ['recipients'],
  'slide': ['recipients'],
  'strike-own-site': ['striker'],
  'ward-source-site': [],
  'emerge': [],
  'fire-trail': ['amount', 'recipients'],
  'rearrange-area': [],
  'burrow-area': [],
  'step': ['layer', 'recipients', 'within'],
  'strike': ['die', 'recipients', 'striker'],
  'submerge': ['recipients'],
  'suppress-sites': ['duration', 'how', 'sites'],
  'destroy-cards': ['recipients'],
  'raise-damage-nearby': ['amount'],
  'link-sites': ['controller', 'sites'],
  'break-wards-nearby': [],
  'special': ['what'],
  'bring-in-card': ['at'],
  'cast-card': ['atSource', 'bySource', 'cards', 'from', 'thenBanished'],
  'choose-card': ['byOpponent', 'cards', 'from', 'optional'],
  'move-card': ['to'],
  'damage-source-site': ['amount'],
  'raise-costs-next-turn': ['amount'],
  'provide-affinity': ['elements'],
  'teleport-source': ['to'],
  'reactivate-genesis': ['subtype'],
  'use-trap-again': ['discount'],
  'cast-marked-from-collection': ['subtype'],
  'pull-apart': ['rubbleDamage'],
  'shield-nearby': [],
  'roll-from-collection': ['card'],
  'replace-sites': ['sites'],
  'return-to-hand': ['recipients'],
  'sacrifice-site': ['site'],
  'play-top-site': ['site'],
  'surface': ['recipients'],
  'summon-token': ['controller', 'count', 'destination', 'token'],
  'swap-sites': ['site'],
  'tap': ['recipients'],
  'teleport': ['destination', 'recipients'],
  'throw': ['recipients', 'site'],
  'transform-self': ['form'],
  'untap': ['recipients'],
} satisfies Readonly<Record<EffectProgramEffect['op'], readonly string[]>>;

/** Validate only the caster flag; the existing validators own all other fields. */
function validateCasterExclusion(
  value: unknown, path: string, hasSpellcaster: boolean, cohorts: readonly unknown[],
): void {
  if (value === null || typeof value !== 'object') return;
  if (Array.isArray(value)) {
    value.forEach((item, index) => validateCasterExclusion(item, `${path}[${index}]`, hasSpellcaster, cohorts));
    return;
  }
  const object = value as Record<string, unknown>;
  if ('excludeCaster' in object) {
    if (!cohorts.includes(object) && object.op !== 'damage-grid') throw new RangeError(`${path}.excludeCaster is unsupported`);
    if (typeof object.excludeCaster !== 'boolean') {
      throw new RangeError(`${path}.excludeCaster must be a boolean`);
    }
    if (object.excludeCaster && (!hasSpellcaster || object.excludeSource === true)) {
      throw new RangeError(`${path}.excludeCaster requires a Magic spellcaster and cannot combine with excludeSource`);
    }
  }
  Object.entries(object).forEach(([key, child]) =>
    validateCasterExclusion(child, `${path}.${key}`, hasSpellcaster, cohorts));
}

function validateDamageGrid(squares: unknown, directed: boolean, oneSided: boolean, path: string): void {
  if (!Array.isArray(squares) || squares.length < 1 || squares.length > 81) {
    throw new RangeError(`${path} must list 1-81 squares`);
  }
  const amounts = new Map<string, number>();
  const within = (value: unknown, low: number, high: number): value is number =>
    typeof value === 'number' && Number.isInteger(value) && value >= low && value <= high;
  const places = squares.map((square: unknown) => {
    const { amount, forward, side, ...unknown } = (square ?? {}) as Record<string, unknown>;
    if (Object.keys(unknown).length > 0 || !within(amount, 1, 255)
      || !within(forward, -4, 4) || !within(side, -4, 4)) {
      throw new RangeError(`${path} needs an amount of 1-255 at most 4 squares away`);
    }
    const key = `${forward},${side}`;
    if (amounts.has(key)) throw new RangeError(`${path} must not repeat a square`);
    amounts.set(key, amount);
    return { amount, forward, side };
  });
  if (!oneSided && places.some(({ amount, forward, side }) =>
    amounts.get(`${forward},${0 - side}`) !== amount)) {
    throw new RangeError(`${path} must be the same on its left and right`);
  }
  if (!directed && places.some(({ amount, forward, side }) =>
    amounts.get(`${side},${forward}`) !== amount)) {
    throw new RangeError(`${path} must look the same from every side unless it starts at the shot`);
  }
}

/** Whether the value names recipients at all; what each word needs is checked with its operation. */
function isEffectRecipients(value: unknown): boolean {
  if (typeof value === 'string') return ['target', 'chosen', 'bearer', 'source'].includes(value);
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false;
  const [[word, operand] = [], ...others] = Object.entries(value);
  return others.length === 0 && ((word === 'query' && operand !== null && typeof operand === 'object'
    && !Array.isArray(operand) && 'area' in operand) || word === 'bound');
}

/** Mirrors the Rust `UnitCohort`: every field and word a query for units may have. */
function validateUnitQuery(value: unknown, path: string): void {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new RangeError(`${path} must be an object`);
  }
  const query = value as Record<string, unknown>;
  const refuse = (field: string): never => {
    throw new RangeError(`${path}.${field} is unsupported`);
  };
  const extra = Object.keys(query).find((key) => !['area', 'controller', 'disabled', 'excludeCaster', 'excludeSource',
    'kind', 'orSubtype', 'relation', 'subtype', 'untapped', 'withoutKeyword'].includes(key));
  if (extra !== undefined) refuse(extra);
  const onlyField = (part: unknown, field: string): part is Record<string, unknown> =>
    part !== null && typeof part === 'object' && !Array.isArray(part)
    && Object.keys(part).every((key) => key === field);
  const { area, controller, excludeSource, kind, relation } = query;
  if (typeof area === 'string') {
    if (!['source', 'location', 'chosen-site', 'source-body-of-water', 'sites-near-source', 'others-near-chosen', 'impact'].includes(area)) {
      refuse('area');
    }
  } else if (!onlyField(area, 'realm') || !onlyField(area.realm, 'region')
    || (area.realm.region != null
      && !['surface', 'underground', 'underwater', 'void'].includes(area.realm.region as string))) {
    refuse('area');
  }
  if (kind != null && kind !== 'minion' && kind !== 'avatar') refuse('kind');
  if (controller !== undefined && !['any', 'allied', 'enemy'].includes(controller as string)) {
    refuse('controller');
  }
  if (excludeSource !== undefined && typeof excludeSource !== 'boolean') refuse('excludeSource');
  if (query.untapped !== undefined && query.untapped !== true) refuse('untapped');
  if (query.disabled !== undefined && (query.disabled !== true || kind !== 'minion')) refuse('disabled');
  if (relation != null && !['anywhere', 'nearby', 'adjacent', 'adjacent-sites', 'source-site', 'source-rivers'].includes(relation as string)
    && !(onlyField(relation, 'measured') && Number.isInteger(relation.measured)
      && (relation.measured as number) >= 1 && (relation.measured as number) <= 255)) {
    refuse('relation');
  }
  for (const field of ['subtype', 'orSubtype'] as const) {
    const name = query[field];
    if (name == null) continue;
    if (typeof name !== 'string' || name.length < 1 || new TextEncoder().encode(name).length > 32) {
      refuse(field);
    }
    if (kind !== 'minion' || query.subtype == null) refuse(field);
  }
}

const RARITIES: readonly CardRarity[] = ['ordinary', 'exceptional', 'elite', 'unique'];

/** 1-8 elements, each once per threshold. */
function elementList(list: unknown): boolean {
  return Array.isArray(list) && list.length >= 1 && list.length <= 8
    && list.every((element) => ['air', 'earth', 'fire', 'water'].includes(element as string));
}

/** Whether executing the operation asks where the source is at that moment, as the Rust engine reads it. */
function needsSourceLocation(effect: Record<string, unknown>): boolean {
  const inner = (part: unknown, key: string): unknown =>
    part !== null && typeof part === 'object' ? (part as Record<string, unknown>)[key] : undefined;
  const areas = [effect.query, inner(effect.recipients, 'query'), inner(effect.amount, 'count'),
    inner(inner(effect.condition, 'exists'), 'query')].map((query) => inner(query, 'area'));
  if (areas.some((area) => area === 'source' || area === 'source-body-of-water'
    || area === 'sites-near-source' || area === 'near-source')) return true;
  switch (effect.op) {
    case 'choose-direction': case 'choose-site': case 'projectile': case 'teleport':
    case 'special': case 'damage-source-site': case 'swap-sites': case 'carry-forward': case 'transform-self': case 'place-rubble': return true;
    case 'choose-location': return effect.relation !== 'anywhere';
    case 'choose-unit': return effect.relation !== 'anywhere' && effect.from !== 'target';
    case 'damage-grid': return effect.anchor === 'shot-origin' || effect.anchor === 'source';
    case 'conjure-token': return effect.placement !== 'carried' && effect.destination === 'source';
    case 'summon-token':
      return effect.destination === 'source' || effect.destination === 'each-adjacent-to-source'
        || effect.destination === 'each-bordering-source';
    default: return false;
  }
}

function isSubtypeName(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && Buffer.byteLength(value, 'utf8') <= 32;
}

function validateNameWords(words: unknown, path: string): void {
  if (words === undefined) return;
  if (!Array.isArray(words) || words.length < 1 || words.length > 8 || !words.every(isValidSubtypeName)
    || words.some((word: string, index) => index > 0 && Buffer.compare(Buffer.from(words[index - 1] as string), Buffer.from(word)) >= 0)) {
    throw new RangeError(`${path} must be 1-8 unique words in sorted order`);
  }
}

/** Every operation that can hold a site query makes its admission decision here. */
function checkSiteQueries(effect: EffectProgramEffect | StaticEffect, path: string): void {
  const record = (value: unknown): Record<string, unknown> =>
    value !== null && typeof value === 'object' && !Array.isArray(value)
      ? value as Record<string, unknown> : {};
  const queries: unknown[] = [];
  switch (effect.op) {
    case 'summon-token': case 'conjure-token': {
      const destination = record(effect.destination);
      for (const key of ['choose-site', 'each-site']) {
        if (Object.hasOwn(destination, key)) queries.push(destination[key]);
      }
      break;
    }
    case 'damage': case 'lose-life': case 'projectile': {
      const amount = record(effect.amount);
      if (Object.hasOwn(amount, 'sites')) queries.push(amount.sites);
      break;
    }
    case 'mod-power': {
      const per = record(effect.per);
      if (Object.hasOwn(per, 'sites')) queries.push(per.sites);
      break;
    }
    case 'untap': case 'tap': case 'skip-next-untap': case 'heal': case 'heal-units':
    case 'mill': case 'banish': case 'destroy': case 'draw': case 'choose-direction':
    case 'strike': case 'pull': case 'damage-grid': case 'choose-location': case 'choose-site':
    case 'flood-site': case 'flood-sites': case 'destroy-cards': case 'return-to-hand':
    case 'sacrifice-site': case 'play-top-site': case 'submerge': case 'surface': case 'choose-unit': case 'grant': case 'draw-card':
    case 'if': case 'may': case 'teleport': case 'bind-unit-set': case 'give-stealth': case 'give-ward': case 'ward-source-site':
    case 'disable': case 'no-power': case 'grant-ranged': case 'mod-movement': case 'grant-keyword': case 'gain-control': case 'prevent-damage':
    case 'flood': case 'replace-damage': case 'cannot': case 'sites-cannot': case 'open-sites': case 'no-crossing': case 'free-steps': case 'joined-edges': case 'linked-to-void': case 'step':
    case 'lose-power': case 'lose-keyword': case 'strip-mark': case 'suppress': case 'suppress-site': case 'break-wards-nearby': case 'special': case 'bring-in-card': case 'cast-card': case 'choose-card': case 'move-card': case 'damage-source-site': case 'provide-affinity': case 'provide': case 'change-costs': case 'raise-costs-next-turn':
    case 'suppress-sites': case 'raise-damage-nearby': case 'link-sites': case 'teleport-source': case 'draw-or-play-site':
    case 'draw-held-spell': case 'replace-sites':
    case 'throw': case 'swap-sites': case 'carry-forward': case 'damage-wave':
    case 'shift-rows': case 'snowball': case 'snowfall':
    case 'strike-own-site': case 'slide': case 'push': case 'fire-trail': case 'emerge': case 'rearrange-area': case 'burrow-area':
    case 'pull-apart': case 'cast-marked-from-collection': case 'shield-nearby': case 'use-trap-again': case 'reactivate-genesis': case 'cast-from-collection': case 'roll-from-collection': case 'transform-self': case 'place-rubble': return;
    default: {
      const exhaustive: never = effect;
      throw new RangeError(`${path} unsupported operation ${String(exhaustive)}`);
    }
  }
  for (const value of queries) {
    const query = record(value);
    if (value === null || typeof value !== 'object' || Array.isArray(value)
      || Object.keys(query).some((key) => !['area', 'controller', 'adjacentTo'].includes(key))
      || !['realm', 'near-controller-avatar', 'near-source'].includes(query.area as string)
      || !['any', 'allied', 'enemy'].includes(query.controller as string)) {
      throw new RangeError(`${path} invalid site query`);
    }
    if (Object.hasOwn(query, 'adjacentTo')) {
      if (query.adjacentTo !== 'water') throw new RangeError(`${path}.adjacentTo must be water`);
      throw new RangeError(`${path}.adjacentTo is not admitted by this operation`);
    }
  }
}

function validateEffectProgram(
  program: unknown,
  path: string,
  banished?: GameElement,
  entry?: 'magic' | 'genesis' | 'site-genesis' | 'turn-start' | 'turn-end'
    | 'site-turn-start' | 'site-turn-end' | 'activated' | 'site-activated' | 'deathrite' | 'survived-damage' | 'enters-place',
  hasSpellcaster = false,
): asserts program is EffectProgram {
  if (program === null || typeof program !== 'object' || Array.isArray(program)) {
    throw new RangeError(`${path} must be an object`);
  }
  const candidate = program as Record<string, unknown>;
  const unknownProgramField = Object.keys(candidate)
    .find((key) => key !== 'effects' && key !== 'optionalSelection' && key !== 'selection');
  if (unknownProgramField) throw new RangeError(`${path}.${unknownProgramField} is unsupported`);
  if (!Array.isArray(candidate.effects)) throw new RangeError(`${path}.effects must be an array`);
  if (candidate.effects.length < 1 || candidate.effects.length > 64) {
    throw new RangeError(`${path}.effects must contain 1-64 operations`);
  }
  validateCasterExclusion(candidate.selection, `${path}.selection`, false, []);
  if (candidate.optionalSelection !== undefined && typeof candidate.optionalSelection !== 'boolean') {
    throw new RangeError(`${path}.optionalSelection must be boolean`);
  }
  if (candidate.optionalSelection === true && candidate.selection == null) {
    throw new RangeError(`${path}.optionalSelection requires a selection`);
  }
  if (candidate.optionalSelection === true && entry === 'magic') {
    throw new RangeError(`${path}.optionalSelection is unsupported for Magic programs`);
  }
  if (candidate.selection !== undefined && candidate.selection !== null) {
    const selection = candidate.selection;
    if (selection === null || typeof selection !== 'object' || Array.isArray(selection)) {
      throw new RangeError(`${path}.selection must be an object`);
    }
    const value = selection as Record<string, unknown>;
    if (value.kind === 'site' && entry !== 'site-genesis' && !hasSpellcaster
      && (entry !== 'genesis' || !Array.isArray(candidate.effects)
        || !candidate.effects.every((effect) => (effect as { op?: unknown } | null)?.op === 'suppress-sites'))) {
      throw new RangeError(`${path}.selection site is supported only for site Genesis and Magic programs`);
    }
    if (value.kind === 'site' && value.terrain != null
      && (value.terrain !== 'water' || !hasSpellcaster)) {
      throw new RangeError(`${path}.selection.terrain is unsupported`);
    }
    if (value.kind === 'minion-or-artifact' && entry !== 'magic') {
      throw new RangeError(`${path}.selection minion-or-artifact is supported only for Magic programs`);
    }
    if (value.kind !== 'unit' && value.kind !== 'location' && value.kind !== 'site'
      && value.kind !== 'minion-or-artifact') {
      throw new RangeError(`${path}.selection.kind is unsupported`);
    }
    const unknownSelectionField = Object.keys(value).find((key) =>
      key !== 'kind' && key !== 'relation'
      && !((key === 'unitKind' || key === 'controller' || key === 'power' || key === 'excludeSource' || key === 'subtype') && value.kind === 'unit')
      && !(key === 'orImmobile' && value.kind === 'unit')
      && !(key === 'disabled' && (value.kind === 'unit' || value.kind === 'minion-or-artifact'))
      && !(key === 'terrain' && value.kind === 'site')
      && !(key === 'orNear' && value.kind === 'location'));
    if (unknownSelectionField) {
      throw new RangeError(`${path}.selection.${unknownSelectionField} is unsupported`);
    }
    if (value.excludeSource !== undefined) {
      if (typeof value.excludeSource !== 'boolean') {
        throw new RangeError(`${path}.selection.excludeSource must be a boolean`);
      }
      if (value.excludeSource && (hasSpellcaster || entry === 'site-genesis')) {
        throw new RangeError(`${path}.selection.excludeSource requires a realm unit source`);
      }
    }
    if (value.disabled !== undefined) {
      if (value.disabled !== true) throw new RangeError(`${path}.selection.disabled must be true when defined`);
      if (value.kind === 'unit' && value.unitKind !== 'minion') {
        throw new RangeError(`${path}.selection.disabled requires unitKind minion`);
      }
    }
    if (value.orImmobile !== undefined && (value.orImmobile !== true || value.disabled !== true)) {
      throw new RangeError(`${path}.selection.orImmobile must be true and requires disabled`);
    }
    if (value.subtype != null && (value.unitKind !== 'minion' || !isSubtypeName(value.subtype))) {
      throw new RangeError(`${path}.selection.subtype requires unitKind minion and a name of 1-32 bytes`);
    }
    if (value.controller !== undefined && value.controller !== 'enemy' && value.controller !== 'allied') {
      throw new RangeError(`${path}.selection.controller must be enemy or allied when defined`);
    }
    if (value.power !== undefined) {
      if (value.power !== 'less-than-source') {
        throw new RangeError(`${path}.selection.power is unsupported`);
      }
      if (value.unitKind !== 'minion') {
        throw new RangeError(`${path}.selection.power requires unitKind minion`);
      }
      if (entry === 'site-genesis') throw new RangeError(`${path}.selection.power requires a unit source`);
    }
    if (Object.hasOwn(value, 'orNear')) {
      if (entry !== 'magic') throw new RangeError(`${path}.selection.orNear requires a Magic program`);
      const filter = value.orNear;
      if (filter === null || typeof filter !== 'object' || Array.isArray(filter)) {
        throw new RangeError(`${path}.selection.orNear must be an object`);
      }
      const anchor = filter as Record<string, unknown>;
      if (Object.keys(anchor).some((key) => !['kind', 'controller', 'subtype'].includes(key))
        || anchor.kind !== 'minion' || anchor.controller !== 'allied'
        || typeof anchor.subtype !== 'string' || anchor.subtype.length === 0
        || Buffer.byteLength(anchor.subtype, 'utf8') > 32 || value.relation !== 'nearby') {
        throw new RangeError(`${path}.selection.orNear requires nearby and an allied minion subtype`);
      }
    }
    const relation = value.relation;
    const throughWater = (value.kind === 'unit' || value.kind === 'site') && relation === 'source-body-of-water';
    if (throughWater && entry !== 'site-genesis') {
      throw new RangeError(
        `${path}.selection source-body-of-water is supported only for site Genesis programs`,
      );
    }
    const everyLevel = namesLevels(entry) && (value.kind === 'location'
      ? relation === 'adjacent-sites' || relation === 'bordering-sites' || relation === 'source-site'
      : relation === 'adjacent-sites' || relation === 'source-site' || relation === 'source-rivers');
    const sameSquare = relation === 'here' && value.kind === 'unit' && (entry === 'genesis' || entry === 'activated' || entry === 'magic');
    if (!throughWater && !everyLevel && !sameSquare && relation !== 'anywhere' && relation !== 'nearby' && relation !== 'adjacent'
      && (relation === null
        || typeof relation !== 'object'
        || Array.isArray(relation)
        || typeof (relation as Record<string, unknown>).measured !== 'number')) {
      throw new RangeError(`${path}.selection.relation is unsupported`);
    }
    if (relation !== null && typeof relation === 'object') {
      const { measured } = relation as { measured: number };
      if (Object.keys(relation).length !== 1 || !Number.isInteger(measured) || measured < 1 || measured > 255) {
        throw new RangeError(`${path}.selection.relation must measure 1-255`);
      }
    }
  }
  const boundQueries = new Map<unknown, unknown>();
  let mayHaveKilledSource = false;
  let hasLocationChoice = false;
  let hasDirectionChoice = false;
  let hasArea = false;
  let hasImpact = false;
  let hasSiteChoice = false;
  let guardedUntil = 0;
  let guardIsIf = false;
  let declaredUntil = 0;
  let chosenKind: unknown;
  let hasUnitChoice = false;
  const boundKinds = new Map<unknown, unknown>();
  const asksWhetherDeclared = (candidate.effects as readonly unknown[]).some((effect) => {
    const condition = (effect as Record<string, unknown> | null)?.condition;
    return condition !== null && typeof condition === 'object' && 'target-declared' in condition;
  });
  const validateBindingId = (id: unknown, idPath: string): void => {
    if (typeof id !== 'number' || !Number.isInteger(id) || id < 0 || id > 255) {
      throw new RangeError(`${idPath} must be an integer from 0 to 255`);
    }
  };
  const effects: readonly unknown[] = candidate.effects;
  effects.forEach((effect, index) => {
    const effectPath = `${path}.effects[${index}]`;
    if (effect === null || typeof effect !== 'object' || Array.isArray(effect)) {
      throw new RangeError(`${effectPath} must be an object`);
    }
    const value = effect as Record<string, unknown>;
    if (typeof value.op !== 'string') throw new RangeError(`${effectPath}.op must be a string`);
    const fields = EFFECT_FIELDS[value.op as keyof typeof EFFECT_FIELDS] as readonly string[] | undefined;
    if (!fields || !Object.hasOwn(EFFECT_FIELDS, value.op)) {
      if (value.op === 'grant-this-turn') {
        throw new RangeError(`${effectPath}.op grant-this-turn is obsolete; use grant`);
      }
      throw new RangeError(`${effectPath}.op is unsupported`);
    }
    checkSiteQueries(value as EffectProgramEffect, effectPath);
    const member = (object: unknown, key: string): unknown =>
      object !== null && typeof object === 'object' && !Array.isArray(object)
        ? (object as Record<string, unknown>)[key] : undefined;
    validateCasterExclusion(value, effectPath, hasSpellcaster, [
      fields.includes('recipients') ? member(value.recipients, 'query') : undefined,
      value.op === 'bind-unit-set' ? value.query : undefined,
      value.op === 'damage' ? member(value.amount, 'count') : undefined,
      value.op === 'if' ? member(member(value.condition, 'exists'), 'query') : undefined,
    ]);
    const unknownField = Object.keys(value).find((key) => key !== 'op' && !fields.includes(key));
    if (unknownField) throw new RangeError(`${effectPath}.${unknownField} is unsupported`);
    if (fields.includes('recipients') && !isEffectRecipients(value.recipients)) {
      throw new RangeError(`${effectPath}.recipients is unsupported`);
    }
    for (const [query, at] of [
      // Submerging asks for minions and artifacts together and checks its own query.
      [value.op === 'submerge' || value.op === 'destroy-cards' ? undefined : member(value.recipients, 'query'), 'recipients.query'],
      [value.op === 'bind-unit-set' ? value.query : undefined, 'query'],
      [member(value.amount, 'count'), 'amount.count'],
      [value.op === 'if' ? member(member(value.condition, 'exists'), 'query') : undefined,
        'condition.exists.query'],
      [value.op === 'if' ? member(member(value.condition, 'total-power'), 'query') : undefined,
        'condition.total-power.query'],
    ] as const) {
      if (query === undefined) continue;
      validateUnitQuery(query, `${effectPath}.${at}`);
      if (hasSpellcaster && member(candidate.selection, 'kind') === 'site' && member(query, 'excludeSource') === true) {
        throw new RangeError(`${effectPath}.${at}.excludeSource requires a realm unit source`);
      }
    }
    if (value.op === 'damage' && typeof value.amount === 'number'
      && (!Number.isInteger(value.amount) || value.amount < 1 || value.amount > 255)) {
      throw new RangeError(`${effectPath}.amount must be an integer from 1 to 255`);
    }
    // A program ends at an `advance` if the source is gone.
    if (value.op === 'special' && value.what === 'advance') mayHaveKilledSource = false;
    if (mayHaveKilledSource && needsSourceLocation(value)) {
      throw new RangeError(`${effectPath} needs the source's location after a destroy or strike`);
    }
    if (value.op === 'destroy' || value.op === 'destroy-cards' || value.op === 'strike') mayHaveKilledSource = true;
    if (effects.slice(0, index).some((earlier) => (earlier as Record<string, unknown>).op === 'surface')
      && needsSourceLocation(value) && !(value.op === 'strike' && value.striker === 'source')) {
      throw new RangeError(`${effectPath} needs the source's location after a surface`);
    }
    if (value.amount !== null && typeof value.amount === 'object' && 'banishedThreshold' in value.amount) {
      const { banishedThreshold, ...unknown } = value.amount as Record<string, unknown>;
      if (Object.keys(unknown).length > 0 || (value.op !== 'damage' && value.op !== 'lose-life' && value.op !== 'projectile')) {
        throw new RangeError(`${effectPath}.amount is unsupported`);
      }
      if (banished === undefined || banishedThreshold !== banished) {
        throw new RangeError(`${effectPath}.amount reads cards that the cost does not banish`);
      }
    }
    const record = (part: unknown): Record<string, unknown> =>
      part !== null && typeof part === 'object' ? part as Record<string, unknown> : {};
    const queries = [value.query, record(value.recipients).query, record(value.amount).count,
      record(record(value.condition).exists).query].map(record);
    for (const query of queries) {
      if (query.withoutKeyword == null) continue;
      if (query.withoutKeyword !== 'submerge' || query.kind !== 'minion') {
        throw new RangeError(`${effectPath} withoutKeyword must be submerge on a minion query`);
      }
    }
    if (value.op === 'skip-next-untap'
      && !(value.recipients === 'target' && record(candidate.selection).unitKind === 'minion')) {
      const { bound } = record(value.recipients);
      const group = bound === undefined ? record(value.recipients).query : boundQueries.get(bound);
      if (group === undefined || group === null) {
        throw new RangeError(`${effectPath}.recipients must be a group for a skipped untap`);
      }
      const { area, kind } = record(group);
      if (kind !== 'minion') {
        throw new RangeError(`${effectPath}.recipients requires a minion-only recipient`);
      }
      if (typeof area === 'string'
        ? !['source', 'location', 'chosen-site', 'source-body-of-water', 'sites-near-source', 'impact'].includes(area)
        : record(area).realm === undefined || record(area).realm === null) {
        throw new RangeError(`${effectPath}.recipients.query.area is unsupported`);
      }
    }
    if (value.op === 'bind-unit-set') {
      if (boundQueries.has(value.id)) throw new RangeError(`${effectPath}.id repeats a bound set`);
      boundQueries.set(value.id, value.query);
    }
    if (value.op === 'bind-unit-set') {
      validateBindingId(value.id, `${effectPath}.id`);
      if (value.query === null || typeof value.query !== 'object' || Array.isArray(value.query)) {
        throw new RangeError(`${effectPath}.query must be an object`);
      }
      const unknown = Object.keys(value).find((key) => key !== 'op' && key !== 'id' && key !== 'query');
      if (unknown) throw new RangeError(`${effectPath}.${unknown} is unsupported`);
    }
    if (value.recipients !== null && typeof value.recipients === 'object'
      && !Array.isArray(value.recipients) && 'bound' in value.recipients) {
      const recipients = value.recipients as Record<string, unknown>;
      if (Object.keys(recipients).length !== 1) {
        throw new RangeError(`${effectPath}.recipients bound set has unsupported fields`);
      }
      validateBindingId(recipients.bound, `${effectPath}.recipients.bound`);
    }
    if (value.op === 'draw-card' && value.count !== undefined && (typeof value.count !== 'number'
      || !Number.isInteger(value.count) || value.count < 1 || value.count > 32)) {
      throw new RangeError(`${effectPath}.count must be 1-32`);
    }
    if (value.op === 'draw' && value.from !== undefined
      && value.from !== 'top' && value.from !== 'bottom') {
      throw new RangeError(`${effectPath}.from must be top or bottom`);
    }
    if (index < guardedUntil && ['bind-unit-set', 'choose-direction', 'choose-location', 'choose-unit',
      'if', 'may', 'projectile'].includes(value.op) && !(value.op === 'may' && guardIsIf
      // A condition may skip a whole `may`, with all that the `may` covers.
      && index + 1 + (value.then as number) <= guardedUntil) || (index < guardedUntil
      && value.op === 'damage-grid' && value.anchor !== 'source')) {
      throw new RangeError(`${effectPath} cannot be guarded by a condition`);
    }
    if ((value.op === 'if' || value.op === 'may') && typeof value.then === 'number') {
      guardedUntil = Math.max(guardedUntil, index + 1 + value.then);
      guardIsIf = value.op === 'if';
    }
    if (value.op === 'if' || value.op === 'may') {
      if (typeof value.then !== 'number' || !Number.isInteger(value.then) || value.then < 1
        || index + value.then >= effects.length) {
        throw new RangeError(`${effectPath}.then must cover 1 or more following operations`);
      }
    }
    if (value.op === 'choose-unit' && value.from !== undefined && value.from !== 'source') {
      const kind = record(candidate.selection).kind;
      if (value.from !== 'target' || value.relation === 'anywhere' || (kind !== 'location' && kind !== 'site')) {
        throw new RangeError(`${effectPath}.from target needs a distance from a declared location or site`);
      }
      if (!hasSpellcaster && entry !== 'activated') {
        throw new RangeError(`${effectPath}.from target is supported only for Magic and activated programs`);
      }
    }
    if (value.op === 'teleport') {
      const selection = record(candidate.selection);
      if (value.recipients !== 'target' || value.destination !== 'source') {
        throw new RangeError(`${effectPath} teleports only the target to the source`);
      }
      if (selection.kind !== 'unit' || selection.unitKind !== 'minion') {
        throw new RangeError(`${effectPath} requires a minion target`);
      }
      if (entry === 'site-genesis') throw new RangeError(`${effectPath} requires a unit source`);
    }
    const condition = record(value.condition);
    if (value.op === 'if') {
      const [key, ...others] = Object.keys(condition);
      const exists = record(condition.exists ?? condition['total-power']);
      if (others.length > 0
        || (key !== 'exists' && key !== 'total-power' && key !== 'target-declared' && key !== 'source-surfaced' && key !== 'site-chosen'
          && key !== 'site-sacrificed' && !PLAIN_CONDITIONS.has(key!))
        || (PLAIN_CONDITIONS.has(key!) && typeof condition[key!] !== 'boolean')
        || ((key === 'exists' || key === 'total-power') && (Object.keys(exists).some((field) => field !== 'atLeast' && field !== 'query')
          || !Number.isInteger(exists.atLeast) || Number(exists.atLeast) < 1 || Number(exists.atLeast) > 255
          || exists.query === null || typeof exists.query !== 'object' || Array.isArray(exists.query)))) {
        throw new RangeError(`${effectPath}.condition is unsupported`);
      }
    }
    if (value.op === 'if' && 'target-declared' in condition) {
      if (typeof condition['target-declared'] !== 'boolean' || Object.keys(condition).length !== 1) {
        throw new RangeError(`${effectPath}.condition is unsupported`);
      }
      if (candidate.optionalSelection !== true) {
        throw new RangeError(`${effectPath}.condition target-declared requires optionalSelection`);
      }
      if (condition['target-declared']) declaredUntil = guardedUntil;
    }
    if (value.op === 'if' && 'source-surfaced' in condition) {
      if (typeof condition['source-surfaced'] !== 'boolean' || Object.keys(condition).length !== 1) {
        throw new RangeError(`${effectPath}.condition is unsupported`);
      }
      if (!effects.slice(0, index).some((earlier) => record(earlier).op === 'surface')) {
        throw new RangeError(`${effectPath}.condition source-surfaced requires an earlier surface`);
      }
    }
    if (value.op === 'if' && 'site-sacrificed' in condition) {
      if (typeof condition['site-sacrificed'] !== 'boolean' || Object.keys(condition).length !== 1) {
        throw new RangeError(`${effectPath}.condition is unsupported`);
      }
      if (!effects.slice(0, index).map(record).some(({ op, site }) => op === 'sacrifice-site' && site === 'source')) {
        throw new RangeError(`${effectPath}.condition site-sacrificed requires an earlier sacrifice-site of the source's site`);
      }
    }
    if (value.op === 'if' && 'site-chosen' in condition) {
      if (typeof condition['site-chosen'] !== 'boolean' || Object.keys(condition).length !== 1) {
        throw new RangeError(`${effectPath}.condition is unsupported`);
      }
      if (!hasSiteChoice) {
        throw new RangeError(`${effectPath}.condition site-chosen requires an earlier choose-site`);
      }
    }
    if (value.op === 'return-to-hand') {
      if (entry !== 'genesis') {
        throw new RangeError(`${effectPath} return-to-hand is supported only for Genesis programs`);
      }
      if (value.recipients !== 'chosen' || chosenKind !== 'minion') {
        throw new RangeError(`${effectPath}.recipients must be a chosen minion`);
      }
    }
    if (value.op === 'sacrifice-site' && value.site === 'source') {
      if (entry !== 'genesis') throw new RangeError(`${effectPath} sacrifice-site source is supported only for Genesis programs`);
    } else if (value.op === 'sacrifice-site' || value.op === 'play-top-site') {
      const sacrifice = value.op === 'sacrifice-site';
      if (value.site !== 'chosen') throw new RangeError(`${effectPath}.site is unsupported`);
      if (entry !== (sacrifice ? 'magic' : 'genesis')) {
        throw new RangeError(`${effectPath} ${value.op} is unsupported here`);
      }
      const earlier = effects.slice(0, index).map(record);
      const chosen = sacrifice
        ? earlier.some(({ area, op }) => op === 'choose-site' && area === 'allied')
        : earlier.at(-1)?.op === 'choose-site' && earlier.at(-1)?.area === 'adjacent-rubble';
      if (!chosen) throw new RangeError(`${effectPath} requires its own choose-site before it`);
      if (!sacrifice && index + 1 !== effects.length) {
        throw new RangeError(`${effectPath} must be the last operation`);
      }
    }
    if (value.op === 'surface') {
      if (value.recipients !== 'source') throw new RangeError(`${effectPath}.recipients must be source`);
      if (entry !== 'activated') {
        throw new RangeError(`${effectPath} surface is supported only for activated programs`);
      }
    }
    if (asksWhetherDeclared && index >= declaredUntil
      && ([value.recipients, value.striker, value.destination].includes('target')
        || (value.op === 'choose-unit' && value.from === 'target'))) {
      throw new RangeError(`${effectPath} uses a target that may not have been declared`);
    }
    if (value.op === 'strike') {
      if (value.die !== undefined && (!Number.isInteger(value.die) || Number(value.die) < 2 || Number(value.die) > 20)) {
        throw new RangeError(`${effectPath}.die must have 2-20 sides`);
      }
      if (value.striker !== 'source' && value.striker !== 'target' && value.striker !== 'chosen') {
        throw new RangeError(`${effectPath}.striker must be source, target or chosen`);
      }
      if (value.striker === 'target'
        && record(candidate.selection).kind !== 'unit') {
        throw new RangeError(`${effectPath}.striker target requires unit selection`);
      }
      if (value.striker === 'chosen'
        && !effects.slice(0, index).some((earlier) => record(earlier).op === 'choose-unit')) {
        throw new RangeError(`${effectPath}.striker chosen requires a preceding choose-unit`);
      }
    } else if (value.recipients === 'source' && value.op !== 'heal-units' && value.op !== 'surface'
      && value.op !== 'step' && !(value.op === 'grant' && (['power', 'movement', 'spellcaster'].includes(value.modifier as string)))) {
      throw new RangeError(`${effectPath}.recipients source is only for a strike, a heal, a surfacing or power`);
    }
    if (value.op === 'pull') {
      if (value.toward !== 'source' && value.toward !== 'target') {
        throw new RangeError(`${effectPath}.toward must be source or target`);
      }
      if (value.through !== 'region') throw new RangeError(`${effectPath}.through must be region`);
      if (value.toward === 'target' && record(candidate.selection).kind !== 'site') {
        throw new RangeError(`${effectPath}.toward target requires site selection`);
      }
      if (value.recipients === 'target') {
        throw new RangeError(`${effectPath}.recipients target requires unit selection`);
      }
      if (value.toward === 'source' ? entry !== 'site-turn-start' : !hasSpellcaster) {
        throw new RangeError(`${effectPath} a pull toward the ${value.toward} is unsupported here`);
      }
    }
    const moves = ['magic', 'genesis', 'activated', 'site-activated', 'turn-start', 'turn-end'];
    if (value.op === 'teleport-source') {
      if (!['genesis', 'activated', 'turn-start', 'turn-end'].includes(entry as string)) {
        throw new RangeError(`${effectPath} teleport-source is supported only for programs of a unit`);
      }
      if (value.to !== 'adjacent' && value.to !== 'nearby') {
        throw new RangeError(`${effectPath}.to must be adjacent or nearby`);
      }
    }
    if (value.op === 'step') {
      if (value.layer !== 'same' && value.layer !== 'any') {
        throw new RangeError(`${effectPath}.layer must be same or any`);
      }
      const beside = record(record(value.recipients).query);
      const settled = value.within === 'closer-to-source'
        ? (entry === 'activated' || entry === 'turn-start') && value.recipients === 'target' && value.layer === 'same'
          && record(candidate.selection).kind === 'unit'
        : value.within === 'adjacent-water-site'
          ? entry === 'activated' && value.recipients === 'source' && value.layer === 'any'
            && index + 1 === effects.length
          : value.within === 'onto-target'
            ? entry === 'magic' && value.layer === 'same' && Object.keys(beside).length === 3
              && beside.area === 'location' && beside.kind === 'minion' && beside.relation === 'adjacent'
              && record(candidate.selection).kind === 'site'
            : value.within === 'anywhere' || value.within === 'anywhere-or-stay'
              ? moves.includes(entry as string)
                && !(value.recipients === 'source' && (entry === 'magic' || entry === 'site-activated'))
                && ['source', 'target', 'chosen'].includes(value.recipients as string)
              : value.within === 'away-from-source' || value.within === 'onto-source'
                ? moves.includes(entry as string) && ['target', 'chosen'].includes(value.recipients as string)
                : value.within === 'fly-to-target'
                  ? moves.includes(entry as string) && !(value.recipients === 'source' && (entry === 'magic' || entry === 'site-activated'))
                    && ['source', 'chosen'].includes(value.recipients as string)
                    && value.layer === 'any' && (record(candidate.selection).kind === 'unit'
                      || (value.recipients === 'source' && hasUnitChoice))
                  : value.within === 'body-of-water';
      if (!settled) throw new RangeError(`${effectPath} is an unsupported step`);
      if (value.within === 'body-of-water' && (value.recipients !== 'target'
        || record(candidate.selection).relation !== 'source-body-of-water')) {
        throw new RangeError(`${effectPath} step requires a target in the source's body of water`);
      }
    }
    if (value.op === 'heal-units') {
      if (entry === 'site-genesis') {
        throw new RangeError(`${effectPath} healing units is unsupported for site Genesis programs`);
      }
      if (value.recipients === 'target') {
        throw new RangeError(`${effectPath}.recipients must not be the target for a heal`);
      }
      const counts = Object.entries(record(value.amount));
      const counted = counts.length === 1 && counts[0]![1] === 'recipient'
        && (counts[0]![0] === 'bodyOfWater' || counts[0]![0] === 'damage');
      if (counted && counts[0]![0] === 'damage' && value.recipients !== 'source'
        && (value.recipients === 'chosen' ? chosenKind : 'bound' in record(value.recipients)
          ? boundKinds.get(record(value.recipients).bound)
          : record(record(value.recipients).query).kind) !== 'minion') {
        throw new RangeError(`${effectPath}.amount damage requires recipients that are minions`);
      }
      if (!counted && (typeof value.amount !== 'number' || !Number.isInteger(value.amount)
        || value.amount < 1 || value.amount > 255)) {
        throw new RangeError(`${effectPath}.amount must be 1-255, or bodyOfWater or damage of the recipient`);
      }
    }
    if (value.op === 'choose-direction') {
      if (value.another !== undefined && (typeof value.another !== 'boolean' || (value.another && !hasDirectionChoice))) {
        throw new RangeError(`${effectPath}.another requires an earlier choose-direction`);
      }
      if (value.sideways !== undefined && (typeof value.sideways !== 'boolean' || (value.sideways && value.another))) {
        throw new RangeError(`${effectPath}.sideways must be a boolean and not go with another`);
      }
      if (value.lengthways !== undefined && (typeof value.lengthways !== 'boolean'
        || (value.lengthways && (value.another || value.sideways)))) {
        throw new RangeError(`${effectPath}.lengthways must be a boolean and stand alone`);
      }
      hasDirectionChoice = true;
    }
    if (value.op === 'shift-rows' || value.op === 'snowball' || value.op === 'snowfall') {
      if (entry !== 'magic') throw new RangeError(`${effectPath} ${value.op} is supported only for Magic programs`);
      if (value.op !== 'snowfall' && !hasDirectionChoice) {
        throw new RangeError(`${effectPath} requires a preceding choose-direction`);
      }
      if (value.op === 'snowfall' && (!Number.isInteger(value.amount) || Number(value.amount) < 1
        || Number(value.amount) > 255
        || Object.hasOwn(value, 'disables') && value.disables !== 'until-your-next-turn')) {
        throw new RangeError(`${effectPath} needs an amount of 1-255 and may disable until your next turn`);
      }
    }
    if (value.op === 'damage-wave') {
      if (entry !== 'magic') throw new RangeError(`${effectPath} damage-wave is supported only for Magic programs`);
      if (!hasDirectionChoice) throw new RangeError(`${effectPath} requires a preceding choose-direction`);
      if (!Array.isArray(value.amounts) || value.amounts.length < 1 || value.amounts.length > 5
        || value.amounts.some((amount: unknown) =>
          typeof amount !== 'number' || !Number.isInteger(amount) || amount < 1 || amount > 255)) {
        throw new RangeError(`${effectPath}.amounts must be 1-5 amounts of 1-255`);
      }
    }
    if (value.op === 'rearrange-area' || value.op === 'burrow-area') {
      if (entry !== 'magic') throw new RangeError(`${effectPath} ${value.op} is supported only for Magic programs`);
      if (value.op === 'rearrange-area') hasArea = true;
      else if (!hasArea) throw new RangeError(`${effectPath} requires a preceding rearrange-area`);
    }
    if (value.op === 'emerge' && entry !== 'enters-place') throw new RangeError(`${effectPath} emerge requires an enters-place program`);
    if (value.op === 'fire-trail' && (typeof value.amount !== 'number' || !Number.isInteger(value.amount)
      || value.amount < 1 || value.amount > 255)) {
      throw new RangeError(`${effectPath}.amount must be 1-255`);
    }
    if (value.op === 'strike-own-site' || value.op === 'slide' || value.op === 'push' || value.op === 'fire-trail') {
      if (!(value.op === 'push' ? ['site-activated', 'turn-end'] : ['magic']).includes(entry as string)) {
        throw new RangeError(`${effectPath} ${value.op} is unsupported for ${entry} programs`);
      }
      const unit = value.op === 'strike-own-site' ? value.striker : value.recipients;
      if (unit !== 'chosen' || !hasUnitChoice) {
        throw new RangeError(`${effectPath} requires an earlier choose-unit`);
      }
      if (value.op === 'slide' && !hasDirectionChoice) {
        throw new RangeError(`${effectPath} requires a preceding choose-direction`);
      }
    }
    if (value.op === 'throw' || value.op === 'swap-sites' || value.op === 'carry-forward') {
      if (!['site-activated', 'activated', 'genesis'].includes(entry as string)) {
        throw new RangeError(`${effectPath} throw, swap-sites and carry-forward are supported only for site activated, activated and Genesis programs`);
      }
      if (value.op === 'carry-forward') {
        if (value.disables !== undefined && value.disables !== 'until-your-next-turn') {
          throw new RangeError(`${effectPath}.disables only supports until-your-next-turn`);
        }
      } else if (!hasSiteChoice || value.site !== 'chosen') {
        throw new RangeError(`${effectPath}.site requires an earlier choose-site`);
      }
      if (value.op === 'throw' && !(value.recipients === 'chosen' && hasUnitChoice
        || value.recipients === 'target' && record(candidate.selection).kind === 'unit')) {
        throw new RangeError(`${effectPath}.recipients requires an earlier choose-unit`);
      }
    }
    if (value.disables !== undefined && (value.op === 'damage' || value.op === 'damage-grid')) {
      if (value.disables !== 'until-your-next-turn') {
        throw new RangeError(`${effectPath}.disables only supports until-your-next-turn`);
      }
      if (entry !== 'magic' && entry !== 'genesis' && entry !== 'activated') {
        throw new RangeError(`${effectPath}.disables is supported only for Magic, Genesis and activated programs`);
      }
    }
    if (!hasImpact && queries.some((query) => query.area === 'impact')) {
      throw new RangeError(`${effectPath} query impact requires the last projectile not to pierce`);
    }
    if (value.op === 'projectile') {
      if (value.range !== undefined && (!Number.isInteger(value.range)
        || (value.range as number) < 1 || (value.range as number) > 255)) {
        throw new RangeError(`${effectPath}.range must be 1-255`);
      }
      if (!hasDirectionChoice) {
        throw new RangeError(`${effectPath} requires a preceding choose-direction`);
      }
      for (const flag of ['piercing', 'optionalDamage'] as const) {
        if (value[flag] !== undefined && typeof value[flag] !== 'boolean') {
          throw new RangeError(`${effectPath}.${flag} must be boolean`);
        }
      }
      if (value.optionalDamage === true && value.piercing !== true) {
        throw new RangeError(`${effectPath}.optionalDamage requires piercing`);
      }
      if (value.element !== undefined
        && !['air', 'earth', 'fire', 'water'].includes(value.element as string)) {
        throw new RangeError(`${effectPath}.element is unsupported`);
      }
      const listed = Array.isArray(value.amount);
      const later = (effects.slice(index + 1)).map((effect) =>
        (effect ?? {}) as Record<string, unknown>);
      const next = later.findIndex((effect) => effect.op === 'projectile');
      const damagesFromImpact = (next < 0 ? later : later.slice(0, next)).some((effect) =>
        effect.op === 'damage-grid' && effect.anchor === 'impact') || later[0]?.what === 'haul-hit';
      hasImpact = value.piercing !== true;
      if (!('amount' in value) && value.piercing !== true && !('element' in value)
        && damagesFromImpact) return;
      if (listed && value.piercing !== true) {
        throw new RangeError(`${effectPath}.amount by location requires piercing`);
      }
      const counted = 'banishedThreshold' in record(value.amount);
      const amounts: readonly unknown[] = Array.isArray(value.amount) ? value.amount : [value.amount];
      if (!counted && (amounts.length < 1 || amounts.length > 5 || amounts.some((amount) =>
        typeof amount !== 'number' || !Number.isInteger(amount) || amount < 1 || amount > 255))) {
        throw new RangeError(`${effectPath}.amount must be 1-255, or 1-5 such amounts by location`);
      }
    }
    for (const query of queries) {
      if (!namesLevels(entry) && (query.relation === 'adjacent-sites' || query.relation === 'source-site'
        || query.relation === 'source-rivers')) {
        throw new RangeError(`${effectPath} query relation is unsupported`);
      }
      if (query.area === 'source-body-of-water' && query.relation != null) {
        throw new RangeError(`${effectPath} query source-body-of-water cannot use a relation`);
      }
      if (query.area === 'sites-near-source') {
        if (query.relation != null) {
          throw new RangeError(`${effectPath} query sites-near-source cannot use a relation`);
        }
        if (entry !== 'site-activated') {
          throw new RangeError(`${effectPath} sites-near-source is supported only for site activated programs`);
        }
      }
      if (query.area === 'others-near-chosen') {
        if (query.relation != null) {
          throw new RangeError(`${effectPath} query others-near-chosen cannot use a relation`);
        }
        if (entry !== 'magic' || !hasUnitChoice) {
          throw new RangeError(`${effectPath} query others-near-chosen requires a Magic program and an earlier choose-unit`);
        }
      }
      if (query.area !== 'chosen-site') continue;
      if (!hasSiteChoice) {
        throw new RangeError(`${effectPath} query chosen-site requires an earlier choose-site`);
      }
      if (query.relation != null) {
        throw new RangeError(`${effectPath} query chosen-site cannot use a relation`);
      }
    }
    if (value.op === 'choose-site') {
      if (!['activated', 'site-activated', 'magic', 'genesis', 'turn-end'].includes(entry as string)) {
        throw new RangeError(`${effectPath} choose-site is supported only for Magic, Genesis, activated and end-of-turn programs`);
      }
      if (index < guardedUntil) {
        throw new RangeError(`${effectPath} cannot be guarded by a condition`);
      }
      if (!['adjacent-to-source', 'bordering-source', 'near-source', 'near-source-body-of-water', 'adjacent-rubble', 'allied', 'other-than-target',
        'empty-in-own-back-row', 'empty-near-source', 'adjacent-without-avatar', 'river-near-source', 'desert-near-source'].includes(value.area as string)
        || (value.area === 'other-than-target' && record(candidate.selection).kind !== 'site')) {
        throw new RangeError(`${effectPath}.area is unsupported`);
      }
      hasSiteChoice = true;
    }
    if (value.op === 'flood-site') {
      if (entry !== 'activated' && entry !== 'site-activated') {
        throw new RangeError(`${effectPath} flood-site is supported only for activated programs`);
      }
      if (!hasSiteChoice) {
        throw new RangeError(`${effectPath} flood-site requires an earlier choose-site`);
      }
      if (value.site !== 'chosen') throw new RangeError(`${effectPath}.site is unsupported`);
      if (value.duration !== 'this-turn' && value.duration !== 'until-used-again') {
        throw new RangeError(`${effectPath}.duration is unsupported`);
      }
    }
    if (value.op === 'flood-sites') {
      if (entry !== 'magic') {
        throw new RangeError(`${effectPath} flood-sites is supported only for Magic programs`);
      }
      const { query, ...unknown } = record(value.sites);
      const { area, controller, adjacentTo, ...unknownQuery } = record(query);
      if (Object.keys(unknown).length > 0 || Object.keys(unknownQuery).length > 0
        || area !== 'realm' || controller !== 'any' || adjacentTo !== 'water') {
        throw new RangeError(`${effectPath}.sites must be every site in the realm next to water`);
      }
      if (value.duration !== 'this-turn') {
        throw new RangeError(`${effectPath}.duration must be this-turn`);
      }
    }
    if (value.op === 'transform-self' || value.op === 'place-rubble') {
      if (entry !== 'site-activated') {
        throw new RangeError(`${effectPath} ${value.op} is supported only for site activated programs`);
      }
      if (value.op === 'transform-self' && typeof value.form !== 'string') {
        throw new RangeError(`${effectPath}.form must be a card id`);
      }
      if (value.op === 'place-rubble'
        && (value.at !== 'source' || value.flooded !== undefined && typeof value.flooded !== 'boolean')) {
        throw new RangeError(`${effectPath} must be at the source, flooded or not`);
      }
    }
    const selected = record(candidate.selection).kind;
    if (value.op === 'submerge') {
      if (entry === 'deathrite') {
        throw new RangeError(`${effectPath} submerge is unsupported for Deathrite programs`);
      }
      if (value.recipients === 'target') {
        if (selected !== 'minion-or-artifact'
          && !(selected === 'unit' && record(candidate.selection).unitKind === 'minion')) {
          throw new RangeError(`${effectPath}.recipients target requires minion or artifact selection`);
        }
      } else {
        const { query, ...unknown } = record(value.recipients);
        const { area, kind, ...unknownQuery } = record(query);
        if (Object.keys(unknown).length > 0 || Object.keys(unknownQuery).length > 0
          || (kind !== 'minion-or-artifact' && kind !== 'minion') || (area !== 'realm' && area !== 'location' && area !== 'source-site')) {
          throw new RangeError(`${effectPath}.recipients is unsupported`);
        }
        if (area === 'source-site' && entry !== 'site-turn-end' && entry !== 'turn-end') {
          throw new RangeError(`${effectPath}.recipients query source-site is only for an end-of-turn program`);
        }
        if (area === 'location' && selected !== 'location' && selected !== 'site') {
          throw new RangeError(`${effectPath}.recipients query location requires location selection`);
        }
      }
    } else if (value.op === 'destroy-cards') {
      if (entry !== 'magic' && entry !== 'activated') {
        throw new RangeError(`${effectPath} destroy-cards is supported only for Magic and activated programs`);
      }
      if (value.recipients === 'target') {
        if (selected !== 'minion-or-artifact'
          && !(selected === 'unit' && record(candidate.selection).unitKind === 'minion')) {
          throw new RangeError(`${effectPath}.recipients target requires minion or artifact selection`);
        }
      } else {
        const { query, ...unknown } = record(value.recipients);
        const { area, kind, ...unknownQuery } = record(query);
        if (Object.keys(unknown).length > 0 || Object.keys(unknownQuery).length > 0
          || area !== 'near-source' || kind !== 'artifact-or-disabled-minion') {
          throw new RangeError(`${effectPath}.recipients is unsupported`);
        }
      }
    } else if ((selected === 'minion-or-artifact' || selected === 'site')
      && [value.recipients, value.destination].includes('target')) {
      throw new RangeError(`${effectPath} target requires unit selection`);
    }
    if (selected === 'site' && value.destination === 'location') {
      throw new RangeError(`${effectPath}.destination location is unsupported for a site target`);
    }
    if (value.op === 'damage-grid') {
      if (value.anchor !== 'target' && value.anchor !== 'impact' && value.anchor !== 'shot-origin'
        && (value.anchor !== 'source' || entry !== 'genesis')) {
        throw new RangeError(`${effectPath}.anchor is unsupported`);
      }
      if (value.anchor === 'target'
        && (candidate.selection as Record<string, unknown> | null | undefined)?.kind !== 'location') {
        throw new RangeError(`${effectPath}.anchor target requires location selection`);
      }
      if (value.anchor === 'shot-origin' && !hasDirectionChoice) {
        throw new RangeError(`${effectPath}.anchor shot-origin requires a preceding choose-direction`);
      }
      if (value.anchor === 'impact' && !hasImpact) {
        throw new RangeError(`${effectPath}.anchor impact requires the last projectile not to pierce`);
      }
      for (const flag of ['atSites', 'excludeCaster'] as const) {
        if (value[flag] !== undefined && typeof value[flag] !== 'boolean') {
          throw new RangeError(`${effectPath}.${flag} must be boolean`);
        }
      }
      if (value.atSites === true && value.anchor !== 'shot-origin' && value.anchor !== 'source') {
        throw new RangeError(`${effectPath}.atSites requires the shot-origin or source anchor`);
      }
      if (value.excludeCaster === true && entry !== 'magic') {
        throw new RangeError(`${effectPath}.excludeCaster requires a Magic program`);
      }
      if (value.oneSided !== undefined && (value.oneSided !== true || value.anchor !== 'shot-origin')) {
        throw new RangeError(`${effectPath}.oneSided must be true and needs the shot-origin anchor`);
      }
      validateDamageGrid(value.squares, value.anchor === 'shot-origin', value.oneSided === true,
        `${effectPath}.squares`);
    }
    if (value.op === 'choose-unit') {
      const flag = ['alliedOnly', 'excludeSource', 'optional', 'orDisabledEnemy', 'ordinary']
        .find((key) => value[key] !== undefined && typeof value[key] !== 'boolean');
      if (flag) throw new RangeError(`${effectPath}.${flag} must be a boolean`);
      if (value.targets !== undefined && value.targets !== true) throw new RangeError(`${effectPath}.targets must be true`);
      if (value.ordinary === true && value.kind !== 'minion') throw new RangeError(`${effectPath}.ordinary requires kind minion`);
      if (value.orDisabledEnemy === true && (entry !== 'magic' || value.alliedOnly !== true)) {
        throw new RangeError(`${effectPath}.orDisabledEnemy requires alliedOnly in a Magic program`);
      }
      if (value.kind != null && value.kind !== 'avatar' && value.kind !== 'minion') {
        throw new RangeError(`${effectPath}.kind is unsupported`);
      }
      if (value.only !== undefined && (!['weaker-than-source', 'stronger-than-target', 'wounded', 'elsewhere', 'enemy', 'evil', 'beside-held',
        'enemy-beside-held', 'at-shot'].includes(value.only as string)
        || (value.only === 'stronger-than-target' && record(candidate.selection).kind !== 'unit'))) {
        throw new RangeError(`${effectPath}.only is unsupported`);
      }
      if (value.subtype != null && (value.kind !== 'minion' || value.orDisabledEnemy === true
        || !isSubtypeName(value.subtype))) {
        throw new RangeError(`${effectPath}.subtype requires kind minion and a name of 1-32 bytes`);
      }
    }
    if (value.op === 'choose-location' || value.op === 'choose-unit') {
      const relation = value.relation;
      const measured = relation !== null && typeof relation === 'object' && !Array.isArray(relation)
        ? (relation as Record<string, unknown>).measured : undefined;
      if (relation !== 'anywhere' && relation !== 'nearby' && relation !== 'adjacent' && relation !== 'here'
        && !(namesLevels(entry) && (relation === 'adjacent-sites' || relation === 'source-site'
          || relation === 'source-rivers'))
        && (typeof measured !== 'number' || !Number.isInteger(measured) || measured < 1 || measured > 255
          || Object.keys(relation as object).length !== 1)) {
        throw new RangeError(`${effectPath}.relation is unsupported`);
      }
      if (value.op === 'choose-location') hasLocationChoice = true;
    }
    const picked = (candidate.effects as readonly Record<string, unknown>[])[index - 1];
    const pickedJustBefore = picked?.op === 'choose-unit' && picked.kind === 'minion';
    if (value.destination === 'instead-of-target' && (value.op !== 'summon-token' || value.count !== 1
      || (candidate.selection == null ? !pickedJustBefore : record(candidate.selection).unitKind !== 'minion'))) {
      throw new RangeError(`${effectPath}.destination instead-of-target requires one minion target`);
    }
    if (value.op === 'summon-token' && 'placement' in value) {
      throw new RangeError(`${effectPath}.placement is unsupported for summon-token`);
    }
    if (value.op === 'conjure-token') {
      if (value.placement !== undefined && value.placement !== 'loose' && value.placement !== 'carried') {
        throw new RangeError(`${effectPath}.placement is unsupported`);
      }
      if (value.placement === 'carried'
        && value.destination !== 'source' && value.destination !== 'chosen' && value.destination !== 'target') {
        throw new RangeError(`${effectPath}.destination is unsupported for conjure-token`);
      }
    }
    if ((value.op === 'summon-token' || value.op === 'conjure-token')
      && value.destination === 'chosen-location' && !hasLocationChoice) {
      throw new RangeError(`${effectPath}.destination chosen-location requires a preceding choose-location`);
    }

    if (value.op === 'grant'
      && (value.modifier === 'cannot-be-disabled' ? value.duration !== 'no-end'
        : value.duration !== 'this-turn' && value.duration !== 'until-your-next-turn')) {
      throw new RangeError(`${effectPath}.duration must be this-turn or until-your-next-turn, or no-end for cannot-be-disabled`);
    }
    if (value.op === 'grant' && value.modifier === 'cannot-be-intercepted'
      && (value.amount !== 1 || value.duration !== 'this-turn')) {
      throw new RangeError(`${effectPath} cannot-be-intercepted needs amount 1 and this-turn`);
    }
    if ((value.op === 'disable' || value.op === 'suppress-sites')
      && value.duration !== 'until-your-next-turn' && value.duration !== 'while-source-in-realm') {
      throw new RangeError(`${effectPath}.duration must be until-your-next-turn or while-source-in-realm`);
    }
    if ((value.op === 'suppress-sites' || value.duration === 'while-source-in-realm')
      && entry !== 'genesis' && entry !== 'turn-end') {
      throw new RangeError(`${effectPath} needs a Genesis or an end-of-turn source in the realm`);
    }
    if (value.op === 'suppress-sites') {
      if (!['near-source', 'source', 'target'].includes(value.sites as string)
        || !['silenced', 'silenced-without-affinity', 'disabled'].includes(value.how as string)) {
        throw new RangeError(`${effectPath} suppress-sites is unsupported`);
      }
      if ((value.sites === 'target') !== (record(candidate.selection).kind === 'site')) {
        throw new RangeError(`${effectPath}.sites target goes with site selection`);
      }
    }
    if (value.op === 'damage-source-site'
      && (!['genesis', 'activated', 'turn-start', 'turn-end'].includes(entry as string)
        || !Number.isInteger(value.amount) || Number(value.amount) < 1 || Number(value.amount) > 100)) {
      throw new RangeError(`${effectPath} is unsupported`);
    }
    if (value.op === 'raise-costs-next-turn' && (!Number.isInteger(value.amount)
      || Number(value.amount) < 1 || Number(value.amount) > 20
      || !['magic', 'genesis', 'site-genesis', 'activated', 'turn-start', 'turn-end', 'deathrite']
        .includes(entry as string))) {
      throw new RangeError(`${effectPath} is unsupported`);
    }
    if (value.op === 'provide-affinity' && (entry !== 'site-genesis' || !elementList(value.elements))) {
      throw new RangeError(`${effectPath} is unsupported`);
    }
    if (value.op === 'choose-card' || value.op === 'cast-card') {
      validateCardFilter(value.cards, `${effectPath}.cards`);
      const cards = value.cards as CardFilter;
      for (const key of ['optional', 'atSource', 'byOpponent', 'bySource', 'thenBanished']) {
        if (value[key] !== undefined && value[key] !== true) throw new RangeError(`${effectPath}.${key} must be true when defined`);
      }
      if (!CARD_ZONES.includes(value.from as CardZone)) throw new RangeError(`${effectPath}.from is unsupported`);
      if (!(value.op === 'cast-card' ? ['genesis', 'site-genesis']
        : ['magic', 'genesis', 'site-genesis', 'activated', 'turn-start', 'turn-end', 'deathrite'])
        .includes(entry as string)) {
        throw new RangeError(`${effectPath} is unsupported`);
      }
      if (value.op === 'cast-card' && (effects.length !== 1 || candidate.selection != null
        || !['collection', 'own-cemetery', 'any-cemetery', 'opponent-cemetery'].includes(value.from as string)
        || (value.thenBanished === true && cards.kind !== 'magic'))) {
        throw new RangeError(`${effectPath} must stand alone, from a collection or cemetery, and banishes only Magic`);
      }
      if (value.from === 'same-cemetery' && !(record(effects[0]).op === 'choose-card' && record(effects[0]).from === 'any-cemetery')) {
        throw new RangeError(`${effectPath}.from same-cemetery follows a choice from any-cemetery`);
      }
      const meant = value.from === 'any-realm' ? 'banish-chosen-artifact'
        : value.from === 'walls-and-monuments-beside' ? 'destroy-chosen-card' : undefined;
      if (meant !== undefined && record(effects[index + 1]).what !== meant) {
        throw new RangeError(`${effectPath}.from needs its own operation next`);
      }
      if (value.from === 'own-realm' && !['sacrifice-card', 'sacrifice-card-or-skip', 'sacrifice-card-then-done']
        .includes(record(effects[index + 1]).what as string)) {
        throw new RangeError(`${effectPath}.from own-realm is only for a sacrifice`);
      }
      const needed = value.from === 'looked' ? entry === 'deathrite' ? 'look-next-five' : 'look-top-seven' : value.from === 'collection-like-held' ? 'hold-card' : undefined;
      if (needed && !effects.slice(0, index).some((step) => record(step).what === needed)) {
        throw new RangeError(`${effectPath}.from lacks what has to come before it`);
      }
    }
    if (value.op === 'bring-in-card' || value.op === 'move-card') {
      const shown = effects.slice(0, index).some((step) => record(step).what === 'reveal-top-spell');
      const picked = effects.slice(0, index).map(record).filter(({ op }) => op === 'choose-card').at(-1)
        ?? (shown ? { cards: { kind: 'minion' } } : undefined);
      const earlier = (op: string) => effects.slice(0, index).some((step) => record(step).op === op);
      if (!picked || (value.op === 'move-card'
        ? !['hand', 'cemetery', 'banished', 'deck-top', 'deck-bottom'].includes(value.to as string)
        : !['minion', 'artifact'].includes(record(picked.cards).kind as string)
          || !['source', 'near-source', 'chosen', 'chosen-site'].includes(value.at as string)
          || (value.at === 'chosen' && !earlier('choose-unit'))
          || (value.at === 'chosen-site' && !earlier('choose-site')))) {
        throw new RangeError(`${effectPath} requires a preceding choice`);
      }
    }
    if (value.op === 'special') {
      const earlier = effects.slice(0, index).map(record);
      const last = earlier.at(-1);
      const directed = earlier.some(({ op, what }) => op === 'choose-direction' || (op === 'special' && what === 'face-forward'));
      const where: Readonly<Record<SpecialOperation, readonly [entries: readonly string[], prepared: boolean]>> = {
        'opponent-discards-random': [['deathrite'], true],
        'near-avatars-discard-random': [['turn-end'], true],
        'steal-random-spell': [['genesis'], true],
        'destroy-random-artifact': [['genesis'], true],
        'destroy-everything': [['magic'], true],
        'destroy-noble': [['magic'], true],
        'destroy-below': [['magic'], true],
        'destroy-arms-near': [['site-genesis'], true],
        'banish-site': [['turn-end'], earlier.some(({ op }) => op === 'choose-site')],
        'shuffle-in-card': [['magic'], last?.op === 'choose-card' && last.optional === true
          && last.byOpponent !== true && last.from !== 'own-realm'],
        'hold-card': [['site-genesis', 'magic'], last?.op === 'choose-card' && (last.byOpponent === true
          ? record(last.cards).kind === 'minion' : last.from === 'hand')],
        'sacrifice-card-then-done': [['genesis'], last?.op === 'choose-card' && last.from === 'own-realm'],
        'done': [['genesis', 'site-genesis', 'turn-start', 'activated'], true],
        'done-if-chosen': [['genesis'], earlier.some(({ op }) => op === 'choose-unit')],
        'done-unless-chosen': [['genesis'], earlier.some(({ op }) => op === 'choose-unit')],
        'done-unless-three-dead': [['turn-end'], true],
        'draw-per-void-minion': [['genesis'], true],
        'draw-per-unique-ally': [['magic'], true],
        'draw-per-rarity': [['magic'], true],
        'draw-per-undead-or-instrument': [['magic'], true],
        'each-draws-per-faerie': [['turn-start'], true],
        'lose-per-evil': [['genesis'], true],
        'fill-life': [['magic'], true],
        'halve-most-life': [['magic'], true],
        'shuffle-spellbook': [['genesis', 'activated'], true],
        'pay-one': [['genesis', 'site-genesis'], last?.op === 'may'],
        'life-pays-next-spell': [['magic'], true],
        'host-next-dragon': [['activated'], true],
        'gain-one-mana': [['activated'], true],
        'draw-shown-for-pain': [['activated'], true],
        'throw-lender': [['activated'], record(candidate.selection).unitKind === 'minion'],
        'roll-for-spells': [['activated'], true],
        'destroy-chosen-card': [['activated'], last?.op === 'choose-card' && last.from === 'walls-and-monuments-beside'],
        'banish-chosen-artifact': [['activated'], last?.op === 'choose-card' && last.from === 'any-realm'
          && last.byOpponent !== true && record(last.cards).kind === 'artifact'],
        'shot-ahead': [['activated'], directed],
        'haul-hit': [['activated'], last?.op === 'projectile'],
        'sacrifice-all-for-power': [['magic'], true],
        'discard-both': [['magic'], last?.op === 'choose-card' && last.from === 'hand' && last.optional !== true
          && last.byOpponent === true && earlier.at(-2)?.op === 'special' && earlier.at(-2)?.what === 'hold-card'],
        'ask-again': [['turn-end'], last?.op === 'push' && earlier.at(-2)?.op === 'choose-unit'
          && earlier.at(-2)?.optional === true && earlier.at(-2)?.relation === 'here'],
        'random-boon': [['turn-start'], true],
        'witching-hour': [['magic'], true],
        'sacrifice-self': [['activated'], true],
        'set-off-genesis': [['genesis'], earlier.some(({ op }) => op === 'choose-site')],
        'untap-source': [['genesis'], true],
        'double-next-strike': [['magic'], true],
        'take-warded-near': [['genesis'], true],
        'look-next-five': [['deathrite'], true],
        'looked-to-bottom-shuffled': [['deathrite'], true],
        'hold-unit': [['genesis', 'activated'], earlier.some(({ op }) => op === 'choose-unit')],
        'fight-held': [['genesis', 'activated'], last?.op === 'choose-unit'
          && earlier.some(({ op, what }) => op === 'special' && what === 'hold-unit')],
        'ward-chosen-site': [['magic'], earlier.some(({ op }) => op === 'choose-unit')],
        'transform-chosen-site': [['magic'], last?.op === 'choose-card' && last.from === 'collection'
          && last.byOpponent !== true && record(last.cards).kind === 'site'
          && earlier.some(({ op }) => op === 'choose-unit')],
        'reveal-opponent-hand': [['site-genesis'], true],
        'reveal-top-spell': [['turn-end'], true],
        'look-top-seven': [['magic'], true],
        'take-looked': [['magic'], last?.op === 'choose-card' && last.from === 'looked' && last.optional === true
          && last.byOpponent !== true],
        'looked-to-bottom': [['magic'], true],
        'trade-held-card': [['site-genesis'], last?.op === 'choose-card' && last.from === 'collection-like-held'
          && last.byOpponent !== true],
        'raise-both': [['site-genesis'], last?.op === 'choose-card' && last.byOpponent !== true
          && record(last.cards).kind === 'minion' && earlier.some(({ op, what }) => op === 'special' && what === 'hold-card')],
        'sacrifice-card': [['magic'], last?.op === 'choose-card' && last.from === 'own-realm'],
        'sacrifice-card-or-skip': [['magic'], last?.op === 'choose-card' && last.from === 'own-realm'],
        'push-all': [['magic'], directed],
        'slide-column': [['site-genesis'], directed],
        'recall-chosen': [['magic'], last?.op === 'choose-unit' && last.optional === true && last.only === 'elsewhere'],
        'haul-target': [['genesis'], record(candidate.selection).unitKind === 'minion'],
        'face-forward': [['genesis', 'activated'], true],
        'advance': [['genesis', 'activated'], directed],
        'burrow-source': [['turn-end'], true],
        'hold-site': [['activated'], last?.op === 'choose-site'],
        'swap-held-site': [['activated'], last?.op === 'choose-site'
          && earlier.some(({ op, what }) => op === 'special' && what === 'hold-site')],
      };
      if (typeof value.what !== 'string' || !Object.hasOwn(where, value.what)) {
        throw new RangeError(`${effectPath}.what is unsupported`);
      }
      const [entries, prepared] = where[value.what as SpecialOperation];
      if (!entries.includes(entry as string)) {
        throw new RangeError(`${effectPath} ${value.what} is unsupported here`);
      }
      if (!prepared) throw new RangeError(`${effectPath} lacks what has to come before it`);
    }
    if (value.op === 'break-wards-nearby'
      && !['genesis', 'site-genesis', 'activated', 'turn-start', 'turn-end'].includes(entry as string)) {
      throw new RangeError(`${effectPath} is unsupported`);
    }
    if (value.op === 'link-sites' && (entry !== 'magic' || record(candidate.selection).kind !== 'site'
      || !['land', 'water', 'target-and-chosen'].includes(value.sites as string)
      || (value.controller !== undefined && !['any', 'allied', 'enemy'].includes(value.controller as string))
      || (value.sites === 'target-and-chosen'
        && !effects.slice(0, index).some((earlier) => record(earlier).op === 'choose-site')))) {
      throw new RangeError(`${effectPath} is unsupported`);
    }
    if (value.op === 'raise-damage-nearby' && (entry !== 'site-genesis' || !Number.isInteger(value.amount)
      || Number(value.amount) < 1 || Number(value.amount) > 255)) {
      throw new RangeError(`${effectPath} needs a site Genesis and an amount of 1-255`);
    }
    const steps = candidate.effects as readonly unknown[];
    if (value.op === 'cast-from-collection') {
      const needed = value.requires === undefined ? undefined : record(value.requires);
      if (entry !== 'site-genesis' || steps.length !== 1 || typeof value.card !== 'string' || !value.card
        || needed !== undefined && (Object.keys(needed).sort().join() !== 'affinity,atLeast'
          || !['air', 'earth', 'fire', 'water'].includes(needed.affinity as string)
          || !Number.isInteger(needed.atLeast) || Number(needed.atLeast) < 1 || Number(needed.atLeast) > 255)) {
        throw new RangeError(`${effectPath} needs a site Genesis of its own, a card and a positive affinity`);
      }
    }
    if (value.op === 'pull-apart' && (entry !== 'activated' || steps.length !== 1
      || candidate.selection != null || !Number.isInteger(value.rubbleDamage)
      || Number(value.rubbleDamage) < 1 || Number(value.rubbleDamage) > 255)) {
      throw new RangeError(`${effectPath} needs an activated program of its own and an amount of 1-255`);
    }
    if (value.op === 'cast-marked-from-collection' && (entry !== 'site-genesis' || steps.length !== 1
      || candidate.selection != null || typeof value.subtype !== 'string' || !value.subtype)) {
      throw new RangeError(`${effectPath} needs a site Genesis of its own and a subtype`);
    }
    if (value.op === 'shield-nearby' && (entry !== 'site-genesis' || steps.length !== 1)) {
      throw new RangeError(`${effectPath} shield-nearby is a whole site Genesis program`);
    }
    if (value.op === 'use-trap-again' && (entry !== 'site-genesis' || steps.length !== 1
      || candidate.selection != null || !Number.isInteger(value.discount)
      || Number(value.discount) < 0 || Number(value.discount) > 255)) {
      throw new RangeError(`${effectPath} needs a site Genesis of its own and a discount of 0-255`);
    }
    if (value.op === 'reactivate-genesis' && (entry !== 'site-genesis' || steps.length !== 1
      || candidate.selection != null || typeof value.subtype !== 'string' || !value.subtype)) {
      throw new RangeError(`${effectPath} needs a site Genesis of its own and a subtype`);
    }
    if (value.op === 'roll-from-collection' && (entry !== 'site-activated' || typeof value.card !== 'string'
      || !value.card || index + 1 !== steps.length
      || !steps.slice(0, index).some((effect) => record(effect).op === 'choose-direction'))) {
      throw new RangeError(`${effectPath} needs a Trap, a card and a choose-direction before it, and must come last`);
    }
    if (value.op === 'draw-held-spell' && entry !== 'genesis') {
      throw new RangeError(`${effectPath} is supported only for Genesis programs`);
    }
    if (value.op === 'replace-sites' && (entry !== 'magic' || value.sites !== 'column-forward')) {
      throw new RangeError(`${effectPath} is supported only for column-forward in Magic programs`);
    }
    if (value.op === 'draw-or-play-site' && (entry !== 'genesis' || index + 1 !== effects.length)) {
      throw new RangeError(`${effectPath} must be the last operation of a Genesis program`);
    }
    if (value.op === 'disable') {
      if (value.swallows !== undefined && (value.swallows !== true || steps.length !== 1
        || value.duration !== 'while-source-in-realm' || value.recipients !== 'target')) {
        throw new RangeError(`${effectPath}.swallows needs one target and while-source-in-realm, alone`);
      }
      // The group may include Avatars, who are left as they are; Avatars alone are not settled.
      const named = record(value.recipients);
      const kind = value.recipients === 'target' ? record(candidate.selection).unitKind
        : value.recipients === 'chosen' ? chosenKind
          : 'bound' in named ? boundKinds.get(named.bound) : record(named.query).kind;
      if (value.recipients === 'source' || value.recipients === 'bearer' || kind === 'avatar') {
        throw new RangeError(`${effectPath}.recipients requires units that can be disabled`);
      }
    }
    const bound = record(value.recipients).bound;
    if (bound !== undefined && !boundKinds.has(bound)) {
      throw new RangeError(`${effectPath}.recipients requires an earlier bind-unit-set of that id`);
    }
    if (value.recipients === 'chosen' && !hasUnitChoice) {
      throw new RangeError(`${effectPath}.recipients chosen requires a preceding choose-unit`);
    }
    if (value.op === 'bind-unit-set') boundKinds.set(value.id, record(value.query).kind);
    if (value.op === 'choose-unit') {
      hasUnitChoice = true;
      chosenKind = value.kind;
    }
  });
}

/** An Avatar has life and an artifact neither, so only a minion can heal all of its damage. */
function rejectSourceDamageHeal(ability: ActivatedProgram, path: string): void {
  if (ability.program.effects.some((effect) => effect.op === 'heal-units' && effect.recipients === 'source'
    && typeof effect.amount === 'object' && 'damage' in effect.amount)) {
    throw new RangeError(`${path} healing the source by its damage requires a minion source`);
  }
}

/** Whether a program turns its source, a site, into its minion form. */
function transformsSource(program: unknown): boolean {
  const effects = program !== null && typeof program === 'object'
    ? (program as Record<string, unknown>).effects : undefined;
  return Array.isArray(effects) && effects.some((effect: unknown) =>
    effect !== null && typeof effect === 'object' && (effect as Record<string, unknown>).op === 'transform-self');
}

function validateActivatedProgram(
  value: unknown,
  path: string,
  onSite = false,
  onMinion = false,
): asserts value is ActivatedProgram {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new RangeError(`${path} must be an object`);
  }
  const ability = value as Record<string, unknown>;
  if (Object.keys(ability).some((field) => !['cost', 'limit', 'program', 'requires'].includes(field))) {
    throw new RangeError(`${path} contains an unknown field`);
  }
  const limited = ability.limit !== undefined && ability.limit !== null;
  if (limited && ability.limit !== 'once-per-turn' && ability.limit !== 'once-per-game') {
    throw new RangeError(`${path}.limit must be once-per-turn or once-per-game`);
  }
  const costs: unknown = ability.cost === undefined ? [] : ability.cost;
  if (!Array.isArray(costs)) throw new RangeError(`${path}.cost must be an array`);
  const paid = new Set<unknown>();
  let banished: GameElement | undefined;
  for (const [index, entry] of (costs as readonly unknown[]).entries()) {
    const at = `${path}.cost[${index}]`;
    if (entry === null || typeof entry !== 'object' || Array.isArray(entry)) {
      throw new RangeError(`${at} must be an object`);
    }
    const { cost, ...rest } = entry as Record<string, unknown>;
    const allowed = cost === 'tap' || cost === 'sacrifice-self' || cost === 'break-stealth'
      || cost === 'banish-self-from-cemetery' ? [] : cost === 'mana' ? ['amount']
      : cost === 'banish-dead' ? ['element', 'kind'] : cost === 'banish-one-dead' ? ['kind'] : undefined;
    if (!allowed) throw new RangeError(`${at}.cost must be tap, mana, break-stealth, banish-self-from-cemetery, sacrifice-self, banish-one-dead or banish-dead`);
    if (Object.keys(rest).some((field) => !allowed.includes(field))) {
      throw new RangeError(`${at} contains an unknown field`);
    }
    const { amount, element, kind } = rest;
    if (cost === 'banish-one-dead' && kind !== 'minion') throw new RangeError(`${at}.kind must be minion`);
    if (cost === 'banish-dead') {
      if (kind !== 'minion') throw new RangeError(`${at}.kind must be minion`);
      if (element !== 'earth' && element !== 'fire' && element !== 'water' && element !== 'air') {
        throw new RangeError(`${at}.element must be an element`);
      }
      banished = element;
    }
    if (cost === 'mana'
      && (typeof amount !== 'number' || !Number.isInteger(amount) || amount < 1 || amount > 20)) {
      throw new RangeError(`${at}.amount must be an integer from 1 to 20`);
    }
    if (paid.has(cost)) throw new RangeError(`${at} repeats a cost`);
    paid.add(cost);
  }
  const transforms = onSite && transformsSource(ability.program);
  const goes = (ability.program as { effects?: readonly { op?: string; what?: string }[] } | undefined)?.effects ?? [];
  if (paid.size === 0 && !limited && !transforms && !goes.some(({ op, what }) => op === 'special' && what === 'sacrifice-self')) {
    throw new RangeError(`${path} needs a cost or a once-per-turn limit`);
  }
  const { requires } = ability;
  if (requires !== undefined && requires !== null) {
    if (typeof requires !== 'object') throw new RangeError(`${path}.requires must be an object`);
    if (Array.isArray(requires) && requires.length < 2) {
      throw new RangeError(`${path}.requires must list at least two elements`);
    }
    const named = new Set<unknown>();
    for (const requirement of (Array.isArray(requires) ? requires : [requires]) as readonly unknown[]) {
      if (requirement === null || typeof requirement !== 'object' || Array.isArray(requirement)) {
        throw new RangeError(`${path}.requires must be an object or a list of objects`);
      }
      const { affinity, atLeast, ...rest } = requirement as Record<string, unknown>;
      if (Object.keys(rest).length > 0) throw new RangeError(`${path}.requires contains an unknown field`);
      if (affinity !== 'earth' && affinity !== 'fire' && affinity !== 'water' && affinity !== 'air') {
        throw new RangeError(`${path}.requires.affinity must be an element`);
      }
      if (typeof atLeast !== 'number' || !Number.isInteger(atLeast) || atLeast < 1 || atLeast > 20) {
        throw new RangeError(`${path}.requires.atLeast must be 1-20`);
      }
      if (named.has(affinity)) throw new RangeError(`${path}.requires must name each element once`);
      named.add(affinity);
    }
  }
  if (!onMinion && (paid.has('break-stealth') || paid.has('banish-one-dead')
    || (ability.limit === 'once-per-game' && !onSite))) {
    throw new RangeError(`${path} break-stealth, banish-one-dead and once-per-game are supported only on minions`);
  }
  if (paid.has('banish-self-from-cemetery')) {
    if (!onMinion || limited || [...paid].some((cost) => cost !== 'mana' && cost !== 'banish-self-from-cemetery')) {
      throw new RangeError(`${path} banish-self-from-cemetery goes with mana only, on a minion`);
    }
    const { effects, selection } = (ability.program ?? {}) as Record<string, unknown>;
    if (selection != null) throw new RangeError(`${path}.program declared selection is unsupported from a cemetery`);
    for (const [index, entry] of (Array.isArray(effects) ? effects as readonly unknown[] : []).entries()) {
      const effect = entry as Record<string, unknown>;
      if (effect.op === 'choose-unit' ? effect.relation !== 'anywhere' || effect.excludeSource === true
        : (effect.op !== 'give-stealth' && effect.op !== 'grant') || effect.recipients !== 'chosen') {
        throw new RangeError(`${path}.program.effects[${index}] is unsupported from a cemetery`);
      }
    }
  }
  if (!onSite && paid.has('sacrifice-self')) {
    throw new RangeError(`${path} sacrifice-self is supported only on sites`);
  }
  validateEffectProgram(
    ability.program, `${path}.program`, banished, onSite ? 'site-activated' : 'activated');
  if (ability.program.optionalSelection) {
    throw new RangeError(`${path}.program optional target declaration is unsupported`);
  }
  if (ability.program.effects.some((effect) => 'recipients' in effect && effect.recipients === 'bearer')) {
    throw new RangeError(`${path}.program recipients bearer requires an artifact source`);
  }
}

/** Mirrors the Rust `parse_play_program`: where a site may be played besides the ordinary squares. */
function validatePlayProgram(program: unknown, path: string): void {
  const onlyField = (value: unknown, field: string, at: string): unknown => {
    if (value === null || typeof value !== 'object' || Array.isArray(value)) {
      throw new RangeError(`${at} must be an object`);
    }
    const unknownField = Object.keys(value).find((key) => key !== field);
    if (unknownField !== undefined) throw new RangeError(`${at}.${unknownField} is unsupported`);
    return (value as Record<string, unknown>)[field];
  };
  const allow = onlyField(program, 'allow', path);
  if (!Array.isArray(allow) || allow.length !== 1) {
    throw new RangeError(`${path}.allow must contain exactly one permission`);
  }
  if (onlyField(allow[0], 'at', `${path}.allow[0]`) !== 'realm-corner') {
    throw new RangeError(`${path}.allow[0].at must be realm-corner`);
  }
}

/** Mirrors the Rust `banishing_costs_answerable` and the part of `static_programs_answerable`
 *  about elements: what a card asks of the elements of others must be listed on them. */
function validateListedElements(cards: readonly GameCardDefinition[]): void {
  const listed = (card: GameCardDefinition, element: GameElement): boolean =>
    card.cardType === 'avatar' || card.cardType === 'site'
      || card.thresholds[element] > 0 || card.elements !== undefined;
  for (const card of cards) {
    if (card.cardType === 'minion' || card.cardType === 'avatar') {
      for (const paid of card.activatedProgram?.cost ?? []) {
        if (paid.cost !== 'banish-dead') continue;
        if (cards.some((other) => other.cardType === 'minion' && (!listed(other, paid.element)
          || Object.values(other.thresholds).some((threshold) => threshold > 20)))) {
          throw new RangeError('a cost that banishes dead minions of an element requires every minion to list its elements, with thresholds of at most 20');
        }
      }
    }
    if (!('staticProgram' in card)) continue;
    for (const effect of card.staticProgram?.effects ?? []) {
      if (effect.op === 'replace-damage' && cards.some((other) => !listed(other, effect.from.element))) {
        throw new RangeError('replacing damage of an element requires every minion, Magic, artifact and Aura to list its elements');
      }
    }
  }
}

/** Mirrors the Rust `continuous_control_orderable`: continuous control is ordered by arrival alone. */
function validateContinuousControl(cards: readonly (readonly [string, GameCardDefinition])[]): void {
  let controlled: string | undefined;
  for (const [cardId, card] of cards) {
    if (card.cardType !== 'minion') continue;
    const effect = card.staticProgram?.effects.find(({ op }) => op === 'gain-control');
    if (effect?.op !== 'gain-control') continue;
    const subtype = effect.recipients.subtype!;
    controlled ??= subtype;
    if (controlled !== subtype) {
      throw new RangeError('continuous control of two different subtypes is unsupported');
    }
    if (card.token === true || !card.subtypes?.includes(subtype)) {
      throw new RangeError(
        `cards.${cardId} continuous control requires a nontoken minion with the subtype it controls`,
      );
    }
  }
  if (controlled === undefined) return;
  const other = cards.find(([, card]) => (card.cardType === 'artifact'
      && card.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves === true)
    || (card.cardType === 'magic' && (card.gainControlOfTargetEnemyMinionThisTurn === true
      || card.gainControlOfTargetEnemyMinionUntilStealthLost === true
      || card.gainControlOfTargetNearbyMinion === true))
    || (card.cardType === 'minion' && (card.genesisGainControlOfTappedMinionsHereUntilThisLeaves === true
      || card.nearbyAvatarsMayDiscardCardToGainControlOfThis === true)));
  if (other !== undefined) {
    throw new RangeError(
      `cards.${other[0]} continuous control with another card that changes control is unsupported`,
    );
  }
}

/** Mirrors the Rust `site_forms_answerable`: a form belongs to one site that can be changed. */
function validateSiteForms(cards: Readonly<Record<string, GameCardDefinition>>): void {
  const forms = new Set<string>();
  for (const [cardId, card] of Object.entries(cards)) {
    if (card.cardType !== 'site') continue;
    for (const effect of card.activatedProgram?.program.effects ?? []) {
      if (effect.op !== 'transform-self') continue;
      if (forms.has(effect.form)) {
        throw new RangeError(`minion form ${effect.form} belongs to more than one site`);
      }
      forms.add(effect.form);
      if (card.cannotBeMovedDestroyedOrModified === true) {
        throw new RangeError(`cards.${cardId} a site that cannot be modified cannot transform`);
      }
      const form = cards[effect.form];
      const controlled = Object.values(cards).some((other) => other.cardType === 'minion'
        && other.staticProgram?.effects.some((control) => control.op === 'gain-control'
          && form?.cardType === 'minion' && form.subtypes?.includes(control.recipients.subtype!)));
      if (controlled) {
        throw new RangeError("continuous control of the subtype of a site's minion form is unsupported");
      }
    }
  }
}

function namedCondition(value: unknown): boolean {
  if (value === null || typeof value !== 'object' || Object.keys(value).length !== 1) return false;
  const named = (name: unknown) => typeof name === 'string' && name.length > 0;
  const condition = value as Record<string, unknown>;
  const away = condition['own-back-row-away-from'];
  return named(condition['any-cemetery-has']) || (Array.isArray(away) && away.every(named));
}

/** Mirrors the Rust `StaticProgram::validate`: continuous effects read near the source or across the realm. */
/** Programs whose relations may reach above and below a site alike. */
function namesLevels(entry: string | undefined): boolean {
  return entry === 'site-activated' || entry === 'site-genesis' || entry === 'genesis';
}

function validateStaticProgram(
  program: unknown,
  path: string,
  host: GameCardDefinition['cardType'],
): asserts program is StaticProgram {
  if (program === null || typeof program !== 'object' || Array.isArray(program)) {
    throw new RangeError(`${path} must be an object`);
  }
  const candidate = program as Record<string, unknown>;
  const unknownField = Object.keys(candidate)
    .find((key) => key !== 'effects' && key !== 'condition');
  if (unknownField !== undefined) throw new RangeError(`${path}.${unknownField} is unsupported`);
  if (candidate.condition != null && candidate.condition !== 'source-has-ward'
    && candidate.condition !== 'source-has-stealth' && candidate.condition !== 'source-attacking'
    && candidate.condition !== 'cemetery-has-site-or-bear'
    && !(POSITION_CONDITIONS as readonly unknown[]).includes(candidate.condition)
    && !namedCondition(candidate.condition)) {
    throw new RangeError(`${path}.condition is unsupported`);
  }
  if (candidate.condition === 'bearer-is-minion' ? host !== 'artifact'
    : candidate.condition === 'no-enemy-here' ? host === 'avatar'
      : candidate.condition != null && host !== 'minion') {
    throw new RangeError(`${path}.condition needs a minion source`);
  }
  if (!Array.isArray(candidate.effects) || candidate.effects.length < 1 || candidate.effects.length > 8) {
    throw new RangeError(`${path}.effects must contain 1-8 continuous effects`);
  }
  if (candidate.effects.filter((effect: unknown) => {
    const op = (effect as { op?: unknown } | null)?.op;
    return op === 'prevent-damage' || op === 'replace-damage';
  }).length > 1) {
    throw new RangeError(`${path}.effects can prevent or replace damage only once`);
  }
  candidate.effects.forEach((effect: unknown, index: number) => {
    const effectPath = `${path}.effects[${index}]`;
    if (effect === null || typeof effect !== 'object' || Array.isArray(effect)) {
      throw new RangeError(`${effectPath} must be an object`);
    }
    const value = effect as Record<string, unknown>;
    if (value.op !== 'mod-power' && value.op !== 'grant-keyword' && value.op !== 'gain-control'
      && value.op !== 'prevent-damage' && value.op !== 'replace-damage'
      && value.op !== 'cannot' && value.op !== 'flood' && value.op !== 'no-power'
      && value.op !== 'grant-ranged' && value.op !== 'mod-movement'
      && value.op !== 'sites-cannot' && value.op !== 'no-crossing' && value.op !== 'free-steps'
      && value.op !== 'joined-edges' && value.op !== 'linked-to-void'
      && !['open-sites', 'special', 'provide', 'change-costs', 'lose-power', 'lose-keyword', 'strip-mark', 'suppress', 'suppress-site'].includes(value.op as string)) {
      throw new RangeError(`${effectPath}.op is unsupported`);
    }
    const lasting = ['mod-power', 'grant-keyword', 'no-power', 'grant-ranged', 'mod-movement', 'free-steps',
      'joined-edges', 'lose-power', 'lose-keyword', 'strip-mark', 'suppress'].includes(value.op as string)
      || (value.op === 'cannot' && value.act !== 'strike-back');
    if (value.op === 'no-crossing' || value.op === 'linked-to-void'
      ? host !== 'site' && !(value.op === 'no-crossing' && value.border === 'into-source' && host === 'artifact')
      : value.op === 'provide' ? host !== 'minion' && host !== 'artifact' && host !== 'site'
      : value.op === 'special' ? false
      : value.op === 'open-sites' ? host === 'artifact' || host === 'avatar'
      : value.op === 'change-costs' ? value.to !== undefined && host !== 'site'
      : value.op === 'suppress-site' ? host !== 'site' && host !== 'artifact'
      : value.op === 'sites-cannot' ? host === 'aura' : !lasting && host !== 'minion') throw new RangeError(`${effectPath} needs a minion source`);
    if (lasting && ((value.recipients === 'self' && host !== 'minion'
      && !(host === 'avatar' && (value.op === 'mod-power' || value.op === 'mod-movement')))
      || (value.recipients === 'bearer' && host !== 'artifact'))) {
      throw new RangeError(`${effectPath}.recipients is unsupported for this card`);
    }
    checkSiteQueries(value as StaticEffect, effectPath);
    const isRecord = (candidate: unknown): candidate is Record<string, unknown> =>
      candidate !== null && typeof candidate === 'object' && !Array.isArray(candidate);
    const onlyKeys = (record: Record<string, unknown>, keys: readonly string[], at: string): void => {
      const extra = Object.keys(record).find((key) => !keys.includes(key));
      if (extra !== undefined) throw new RangeError(`${at}.${extra} is unsupported`);
    };
    const subtypeName = (name: unknown, at: string): void => {
      if (name == null) return;
      if (typeof name !== 'string' || name.length < 1 || new TextEncoder().encode(name).length > 32) {
        throw new RangeError(`${at} must be 1-32 bytes`);
      }
    };
    const controllers = ['any', 'allied', 'enemy'];
    const validateCohort = (cohort: unknown, cohortPath: string): void => {
      if (!isRecord(cohort)) throw new RangeError(`${cohortPath} must be an object`);
      const query = cohort;
      validateCasterExclusion(query, cohortPath, false, [query]);
      onlyKeys(query, ['area', 'relation', 'kind', 'controller', 'excludeSource', 'excludeCaster', 'subtype',
        'orSubtype'], cohortPath);
      const nearSource = (query.area === 'source'
        && ['nearby', 'adjacent', 'here', 'source-site'].includes(query.relation as string))
        || ((query.area === 'sites-near-source' || query.area === 'source-body-of-water' || query.area === 'above-source')
          && query.relation == null);
      let acrossRealm = false;
      if (isRecord(query.area)) {
        onlyKeys(query.area, ['realm'], `${cohortPath}.area`);
        const realm = query.area.realm;
        if (!isRecord(realm)) throw new RangeError(`${cohortPath}.area.realm must be an object`);
        onlyKeys(realm, ['region'], `${cohortPath}.area.realm`);
        if (realm.region != null
          && !['surface', 'underground', 'underwater', 'void'].includes(realm.region as string)) {
          throw new RangeError(`${cohortPath}.area.realm.region is unsupported`);
        }
        acrossRealm = query.relation == null;
      }
      if (!nearSource && !acrossRealm) {
        throw new RangeError(`${cohortPath} must be nearby the source or across the realm`);
      }
      if (query.kind != null && query.kind !== 'minion' && query.kind !== 'avatar') {
        throw new RangeError(`${cohortPath}.kind is unsupported`);
      }
      if (query.controller !== undefined && !controllers.includes(query.controller as string)) {
        throw new RangeError(`${cohortPath}.controller is unsupported`);
      }
      if (query.excludeSource !== undefined && typeof query.excludeSource !== 'boolean') {
        throw new RangeError(`${cohortPath}.excludeSource must be a boolean`);
      }
      subtypeName(query.subtype, `${cohortPath}.subtype`);
      subtypeName(query.orSubtype, `${cohortPath}.orSubtype`);
      if (query.orSubtype != null && query.subtype == null) {
        throw new RangeError(`${cohortPath}.orSubtype requires subtype`);
      }
      if (query.subtype != null && query.kind !== 'minion') {
        throw new RangeError(`${cohortPath}.subtype requires kind minion`);
      }
    };
    if (value.op === 'gain-control') {
      onlyKeys(value, ['op', 'recipients'], effectPath);
      validateCohort(value.recipients, `${effectPath}.recipients`);
      const query = value.recipients as Record<string, unknown>;
      const { area } = query;
      if (!isRecord(area) || (area.realm as Record<string, unknown>).region != null
        || (query.controller ?? 'any') !== 'any' || query.excludeSource === true
        || query.subtype == null || query.orSubtype != null) {
        throw new RangeError(
          `${effectPath}.recipients must be every minion of one subtype across the realm`,
        );
      }
      if (candidate.condition != null) {
        throw new RangeError(`${effectPath} cannot have a condition`);
      }
      if ((candidate.effects as readonly unknown[]).slice(0, index).some((earlier) =>
        isRecord(earlier) && earlier.op === 'gain-control')) {
        throw new RangeError(`${path}.effects can gain control once`);
      }
      return;
    }
    if (value.op === 'flood') {
      onlyKeys(value, ['op', 'site'], effectPath);
      if (value.site !== 'source') throw new RangeError(`${effectPath}.site must be source`);
      if ((candidate.effects as readonly unknown[]).length > 1 || candidate.condition != null) {
        throw new RangeError(`${effectPath} must be the only effect, without a condition`);
      }
      return;
    }
    if (value.op === 'sites-cannot') {
      onlyKeys(value, ['op', 'act', 'sites'], effectPath);
      if (value.act !== 'be-attacked') throw new RangeError(`${effectPath}.act is unsupported`);
      if (value.sites !== 'source' && value.sites !== 'near-source') {
        throw new RangeError(`${effectPath}.sites is unsupported`);
      }
      return;
    }
    if (value.op === 'special') {
      onlyKeys(value, ['op', 'what'], effectPath);
      const hosts: Readonly<Record<StaticSpecial, readonly string[]>> = {
        'kill-below-near': ['site'],
        'hold-near-allies': ['minion'],
        'unchangeable': ['minion'],
        'shun-ordinary': ['minion'],
        'cast-all-but-fire': ['minion'],
        'cast-all-but-ordinary': ['minion'],
        'trap-avatars': ['aura'],
        'first-knight-cheaper': ['avatar'],
        'lethal-to-evil': ['minion'],
        'allies-break-sites': ['minion'],
        'evil-costs-life': ['site'],
        'gaze-beside': ['minion'],
        'enduring': ['minion'],
        'dies-for-bearer': ['artifact'],
        'barricade': ['artifact'],
        'undefended-first-attack': ['site'],
        'stop-projectiles': ['site'],
        'bar-summons-ahead': ['site'],
        'bar-void-exit': ['site'],
        'fix-own-site': ['minion'],
        'spare-near-sites': ['minion'],
        'stop-enemy-projectiles': ['minion'],
        'bar-allies': ['minion'],
        'keep-near-allies-dry': ['minion'],
      };
      if (typeof value.what !== 'string' || !Object.hasOwn(hosts, value.what)
        || !hosts[value.what as StaticSpecial].includes(host) || candidate.condition != null) {
        throw new RangeError(`${effectPath} is unsupported for this card`);
      }
      return;
    }
    if (value.op === 'open-sites') {
      onlyKeys(value, ['op', 'sites', 'anyone', 'cards', 'noThreshold'], effectPath);
      const { anyone, cards, noThreshold, sites } = value;
      if (sites !== 'source' || (anyone !== undefined && anyone !== true)
        || (noThreshold !== undefined && (noThreshold !== true || cards === undefined))) {
        throw new RangeError(`${effectPath} is unsupported`);
      }
      if (cards !== undefined) {
        if (!isRecord(cards)) throw new RangeError(`${effectPath}.cards must be an object`);
        onlyKeys(cards, ['subtype', 'orNameWords'], `${effectPath}.cards`);
        if (cards.subtype == null) throw new RangeError(`${effectPath}.cards.subtype is required`);
        subtypeName(cards.subtype, `${effectPath}.cards.subtype`);
        if (cards.orNameWords !== undefined) {
          if (!Array.isArray(cards.orNameWords) || cards.orNameWords.length > 8 || cards.orNameWords.length < 1) {
            throw new RangeError(`${effectPath}.cards.orNameWords must list 1-8 words`);
          }
          cards.orNameWords.forEach((word: unknown) => {
            if (word == null) throw new RangeError(`${effectPath}.cards.orNameWords must list words`);
            subtypeName(word, `${effectPath}.cards.orNameWords`);
          });
        }
      }
      if (candidate.condition != null) throw new RangeError(`${effectPath} cannot depend on a condition`);
      return;
    }
    if (value.op === 'provide') {
      onlyKeys(value, ['op', 'mana', 'elements', 'opponent', 'per'], effectPath);
      if (value.opponent !== undefined && value.opponent !== true) {
        throw new RangeError(`${effectPath}.opponent must be true when defined`);
      }
      if (value.per !== undefined) {
        if (!isRecord(value.per) || Object.keys(value.per).join() !== 'count') {
          throw new RangeError(`${effectPath}.per must count units of any type`);
        }
        validateCohort(value.per.count, `${effectPath}.per.count`);
        if ((value.per.count as Record<string, unknown>).subtype != null) {
          throw new RangeError(`${effectPath}.per must count units of any type`);
        }
      }
      if ((value.mana === undefined && value.elements === undefined)
        || (value.mana !== undefined && (!Number.isInteger(value.mana)
          || (value.mana as number) < 1 || (value.mana as number) > 20))
        || (value.elements !== undefined && !elementList(value.elements))) {
        throw new RangeError(`${effectPath} must provide 1-20 mana or 1-8 thresholds`);
      }
      if (candidate.condition != null) throw new RangeError(`${effectPath} cannot depend on a condition`);
      return;
    }
    if (value.op === 'change-costs') {
      onlyKeys(value, ['op', 'cards', 'more', 'less', 'to'], effectPath);
      const { cards, less, more, to } = value;
      const amount = more ?? less;
      if (!isRecord(cards) || (cards.kind !== 'minion' && cards.kind !== 'spell')
        || (cards.rarity !== undefined && !RARITIES.includes(cards.rarity as CardRarity))) {
        throw new RangeError(`${effectPath}.cards is unsupported`);
      }
      onlyKeys(cards, ['kind', 'rarity'], `${effectPath}.cards`);
      if ((more === undefined) === (less === undefined) || !Number.isInteger(amount)
        || (amount as number) < 1 || (amount as number) > 20) {
        throw new RangeError(`${effectPath} must be 1-20 more or less`);
      }
      if (to !== undefined && ((to !== 'source' && to !== 'near-source') || cards.kind !== 'minion')) {
        throw new RangeError(`${effectPath}.to is unsupported`);
      }
      if (candidate.condition != null) throw new RangeError(`${effectPath} cannot depend on a condition`);
      return;
    }
    if (value.op === 'suppress-site') {
      onlyKeys(value, ['op', 'sites', 'how'], effectPath);
      if (!['source', 'ahead-of-source', 'others-near-source'].includes(value.sites as string)) {
        throw new RangeError(`${effectPath}.sites is unsupported`);
      }
      if (value.how !== 'silenced' && value.how !== 'disabled') {
        throw new RangeError(`${effectPath}.how is unsupported`);
      }
      return;
    }
    if (['lose-power', 'lose-keyword', 'strip-mark', 'suppress'].includes(value.op as string)) {
      const own = { 'lose-power': ['amount'], 'lose-keyword': ['keyword'], 'strip-mark': ['mark', 'sites'],
        suppress: ['how'] }[value.op as 'suppress'];
      onlyKeys(value, ['op', 'recipients', ...own], effectPath);
      if (value.recipients === 'self' || value.recipients === 'bearer') {
        throw new RangeError(`${effectPath}.recipients must be a query`);
      }
      validateCohort(value.recipients, `${effectPath}.recipients`);
      if ((value.recipients as Record<string, unknown>).kind !== 'minion') {
        throw new RangeError(`${effectPath}.recipients must be kind minion`);
      }
      if (value.op === 'lose-power' ? !Number.isInteger(value.amount)
        || (value.amount as number) < 1 || (value.amount as number) > 100
        : value.op === 'lose-keyword' ? !['airborne', 'charge', 'stealth'].includes(value.keyword as string)
          : value.op === 'suppress' ? value.how !== 'silenced' && value.how !== 'disabled'
            : (value.mark !== 'stealth' && value.mark !== 'ward')
              || (value.sites !== undefined && (value.sites !== true || value.mark !== 'ward'))) {
        throw new RangeError(`${effectPath} is unsupported`);
      }
      if (value.op === 'suppress' && candidate.condition != null) {
        throw new RangeError(`${effectPath} cannot depend on a condition`);
      }
      return;
    }
    if (value.op === 'linked-to-void') {
      onlyKeys(value, ['op'], effectPath);
      return;
    }
    if (value.op === 'no-crossing') {
      onlyKeys(value, ['op', 'border', 'controller'], effectPath);
      if (value.border !== 'into-source' && value.border !== 'ahead-of-source') {
        throw new RangeError(`${effectPath}.border is unsupported`);
      }
      if (value.controller !== undefined && !controllers.includes(value.controller as string)) {
        throw new RangeError(`${effectPath}.controller is unsupported`);
      }
      return;
    }
    if (value.op === 'cannot') {
      onlyKeys(value, ['op', 'act', 'recipients'], effectPath);
      if (!(STATIC_ACTS as readonly unknown[]).includes(value.act)) {
        throw new RangeError(`${effectPath}.act is unsupported`);
      }
      if (value.recipients === 'self' || value.recipients === 'bearer') {
        if (value.act === 'leave') throw new RangeError(`${effectPath}.recipients must be a query`);
        return;
      }
      if (value.act === 'strike-back') throw new RangeError(`${effectPath}.recipients must be self`);
      validateCohort(value.recipients, `${effectPath}.recipients`);
      if (['untap', 'submerge-or-surface', 'leave'].includes(value.act as string)
        && (value.recipients as Record<string, unknown>).kind !== 'minion') {
        throw new RangeError(`${effectPath}.recipients must be kind minion`);
      }
      return;
    }
    if (value.op === 'replace-damage') {
      onlyKeys(value, ['op', 'recipients', 'from', 'with'], effectPath);
      if (value.recipients !== 'self') throw new RangeError(`${effectPath}.recipients must be self`);
      if (!isRecord(value.from)
        || !['air', 'earth', 'fire', 'water'].includes(value.from.element as string)) {
        throw new RangeError(`${effectPath}.from must name an element`);
      }
      onlyKeys(value.from, ['element'], `${effectPath}.from`);
      const gained = value.with;
      if (!isRecord(gained) || gained.gain !== 'power' || gained.duration !== 'this-turn'
        || !Number.isInteger(gained.amount) || (gained.amount as number) < 1
        || (gained.amount as number) > 100) {
        throw new RangeError(`${effectPath}.with must gain 1-100 power this-turn`);
      }
      onlyKeys(gained, ['gain', 'amount', 'duration'], `${effectPath}.with`);
      if (candidate.condition != null) {
        throw new RangeError(`${effectPath} cannot depend on a condition`);
      }
      return;
    }
    if (value.op === 'prevent-damage') {
      onlyKeys(value, ['op', 'recipients', 'from', 'limit'], effectPath);
      if (value.recipients !== 'self') throw new RangeError(`${effectPath}.recipients must be self`);
      if (value.limit !== undefined && value.limit !== 'first-each-turn') {
        throw new RangeError(`${effectPath}.limit must be first-each-turn`);
      }
      if (value.from !== undefined) {
        if (!isRecord(value.from) || !isRecord(value.from.site)
          || typeof value.from.site.subtype !== 'string') {
          throw new RangeError(`${effectPath}.from must name a site subtype`);
        }
        onlyKeys(value.from, ['site'], `${effectPath}.from`);
        onlyKeys(value.from.site, ['subtype'], `${effectPath}.from.site`);
        subtypeName(value.from.site.subtype, `${effectPath}.from.site.subtype`);
        if (value.limit !== undefined) throw new RangeError(`${effectPath} cannot use both from and limit`);
      }
      if (candidate.condition != null && (candidate.condition !== 'source-attacking'
        || value.from !== undefined || value.limit !== undefined)) {
        throw new RangeError(`${effectPath} cannot depend on a condition`);
      }
      return;
    }
    if (value.op !== 'mod-power') {
      const own = { 'grant-keyword': ['keyword', 'whileSummoned'], 'grant-ranged': ['steps'],
        'mod-movement': ['amount'], 'no-power': [] as string[], 'free-steps': ['between'],
        'joined-edges': ['edges'] }[value.op as 'no-power'];
      onlyKeys(value, ['op', 'recipients', ...own], effectPath);
      if (value.op === 'grant-keyword') {
        if (!['airborne', 'charge', 'lethal', 'burrowing', 'submerge', 'voidwalk', 'spellcaster']
          .includes(value.keyword as string)) {
          throw new RangeError(`${effectPath}.keyword is unsupported`);
        }
        if (value.keyword === 'spellcaster' && host === 'minion') {
          throw new RangeError(`${effectPath}.keyword spellcaster cannot come from a minion`);
        }
        if (value.whileSummoned !== undefined && (value.whileSummoned !== true || host === 'minion'
          || value.keyword !== 'burrowing' || !isRecord(value.recipients)
          || (value.recipients.controller ?? 'any') !== 'any')) {
          throw new RangeError(`${effectPath}.whileSummoned is unsupported here`);
        }
      }
      if (value.op === 'free-steps' && !['water', 'empty-land', 'sideways'].includes(value.between as string)) {
        throw new RangeError(`${effectPath}.between is unsupported`);
      }
      if (value.op === 'joined-edges' && !['top-bottom', 'sides', 'both'].includes(value.edges as string)) {
        throw new RangeError(`${effectPath}.edges is unsupported`);
      }
      if (value.op === 'grant-ranged' && (!Number.isInteger(value.steps)
        || (value.steps as number) < 1 || (value.steps as number) > 255)) {
        throw new RangeError(`${effectPath}.steps must be 1-255`);
      }
      if (value.op === 'mod-movement' && (!Number.isInteger(value.amount)
        || (value.amount as number) < 1 || (value.amount as number) > 100)) {
        throw new RangeError(`${effectPath}.amount must be 1-100`);
      }
      if (value.recipients !== 'self' && value.recipients !== 'bearer') {
        validateCohort(value.recipients, `${effectPath}.recipients`);
        if (value.op !== 'mod-movement' && value.op !== 'joined-edges' && (value.recipients as Record<string, unknown>).kind !== 'minion') {
          throw new RangeError(`${effectPath}.recipients must be kind minion`);
        }
      }
      return;
    }
    const unknown = Object.keys(value)
      .find((key) => !['op', 'recipients', 'amount', 'per'].includes(key));
    if (unknown !== undefined) throw new RangeError(`${effectPath}.${unknown} is unsupported`);
    if (typeof value.amount !== 'number' || !Number.isInteger(value.amount)
      || value.amount < 1 || value.amount > 100) {
      throw new RangeError(`${effectPath}.amount must be 1-100`);
    }
    if (value.recipients !== 'self' && value.recipients !== 'bearer') {
      validateCohort(value.recipients, `${effectPath}.recipients`);
    }
    if (value.per != null) {
      const per = value.per;
      const keys = isRecord(per) ? Object.keys(per) : [];
      if (!isRecord(per) || keys.length !== 1) {
        throw new RangeError(`${effectPath}.per must count units, sites or cemetery cards`);
      }
      if (keys[0] === 'count') {
        validateCohort(per.count, `${effectPath}.per.count`);
      } else if (keys[0] === 'cemetery') {
        const cemetery = per.cemetery;
        if (!isRecord(cemetery)) {
          throw new RangeError(`${effectPath}.per.cemetery must be an object`);
        }
        onlyKeys(cemetery, ['subtype', 'cardId'], `${effectPath}.per.cemetery`);
        subtypeName(cemetery.subtype, `${effectPath}.per.cemetery.subtype`);
        if (cemetery.cardId != null
          && (typeof cemetery.cardId !== 'string' || cemetery.cardId.length === 0)) {
          throw new RangeError(`${effectPath}.per.cemetery.cardId must be a card id`);
        }
      } else if (keys[0] === 'sourceSites') {
        const query = per.sourceSites;
        if (!isRecord(query) || !['adjacent', 'nearby'].includes(query.relation as string)
          || (query.element !== undefined && !['air', 'earth', 'fire', 'water'].includes(query.element as string))) {
          throw new RangeError(`${effectPath}.per.sourceSites is unsupported`);
        }
        onlyKeys(query, ['relation', 'element'], `${effectPath}.per.sourceSites`);
      } else if (per.wards !== 'realm' && per.voids !== 'source-row' && keys[0] !== 'sites' && !((keys[0] === 'bodyOfWater' || keys[0] === 'connectedLand') && per[keys[0]] === 'source')) {
        throw new RangeError(`${effectPath}.per must count units, sites, cemetery cards, a body of water or connected land`);
      }
    }
  });
}

/** Mirrors the Rust `check_trap`: mana at most, one use, and steps that work from a site. */
function validateTrapProgram(value: unknown, path: string): void {
  validateActivatedProgram(value, path, true);
  if (value.limit !== 'once-per-game') throw new RangeError(`${path}.limit must be once-per-game for a Trap`);
  if ((value.cost ?? []).some(({ cost }) => cost !== 'mana')) {
    throw new RangeError(`${path}.cost must be mana for a Trap`);
  }
  value.program.effects.forEach((effect, index) => {
    const settled = effect.op === 'damage'
      ? typeof effect.amount === 'number' && !('disables' in effect)
      : ['carry-forward', 'choose-direction', 'choose-site', 'choose-unit', 'destroy', 'projectile', 'roll-from-collection', 'skip-next-untap',
        'swap-sites', 'tap', 'throw'].includes(effect.op);
    if (!settled) throw new RangeError(`${path}.effects[${index}] is unsupported for a Trap`);
  });
}

/** Mirrors the Rust `check_site_activation`: what a site may pay, and what it may do for that. */
function validateSiteActivatedProgram(value: unknown, path: string): void {
  validateActivatedProgram(value, path, true);
  const costs = value.cost ?? [];
  if (value.limit === 'once-per-game') throw new RangeError(`${path}.limit once-per-game goes with a Trap`);
  const { effects } = value.program;
  if (effects.some(({ op }) => op === 'transform-self' || op === 'place-rubble')) {
    if (costs.length > 0 || value.limit != null) {
      throw new RangeError(`${path} a site that transforms has no cost or limit`);
    }
    if (effects.length !== 2 || effects[0]!.op !== 'transform-self' || effects[1]!.op !== 'place-rubble'
      || value.program.selection != null) {
      throw new RangeError(`${path} a site that transforms does only transform-self and then place-rubble`);
    }
    return;
  }
  const sacrifices = costs.some(({ cost }) => cost === 'sacrifice-self');
  if (costs.some(({ cost }) => cost !== 'sacrifice-self')) {
    throw new RangeError(`${path}.cost is unsupported for site activated programs`);
  }
  value.program.effects.forEach((effect, index) => {
    let settled = !sacrifices && ['choose-site', 'choose-unit', 'flood-site', 'push', 'step', 'swap-sites', 'throw'].includes(effect.op);
    if (effect.op === 'damage' && typeof effect.amount === 'number'
      && typeof effect.recipients === 'object' && 'query' in effect.recipients) {
      const { query } = effect.recipients;
      settled = query.area === 'sites-near-source' && query.subtype == null
        && query.withoutKeyword == null && query.disabled === undefined && query.excludeSource !== true;
    }
    if (!settled) {
      throw new RangeError(`${path}.effects[${index}] is unsupported for site activated programs`);
    }
    if (effect.op === 'flood-site' && effect.duration === 'until-used-again') {
      throw new RangeError(`${path} a flood until used again requires an avatar source`);
    }
  });
  if (value.program.selection !== undefined && value.program.selection !== null) {
    throw new RangeError(`${path} declared selection is unsupported for site activated programs`);
  }
}

function validateCardFilter(value: unknown, path: string): void {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) throw new RangeError(`${path} must be an object`);
  const cards = value as Record<string, unknown>;
  if (Object.keys(cards).some((key) => !['airborne', 'card', 'evil', 'kind', 'maxCost', 'orNameWords', 'rarity', 'subtypes']
    .includes(key))) {
    throw new RangeError(`${path} has an unknown field`);
  }
  const words = (list: unknown) => list === undefined || (Array.isArray(list) && list.length >= 1 && list.length <= 8
    && list.every((word) => typeof word === 'string' && word.length >= 1 && new TextEncoder().encode(word).length <= 32));
  if ((cards.card !== undefined && (typeof cards.card !== 'string' || !cards.card))
    || (cards.kind !== undefined && !['artifact', 'aura', 'magic', 'minion', 'site', 'spell'].includes(cards.kind as string))
    || (cards.rarity !== undefined && !['ordinary', 'exceptional', 'elite', 'unique'].includes(cards.rarity as string))
    || !words(cards.subtypes) || !words(cards.orNameWords)
    || (cards.subtypes !== undefined && !['minion', 'artifact'].includes(cards.kind as string))
    || (['airborne', 'evil', 'maxCost', 'orNameWords'].some((key) => cards[key] !== undefined) && cards.kind !== 'minion')
    || ['airborne', 'evil'].some((key) => cards[key] !== undefined && cards[key] !== true)
    || (cards.maxCost !== undefined && (!Number.isInteger(cards.maxCost) || Number(cards.maxCost) < 0
      || Number(cards.maxCost) > 255))) {
    throw new RangeError(`${path} is unsupported`);
  }
}

/** A site targets a site and damages the minions atop it; every other step stays refused. */
function validateSiteGenesisProgram(
  program: unknown,
  path: string,
): asserts program is EffectProgram {
  validateEffectProgram(program, path, undefined, 'site-genesis');
  if (program.selection?.kind === 'unit' && program.selection.relation === 'source-body-of-water'
    && !program.optionalSelection && program.effects.length === 1 && program.effects[0]?.op === 'step') {
    return;
  }
  if (program.selection == null && program.effects.length === 2 && program.effects[0]!.op === 'choose-direction'
    && program.effects[0]!.sideways === true && program.effects[1]!.op === 'special') {
    return;
  }
  if (program.selection == null && program.effects.length >= 1 && program.effects.every((effect) =>
    effect.op === 'choose-card' || effect.op === 'move-card' || effect.op === 'may'
    || (effect.op === 'special' && ['hold-card', 'raise-both', 'destroy-arms-near', 'trade-held-card',
      'reveal-opponent-hand'].includes(effect.what)))) {
    return;
  }
  if (program.selection == null && program.effects.some((effect) => effect.op === 'special' && effect.what === 'pay-one')
    && program.effects.every((effect) => ['may', 'choose-unit'].includes(effect.op)
      || (effect.op === 'special' && effect.what === 'pay-one')
      || (effect.op === 'conjure-token' && effect.destination === 'source')
      || ((effect.op === 'tap' || effect.op === 'give-ward') && effect.recipients === 'chosen'))) {
    return;
  }
  if (program.selection == null && program.effects.length >= 1 && program.effects.every((effect) =>
    effect.op === 'may' || effect.op === 'provide-affinity' || (effect.op === 'special' && effect.what === 'done'))) {
    return;
  }
  if (program.selection == null && program.effects.length === 2 && program.effects[0]!.op === 'choose-card'
    && program.effects[1]!.op === 'bring-in-card' && program.effects[1]!.at === 'source') {
    return;
  }
  if (program.selection == null && program.effects.length === 1
    && ['break-wards-nearby', 'cast-card', 'provide-affinity', 'raise-damage-nearby', 'cast-from-collection', 'cast-marked-from-collection', 'reactivate-genesis', 'shield-nearby', 'use-trap-again'].includes(program.effects[0]!.op)) {
    return;
  }
  if (program.selection == null && program.effects.length >= 1 && program.effects.every((effect) =>
    effect.op === 'raise-costs-next-turn' || effect.op === 'draw'
    || (effect.op === 'if' && 'fewer-sites-than-opponent' in effect.condition) || effect.op === 'lose-life' || effect.op === 'heal'
    || (['tap', 'untap', 'skip-next-untap', 'give-stealth', 'give-ward'].includes(effect.op)
      && typeof (effect as { recipients: unknown }).recipients === 'object'))) {
    return;
  }
  const [choice, mark] = program.effects;
  if (program.selection == null && program.effects.length === 2 && choice?.op === 'choose-unit'
    && choice.kind === 'minion' && choice.alliedOnly === true && choice.excludeSource !== true
    && (mark?.op === 'give-stealth' || mark?.op === 'give-ward') && mark.recipients === 'chosen') {
    return;
  }
  if (program.selection?.kind !== 'site') {
    throw new RangeError(`${path} requires site selection for site Genesis programs`);
  }
  if (program.optionalSelection === true) {
    throw new RangeError(`${path}.optionalSelection is unsupported for site Genesis programs`);
  }
  if (program.effects.length < 1 || program.effects.length > 64) {
    throw new RangeError(`${path}.effects must contain 1-64 operations`);
  }
  program.effects.forEach((effect, index) => {
    const query = effect.op === 'damage' && typeof effect.amount === 'number'
      && Number.isInteger(effect.amount) && effect.amount >= 1 && effect.amount <= 255
      && typeof effect.recipients === 'object' && 'query' in effect.recipients
      && Object.keys(effect.recipients).length === 1
      ? effect.recipients.query : undefined;
    const extra = Object.keys(query ?? {}).find((key) =>
      !['area', 'controller', 'excludeCaster', 'excludeSource', 'kind', 'orSubtype', 'relation', 'subtype',
        'withoutKeyword'].includes(key));
    if (extra) throw new RangeError(`${path}.effects[${index}].recipients.query.${extra} is unsupported`);
    if (query?.area !== 'location' || query.kind !== 'minion'
      || (query.relation != null && query.relation !== 'source-site')
      || query.subtype != null || query.orSubtype != null || query.withoutKeyword != null
      || (query.excludeSource !== undefined && query.excludeSource !== false)
      || (query.controller !== undefined
        && !['any', 'allied', 'enemy'].includes(query.controller))) {
      throw new RangeError(`${path}.effects[${index}] is unsupported for site Genesis programs`);
    }
  });
}

function cloneEffectProgram<T extends EffectProgram | StaticProgram | ActivatedProgram>(program: T): T {
  const copy = structuredClone(program);
  const omitDefault = (value: unknown): void => {
    if (value === null || typeof value !== 'object') return;
    if (Array.isArray(value)) {
      value.forEach(omitDefault);
      return;
    }
    const object = value as Record<string, unknown>;
    if (object.excludeCaster === false) delete object.excludeCaster;
    Object.values(object).forEach(omitDefault);
  };
  omitDefault(copy);
  return copy;
}

function isValidSubtypeName(value: unknown): value is string {
  return typeof value === 'string'
    && value.length > 0
    && value === value.trim()
    && Buffer.byteLength(value, 'utf8') <= 64
    && !/\p{Cc}/u.test(value);
}

function validateSubtypeName(value: unknown, path: string): asserts value is string {
  if (!isValidSubtypeName(value)) {
    throw new RangeError(`${path} must be a trimmed string of 1-64 UTF-8 bytes without controls`);
  }
}

function validateNearbyDamagePrevention(value: unknown, path: string): asserts value is NearbyDamagePrevention {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new RangeError(`${path} must be an object`);
  }
  const candidate = value as Record<string, unknown>;
  const unknown = Object.keys(candidate).find((field) => ![
    'alliedOnly',
    'recipientSubtype',
    'takesLessDamage',
    'preventsDamageFrom',
    'preventsDamageFromUnitsWithPowerAtLeast',
  ].includes(field));
  if (unknown) throw new RangeError(`${path}.${unknown} is unsupported`);
  if (candidate.alliedOnly !== undefined && candidate.alliedOnly !== true) {
    throw new RangeError(`${path}.alliedOnly must be true when defined`);
  }
  if (candidate.recipientSubtype !== undefined) {
    validateSubtypeName(candidate.recipientSubtype, `${path}.recipientSubtype`);
  }
  const selectorCount = Number(candidate.takesLessDamage !== undefined)
    + Number(candidate.preventsDamageFrom !== undefined)
    + Number(candidate.preventsDamageFromUnitsWithPowerAtLeast !== undefined);
  if (selectorCount !== 1) {
    throw new RangeError(`${path} must define exactly one prevention selector`);
  }
  if (candidate.takesLessDamage !== undefined
    && (typeof candidate.takesLessDamage !== 'number'
      || !Number.isSafeInteger(candidate.takesLessDamage)
      || candidate.takesLessDamage < 1
      || candidate.takesLessDamage > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.takesLessDamage must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (candidate.preventsDamageFrom !== undefined
    && !DAMAGE_PREVENTION_SOURCES.includes(candidate.preventsDamageFrom as DamagePreventionSource)) {
    throw new RangeError(`${path}.preventsDamageFrom is unsupported`);
  }
  if (candidate.preventsDamageFromUnitsWithPowerAtLeast !== undefined
    && (typeof candidate.preventsDamageFromUnitsWithPowerAtLeast !== 'number'
      || !Number.isSafeInteger(candidate.preventsDamageFromUnitsWithPowerAtLeast)
      || candidate.preventsDamageFromUnitsWithPowerAtLeast < 1
      || candidate.preventsDamageFromUnitsWithPowerAtLeast > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.preventsDamageFromUnitsWithPowerAtLeast must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
}

function rejectUnknownThresholds(
  thresholds: GameThresholds,
  path: string,
  elements: readonly GameElement[],
): void {
  const unknown = Object.keys(thresholds).find((field) => !elements.includes(field as GameElement));
  if (unknown) throw new RangeError(`${path}.thresholds.${unknown} is unsupported`);
}

function validateSiteAffinity(
  affinity: unknown,
  path: string,
  elements: readonly GameElement[],
): asserts affinity is GameThresholds {
  if (affinity === null || typeof affinity !== 'object' || Array.isArray(affinity)) {
    throw new RangeError(`${path}.siteAffinity must be an object`);
  }
  const candidate = affinity as Record<string, unknown>;
  const fields = ['air', 'earth', 'fire', 'water'] as const;
  const unknown = Object.keys(candidate).find((field) => !fields.includes(field as typeof fields[number]));
  if (unknown || Object.keys(candidate).length !== fields.length) {
    throw new RangeError(`${path}.siteAffinity must contain exactly air, earth, fire, and water`);
  }
  for (const element of fields) {
    const value = candidate[element];
    if (typeof value !== 'number'
      || !Number.isSafeInteger(value)
      || value < 0
      || value > MAX_COMBAT_STAT) {
      throw new RangeError(`${path}.siteAffinity.${element} must be a safe integer between 0 and ${MAX_COMBAT_STAT}`);
    }
    if ((value > 0) !== elements.includes(element)) {
      throw new RangeError(`${path}.siteAffinity.${element} must match printed elements membership`);
    }
  }
}

const FORM_FIELDS = [
  'attack', 'cardType', 'defense', 'elements', 'form', 'manaCost', 'provides', 'subtypes', 'thresholds',
];

/** A site's minion form has no cost, no threshold and no ability, and lists what it is. */
function validateForm(card: Extract<GameCardDefinition, { cardType: 'minion' }>, path: string): void {
  if (card.form === undefined) return;
  if (card.form !== true) throw new RangeError(`${path}.form must be true when defined`);
  const extra = Object.keys(card).find((field) => !FORM_FIELDS.includes(field));
  if (extra !== undefined) throw new RangeError(`${path}.${extra} is unsupported for the form of a site`);
  if (card.manaCost !== null) throw new RangeError(`${path}.manaCost must be null for the form of a site`);
  if (Object.values(card.thresholds).some((threshold) => threshold !== 0)) {
    throw new RangeError(`${path}.thresholds must be zero for the form of a site`);
  }
  if (card.elements === undefined || card.subtypes === undefined) {
    throw new RangeError(`${path} the form of a site must list its elements and subtypes`);
  }
}

function validateMinionMetadata(
  card: Extract<GameCardDefinition, { cardType: 'minion' }>,
  path: string,
  elements: readonly GameElement[],
): void {
  if (card.spellcasterElements !== undefined) {
    if (card.spellcaster !== true) {
      throw new RangeError(`${path}.spellcasterElements requires spellcaster`);
    }
    const spellcasterElements = card.spellcasterElements;
    if (!Array.isArray(spellcasterElements)
      || spellcasterElements.length < 1
      || spellcasterElements.some((element) => !elements.includes(element))
      || new Set(spellcasterElements).size !== spellcasterElements.length
      || spellcasterElements.some((element, index) =>
        elements.indexOf(element) <= elements.indexOf(spellcasterElements[index - 1]!))) {
      throw new RangeError(`${path}.spellcasterElements must contain unique elements in canonical order`);
    }
  }
  if (card.entersCarrying !== undefined) {
    if (!Array.isArray(card.entersCarrying) || card.entersCarrying.length < 1 || card.entersCarrying.length > 32) {
      throw new RangeError(`${path}.entersCarrying must contain 1-32 card references`);
    }
    card.entersCarrying.forEach((cardId, index) => requireCardId(cardId, `${path}.entersCarrying[${index}]`));
  }
  validateCardCharacteristics(card, path, elements);
  const subtypes = card.subtypes;
  if (subtypes === undefined) return;
  for (const [field, subtype] of [['demon', 'Demon'], ['mortal', 'Mortal'], ['undead', 'Undead']] as const) {
    if (card[field] === true && !subtypes.includes(subtype)) {
      throw new RangeError(`${path}.${field} must agree with subtypes`);
    }
  }
}

function validateCardCharacteristics(
  card: Readonly<{ elements?: readonly GameElement[]; subtypes?: readonly string[] }>,
  path: string,
  elements: readonly GameElement[],
): void {
  const cardElements = card.elements;
  if (cardElements !== undefined
    && (!Array.isArray(cardElements)
      || cardElements.some((element) => !elements.includes(element))
      || new Set(cardElements).size !== cardElements.length
      || cardElements.some((element, index) => elements.indexOf(element) <= elements.indexOf(cardElements[index - 1]!)))) {
    throw new RangeError(`${path}.elements must contain unique elements in canonical order`);
  }
  const subtypes = card.subtypes;
  if (subtypes === undefined) return;
  if (!Array.isArray(subtypes) || subtypes.length > 32) {
    throw new RangeError(`${path}.subtypes must contain at most 32 strings`);
  }
  if (subtypes.some((subtype) => !isValidSubtypeName(subtype))) {
    throw new RangeError(`${path}.subtypes must contain trimmed strings of 1-64 characters/bytes without controls`);
  }
  if (subtypes.some((subtype, index) => index > 0
    && Buffer.compare(Buffer.from(subtypes[index - 1]!, 'utf8'), Buffer.from(subtype, 'utf8')) >= 0)) {
    throw new RangeError(`${path}.subtypes must be unique and sorted`);
  }
}

function validateArtifactMetadata(
  card: Extract<GameCardDefinition, { cardType: 'artifact' }>,
  path: string,
  elements: readonly GameElement[],
): void {
  validateCardCharacteristics(card, path, elements);
  if (card.rarity !== undefined && !RARITIES.includes(card.rarity)) {
    throw new RangeError(`${path}.rarity is unsupported`);
  }
}

/** Checks who a lent ability is for, and that its program only does what is worked out for one. */
function validateLentAbility(
  ability: unknown,
  path: string,
  host: GameCardDefinition['cardType'],
): asserts ability is LentAbility {
  const { program, subtype, to, ...rest } = (ability ?? {}) as Record<string, unknown>;
  const hosts: Readonly<Record<string, string>> = {
    'allies-at-site': 'site', bearer: 'artifact', here: 'artifact', 'minions-in-area': 'aura', 'others-at-site': 'minion',
  };
  if (typeof to !== 'string' || !Object.hasOwn(hosts, to) || hosts[to] !== host || Object.keys(rest).length > 0
    || (subtype !== undefined && (typeof subtype !== 'string' || subtype.length === 0))) {
    throw new RangeError(`${path}.to is unsupported`);
  }
  validateEffectProgram(program, `${path}.program`, undefined, 'activated');
  const specials = ['gain-one-mana', 'draw-shown-for-pain', 'destroy-chosen-card',
    ...(host === 'artifact' ? ['throw-lender'] : []), ...(host === 'minion' ? ['roll-for-spells'] : [])];
  const plain = ['choose-card', 'choose-direction', 'projectile', 'damage', 'heal', 'draw-card', 'draw'];
  if (!(program as EffectProgram).effects.every((effect) =>
    plain.includes(effect.op) || (effect.op === 'special' && specials.includes(effect.what)))) {
    throw new RangeError(`${path}.program does something not worked out for a lent ability`);
  }
}

/** Works out what the event gives the program, and that the program only does what is worked out. */
function validateMomentAbility(
  ability: unknown,
  path: string,
  host: GameCardDefinition['cardType'],
): asserts ability is MomentAbility {
  const record = (value: unknown): Record<string, unknown> =>
    value !== null && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
  const { program, when, ...rest } = record(ability);
  const [moment, ...others] = Object.keys(record(when));
  const details = record(when)[moment!];
  const hosts: Readonly<Record<string, readonly string[]>> = {
    'bearer-casts-magic-on-ally': ['artifact'],
    'caster-casts': ['artifact', 'avatar', 'minion'],
    'comes-up': ['minion'],
    'first-fight': ['minion'],
    'kills-in-attack': ['avatar', 'minion'],
    'minion-dies-nearby': ['artifact', 'avatar', 'minion', 'site'],
    'player-draws': ['artifact', 'avatar', 'minion', 'site'],
    'source-damaged': ['minion'],
  };
  const flags: Readonly<Record<string, readonly string[]>> = {
    'minion-dies-nearby': ['drowned', 'enemy'], 'player-draws': ['opponent'],
  };
  if (Object.keys(rest).length > 0 || others.length > 0 || moment === undefined
    || !hosts[moment]?.includes(host)
    || details === null || typeof details !== 'object' || Array.isArray(details)
    || Object.entries(details).some(([key, value]) => value !== true || !flags[moment]?.includes(key))) {
    throw new RangeError(`${path}.when is unsupported`);
  }
  const given = moment === 'minion-dies-nearby'
    ? [{ op: 'choose-location', relation: 'nearby' }]
    : moment === 'bearer-casts-magic-on-ally'
      ? [{ alliedOnly: true, kind: 'minion', op: 'choose-unit', relation: 'nearby' }] : [];
  const effects = record(program).effects;
  validateEffectProgram(
    { ...record(program), effects: Array.isArray(effects) ? [...given, ...effects as unknown[]] : effects },
    `${path}.program`, undefined, 'genesis',
  );
  const worked = (effects as readonly EffectProgramEffect[]).every((effect) =>
    ['may', 'if', 'heal', 'lose-life', 'draw', 'draw-card', 'choose-unit', 'choose-site'].includes(effect.op)
    || (effect.op === 'damage' && effect.recipients === 'chosen')
    || (effect.op === 'special' && ['set-off-genesis', 'untap-source', 'done-unless-chosen'].includes(effect.what))
    || (effect.op === 'give-ward' && effect.recipients === 'chosen')
    || (effect.op === 'summon-token' && effect.count === 1
      && (effect.destination as unknown) === 'chosen-location'));
  if (!worked || record(program).selection !== undefined) {
    throw new RangeError(`${path}.program does something not worked out for this trigger`);
  }
}

export function validateCardDefinition(card: GameCardDefinition, path: string): void {
  const elements: readonly GameElement[] = ['earth', 'fire', 'water', 'air'];
  if (Object.prototype.hasOwnProperty.call(card, 'genesisDrawSpell')) {
    throw new RangeError(`${path}.genesisDrawSpell is obsolete; use genesisDrawSpells`);
  }
  rejectUnknownCardFields(card, path);
  if ('lentProgram' in card && card.lentProgram !== undefined) {
    validateLentAbility(card.lentProgram, `${path}.lentProgram`, card.cardType);
  }
  if ('whenProgram' in card && card.whenProgram !== undefined) {
    validateMomentAbility(card.whenProgram, `${path}.whenProgram`, card.cardType);
  }
  if (card.cardType === 'avatar') {
    if (card.staticProgram !== undefined) {
      validateStaticProgram(card.staticProgram, `${path}.staticProgram`, card.cardType);
    }
    if (typeof card.drawSpell !== 'boolean') throw new RangeError(`${path}.drawSpell must be boolean`);
    if (card.earthSitePlayCreatesAdjacentRubble !== undefined
      && card.earthSitePlayCreatesAdjacentRubble !== true) {
      throw new RangeError(`${path}.earthSitePlayCreatesAdjacentRubble must be true when defined`);
    }
    if (card.activatedProgram !== undefined) {
      validateActivatedProgram(card.activatedProgram, `${path}.activatedProgram`);
      rejectSourceDamageHeal(card.activatedProgram, `${path}.activatedProgram`);
      const { selection } = card.activatedProgram.program;
      if (selection?.kind === 'unit' && selection.power !== undefined) {
        throw new RangeError(`${path}.activatedProgram selection power requires a minion source`);
      }
    }
    if (card.replaceAdjacentRubbleWithTopAtlasSite !== undefined
      && card.replaceAdjacentRubbleWithTopAtlasSite !== true) {
      throw new RangeError(`${path}.replaceAdjacentRubbleWithTopAtlasSite must be true when defined`);
    }
    if (card.tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn !== undefined
      && card.tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn !== true) {
      throw new RangeError(
        `${path}.tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn must be true when defined`,
      );
    }
    if (card.takesLessDamage !== undefined
      && (!Number.isSafeInteger(card.takesLessDamage)
        || card.takesLessDamage < 1
        || card.takesLessDamage > MAX_COMBAT_STAT)) {
      throw new RangeError(
        `${path}.takesLessDamage must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
      );
    }
    for (const field of ['attack', 'defense', 'life'] as const) {
      if (!Number.isSafeInteger(card[field])
        || card[field] < (field === 'life' ? 1 : 0)
        || card[field] > MAX_COMBAT_STAT) {
        throw new RangeError(`${path}.${field} must be a safe integer between ${field === 'life' ? 1 : 0} and ${MAX_COMBAT_STAT}`);
      }
    }
    return;
  }
  if (card.cardType === 'site') {
    validateCardCharacteristics(card, path, elements);
    if (card.staticProgram !== undefined) {
      validateStaticProgram(card.staticProgram, `${path}.staticProgram`, card.cardType);
    }
    if (card.genesisCastMinionsUpToPowerTwoToAnySiteThisTurn !== undefined
      && typeof card.genesisCastMinionsUpToPowerTwoToAnySiteThisTurn !== 'boolean') {
      throw new RangeError(`${path}.genesisCastMinionsUpToPowerTwoToAnySiteThisTurn must be boolean`);
    }
    if (card.airborneMinionsAtopMoveFreelyAway !== undefined
      && card.airborneMinionsAtopMoveFreelyAway !== true) {
      throw new RangeError(
        `${path}.airborneMinionsAtopMoveFreelyAway must be true when defined`,
      );
    }
    if (card.blocksGroundMinionEntryWhileMinionAtop !== undefined
      && card.blocksGroundMinionEntryWhileMinionAtop !== true) {
      throw new RangeError(
        `${path}.blocksGroundMinionEntryWhileMinionAtop must be true when defined`,
      );
    }
    if (card.cannotBeMovedDestroyedOrModified !== undefined
      && card.cannotBeMovedDestroyedOrModified !== true) {
      throw new RangeError(
        `${path}.cannotBeMovedDestroyedOrModified must be true when defined`,
      );
    }
    if (card.flyToNearbyVoidOncePerTurnAtAirThreshold !== undefined
      && card.flyToNearbyVoidOncePerTurnAtAirThreshold !== 3) {
      throw new RangeError(
        `${path}.flyToNearbyVoidOncePerTurnAtAirThreshold must be 3`,
      );
    }
    if (card.preventsUnitsWithPowerAtLeastFromEntering !== undefined
      && (!Number.isSafeInteger(card.preventsUnitsWithPowerAtLeastFromEntering)
        || card.preventsUnitsWithPowerAtLeastFromEntering < 1
        || card.preventsUnitsWithPowerAtLeastFromEntering > MAX_COMBAT_STAT)) {
      throw new RangeError(
        `${path}.preventsUnitsWithPowerAtLeastFromEntering must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
      );
    }
    if (!Array.isArray(card.elements)
      || card.elements.some((element) => !elements.includes(element))
      || new Set(card.elements).size !== card.elements.length
      || card.elements.some((element, index) => elements.indexOf(element) <= elements.indexOf(card.elements[index - 1]!))) {
      throw new RangeError(`${path}.elements must contain unique elements in canonical order`);
    }
    if (card.siteAffinity !== undefined) validateSiteAffinity(card.siteAffinity, path, card.elements);
    if (card.genesisGainMana !== undefined
      && (!Number.isSafeInteger(card.genesisGainMana)
        || card.genesisGainMana < 1
        || card.genesisGainMana > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.genesisGainMana must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.genesisGainManaIfOnlyControlledCopy !== undefined
      && card.genesisGainManaIfOnlyControlledCopy !== 1) {
      throw new RangeError(`${path}.genesisGainManaIfOnlyControlledCopy must be 1`);
    }
    if (card.genesisGainManaPerSite !== undefined) {
      const query = card.genesisGainManaPerSite;
      const unknown = Object.keys(query).find((field) =>
        !['controller', 'occupant', 'sameCard', 'scope'].includes(field));
      if (unknown) throw new RangeError(`${path}.genesisGainManaPerSite.${unknown} is unsupported`);
      if (!['adjacent', 'nearby', 'realm'].includes(query.scope)) {
        throw new RangeError(`${path}.genesisGainManaPerSite.scope is unsupported`);
      }
      if (query.controller !== undefined
        && !['any', 'controlled', 'enemy'].includes(query.controller)) {
        throw new RangeError(`${path}.genesisGainManaPerSite.controller is unsupported`);
      }
      if (query.occupant !== undefined
        && !['any', 'enemyAtop'].includes(query.occupant)) {
        throw new RangeError(`${path}.genesisGainManaPerSite.occupant is unsupported`);
      }
      if (query.sameCard !== undefined && typeof query.sameCard !== 'boolean') {
        throw new RangeError(`${path}.genesisGainManaPerSite.sameCard must be boolean`);
      }
    }
    if (card.genesisHealNearbyAvatars !== undefined
      && card.genesisHealNearbyAvatars !== 3) {
      throw new RangeError(`${path}.genesisHealNearbyAvatars must be 3`);
    }
    if (card.genesisImmobilizeNearbyUntilNextTurn !== undefined
      && card.genesisImmobilizeNearbyUntilNextTurn !== true) {
      throw new RangeError(
        `${path}.genesisImmobilizeNearbyUntilNextTurn must be true when defined`,
      );
    }
    if (card.isRiver !== undefined && card.isRiver !== true) {
      throw new RangeError(`${path}.isRiver must be true when defined`);
    }
    if (card.isTower !== undefined && card.isTower !== true) {
      throw new RangeError(`${path}.isTower must be true when defined`);
    }
    if (card.disabledHereUntilLeaving !== undefined && card.disabledHereUntilLeaving !== true) {
      throw new RangeError(`${path}.disabledHereUntilLeaving must be true when defined`);
    }
    if (card.minionsHereGainVoidwalkUntilLeavingVoid !== undefined
      && card.minionsHereGainVoidwalkUntilLeavingVoid !== true) {
      throw new RangeError(
        `${path}.minionsHereGainVoidwalkUntilLeavingVoid must be true when defined`,
      );
    }
    if (card.genesisPayOneManaToSummonToken !== undefined) {
      requireCardId(
        card.genesisPayOneManaToSummonToken,
        `${path}.genesisPayOneManaToSummonToken`,
      );
    }
    if (card.genesisDrawSpellPerAdjacentSameCard !== undefined
      && typeof card.genesisDrawSpellPerAdjacentSameCard !== 'boolean') {
      throw new RangeError(`${path}.genesisDrawSpellPerAdjacentSameCard must be boolean`);
    }
    if (card.genesisDiscardTopSpells !== undefined && card.genesisDiscardTopSpells !== 2) {
      throw new RangeError(`${path}.genesisDiscardTopSpells must be 2`);
    }
    if (card.genesisEnemiesLoseStealth !== undefined && card.genesisEnemiesLoseStealth !== true) {
      throw new RangeError(`${path}.genesisEnemiesLoseStealth must be true`);
    }
    if (card.genesisMayBottomNextSpell !== undefined
      && card.genesisMayBottomNextSpell !== true) {
      throw new RangeError(`${path}.genesisMayBottomNextSpell must be true`);
    }
    if (card.genesisReorderNextSpells !== undefined
      && card.genesisReorderNextSpells !== 3) {
      throw new RangeError(`${path}.genesisReorderNextSpells must be 3`);
    }
    for (const [field, entry, ops] of [
      ['atStartOfControllerTurnProgram', 'site-turn-start', ['may', 'pull']],
      ['atEndOfControllerTurnProgram', 'site-turn-end', ['if', 'submerge']],
    ] as const) {
      const program = card[field];
      if (program === undefined) continue;
      validateEffectProgram(program, `${path}.${field}`, undefined, entry);
      if (program.selection != null || program.effects.some(({ op }) => !(ops as readonly string[]).includes(op))) {
        throw new RangeError(`${path}.${field} has a step that is unsupported for a site`);
      }
    }
    if (card.trap !== undefined) {
      if (card.trap !== true) throw new RangeError(`${path}.trap must be true when defined`);
      const plain = ['activatedProgram', 'cardType', 'elements', 'ordinary', 'rarity', 'subtypes', 'trap', 'uniqueOrLegendary'];
      if (new Set(card.elements).size !== 1 || card.activatedProgram === undefined
        || Object.entries(card).some(([field, value]) => value !== undefined && !plain.includes(field))) {
        throw new RangeError(`${path}.trap requires one element, an activated program and nothing else`);
      }
      validateTrapProgram(card.activatedProgram, `${path}.activatedProgram`);
    } else if (card.activatedProgram !== undefined) {
      validateSiteActivatedProgram(card.activatedProgram, `${path}.activatedProgram`);
    }
    if (card.genesisProgram !== undefined) {
      validateSiteGenesisProgram(card.genesisProgram, `${path}.genesisProgram`);
      if (Object.keys(card).some((field) =>
        field.startsWith('genesis') && field !== 'genesisProgram')) {
        throw new RangeError(`${path}.genesisProgram cannot be mixed with legacy Genesis effects`);
      }
    }
    if (card.connectsBurrowedAllies !== undefined && typeof card.connectsBurrowedAllies !== 'boolean') {
      throw new RangeError(`${path}.connectsBurrowedAllies must be boolean`);
    }
    if (card.ward !== undefined && card.ward !== true) throw new RangeError(`${path}.ward must be true when defined`);
    if (card.sacrificeToDestroyNearbySite !== undefined
      && card.sacrificeToDestroyNearbySite !== true) {
      throw new RangeError(`${path}.sacrificeToDestroyNearbySite must be true when defined`);
    }
    if (card.siteEntryEffect !== undefined
      && card.siteEntryEffect !== 'grantStealthToEnteringMinion') {
      throw new RangeError(`${path}.siteEntryEffect is unsupported`);
    }
    if (card.playProgram !== undefined) validatePlayProgram(card.playProgram, `${path}.playProgram`);
    if (card.siteEntryUsage !== undefined && card.siteEntryUsage !== 'firstEntry') {
      throw new RangeError(`${path}.siteEntryUsage is unsupported`);
    }
    if (card.siteEntryUsage !== undefined && card.siteEntryEffect === undefined) {
      throw new RangeError(`${path}.siteEntryUsage requires siteEntryEffect`);
    }
    if (card.ordinary !== undefined && card.ordinary !== true) {
      throw new RangeError(`${path}.ordinary must be true when defined`);
    }
    if (card.ordinaryMinionManaDiscount !== undefined
      && card.ordinaryMinionManaDiscount !== 1) {
      throw new RangeError(`${path}.ordinaryMinionManaDiscount must be 1`);
    }
    if (card.evensAffinity !== undefined) {
      const evened: unknown = card.evensAffinity;
      if (!Array.isArray(evened) || evened.length !== 2 || evened[0] === evened[1]
        || evened.some((element) => !elements.includes(element as GameElement))) {
        throw new RangeError(`${path}.evensAffinity must be two different elements`);
      }
    }
    if (card.rangedUnitsHereRangeBonus !== undefined
      && card.rangedUnitsHereRangeBonus !== 1) {
      throw new RangeError(`${path}.rangedUnitsHereRangeBonus must be 1`);
    }
    if (card.rarity !== undefined && (!RARITIES.includes(card.rarity)
      || (card.rarity === 'ordinary') !== (card.ordinary === true))) {
      throw new RangeError(`${path}.rarity is unsupported or disagrees with ordinary`);
    }
    if (card.uniqueOrLegendary !== undefined && card.uniqueOrLegendary !== true) {
      throw new RangeError(`${path}.uniqueOrLegendary must be true when defined`);
    }
    return;
  }
  if (card.cardType === 'artifact') {
    validateArtifactMetadata(card, path, elements);
    if (card.staticProgram !== undefined) {
      validateStaticProgram(card.staticProgram, `${path}.staticProgram`, card.cardType);
    }
    const returnsToOwnerHand = returnToOwnerHandAfterEachTurn(card);
    if (card.bearerUnitStrike !== undefined) {
      const modifier = card.bearerUnitStrike;
      if (modifier === null || typeof modifier !== 'object' || Array.isArray(modifier)) {
        throw new RangeError(`${path}.bearerUnitStrike must be a nonempty object`);
      }
      const unknown = Object.keys(modifier).find((key) => !['damageBonus', 'firstStrike', 'destroyAfterStrike'].includes(key));
      if (unknown) throw new RangeError(`${path}.bearerUnitStrike.${unknown} is unsupported`);
      if (modifier.damageBonus === undefined && modifier.firstStrike === undefined
        && modifier.destroyAfterStrike === undefined) {
        throw new RangeError(`${path}.bearerUnitStrike must be nonempty`);
      }
      if (modifier.damageBonus !== undefined
        && (!Number.isSafeInteger(modifier.damageBonus)
          || modifier.damageBonus < 1 || modifier.damageBonus > MAX_COMBAT_STAT)) {
        throw new RangeError(`${path}.bearerUnitStrike.damageBonus must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
      }
      if (modifier.firstStrike !== undefined && modifier.firstStrike !== true) {
        throw new RangeError(`${path}.bearerUnitStrike.firstStrike must be true`);
      }
      if (modifier.destroyAfterStrike !== undefined && modifier.destroyAfterStrike !== true) {
        throw new RangeError(`${path}.bearerUnitStrike.destroyAfterStrike must be true`);
      }
    }
    if (card.bearerSpellcasterElements !== undefined) {
      const grant = card.bearerSpellcasterElements;
      if (!Array.isArray(grant) || grant.length === 0
        || grant.some((element) => !elements.includes(element))
        || grant.some((element, index) => index > 0 && elements.indexOf(element) <= elements.indexOf(grant[index - 1]!))) {
        throw new RangeError(`${path}.bearerSpellcasterElements must contain unique elements in canonical order`);
      }
    }
    if (card.bearerPowerBonus !== undefined
      && (!Number.isSafeInteger(card.bearerPowerBonus)
        || card.bearerPowerBonus < 1 || card.bearerPowerBonus > MAX_COMBAT_STAT)) {
      throw new RangeError(
        `${path}.bearerPowerBonus must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
      );
    }
    if (card.bearerPowerBonus !== undefined && card.grantsBearerPower !== undefined) {
      throw new RangeError(`${path} cannot define both bearerPowerBonus and grantsBearerPower`);
    }
    if (card.cannotBeCarried !== undefined && card.cannotBeCarried !== true) {
      throw new RangeError(`${path}.cannotBeCarried must be true`);
    }
    if (card.castEntry !== undefined) {
      const entry: unknown = card.castEntry;
      const words = { chosenBy: 'opponent', region: 'underwater', site: 'controlled-water' };
      if (entry === null || typeof entry !== 'object' || Array.isArray(entry) || card.token === true
        || Object.keys(entry).length !== 3
        || Object.entries(words).some(([key, word]) => (entry as Record<string, unknown>)[key] !== word)) {
        throw new RangeError(`${path}.castEntry is unsupported`);
      }
    }
    if (card.atEndOfControllerTurnUntapNearbyAllies !== undefined
      && card.atEndOfControllerTurnUntapNearbyAllies !== true) {
      throw new RangeError(`${path}.atEndOfControllerTurnUntapNearbyAllies must be true`);
    }
    if (card.atEndOfEachTurnSiteControllerLosesLife !== undefined
      && (!Number.isSafeInteger(card.atEndOfEachTurnSiteControllerLosesLife)
        || card.atEndOfEachTurnSiteControllerLosesLife < 1
        || card.atEndOfEachTurnSiteControllerLosesLife > MAX_COMBAT_STAT)) {
      throw new RangeError(
        `${path}.atEndOfEachTurnSiteControllerLosesLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
      );
    }
    if (card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn !== undefined
      && (!Number.isSafeInteger(card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn)
        || card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn < 1
        || card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn > MAX_COMBAT_STAT)) {
      throw new RangeError(
        `${path}.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
      );
    }
    if (card.grantsBearerPower !== undefined && card.grantsBearerPower !== 2) {
      throw new RangeError(`${path}.grantsBearerPower must be 2`);
    }
    if (card.grantsBearerLethal !== undefined && card.grantsBearerLethal !== true) {
      throw new RangeError(`${path}.grantsBearerLethal must be true`);
    }
    if (returnsToOwnerHand !== undefined && returnsToOwnerHand !== true) {
      throw new RangeError(`${path}.returnToOwnerHandAfterEachTurn must be true`);
    }
    if (card.surfacedSacrificeToDraw !== undefined && (!Number.isInteger(card.surfacedSacrificeToDraw)
      || card.surfacedSacrificeToDraw < 1 || card.surfacedSacrificeToDraw > 10)) {
      throw new RangeError(`${path}.surfacedSacrificeToDraw must be 1-10`);
    }
    if (card.sacrificeToCastOrdinaryFromCollection !== undefined
      && card.sacrificeToCastOrdinaryFromCollection !== true) {
      throw new RangeError(`${path}.sacrificeToCastOrdinaryFromCollection must be true`);
    }
    if (card.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves !== undefined
      && card.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves !== true) {
      throw new RangeError(
        `${path}.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves must be true`,
      );
    }
    if (card.nearbyMinionsMustAttackIfAble !== undefined
      && card.nearbyMinionsMustAttackIfAble !== true) {
      throw new RangeError(`${path}.nearbyMinionsMustAttackIfAble must be true`);
    }
    if (card.nearbyStrikesAgainstUnitsDealDoubleDamage !== undefined
      && card.nearbyStrikesAgainstUnitsDealDoubleDamage !== true) {
      throw new RangeError(`${path}.nearbyStrikesAgainstUnitsDealDoubleDamage must be true`);
    }
    if (card.bearerControllerChoosesExtraRandomOutcome !== undefined
      && card.bearerControllerChoosesExtraRandomOutcome !== true) {
      throw new RangeError(
        `${path}.bearerControllerChoosesExtraRandomOutcome must be true`,
      );
    }
    if (card.tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps !== undefined
      && card.tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps !== 3) {
      throw new RangeError(
        `${path}.tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps must be 3`,
      );
    }
    if (card
      .tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
        !== undefined
      && card
        .tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
          !== true) {
      throw new RangeError(
        `${path}.tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps must be true`,
      );
    }
    if (card.tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath !== undefined
      && card.tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath !== 4) {
      throw new RangeError(
        `${path}.tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath must be 4`,
      );
    }
    if (card.token !== undefined && card.token !== true) {
      throw new RangeError(`${path}.token must be true when defined`);
    }
    const exclusiveArtifactEffects = Number(card.atEndOfControllerTurnUntapNearbyAllies === true)
      + Number(card.atEndOfEachTurnSiteControllerLosesLife !== undefined)
      + Number(card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn !== undefined)
      + Number(card.bearerControllerChoosesExtraRandomOutcome === true)
      + Number(card.grantsBearerPower === 2)
      + Number(card.grantsBearerLethal === true)
      + Number(returnsToOwnerHand === true)
      + Number(card.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves === true)
      + Number(card.sacrificeToCastOrdinaryFromCollection === true)
      + Number(card.surfacedSacrificeToDraw !== undefined)
      + Number(card.tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps === 3)
      + Number(card
        .tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
          === true)
      + Number(card.tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath === 4);
    const maskArtifactEffects = Number(card.nearbyMinionsMustAttackIfAble === true)
      + Number(card.nearbyStrikesAgainstUnitsDealDoubleDamage === true);
    if (exclusiveArtifactEffects > 1
      || (exclusiveArtifactEffects === 1 && maskArtifactEffects > 0)
      || (exclusiveArtifactEffects === 0 && maskArtifactEffects === 0
        && card.bearerUnitStrike === undefined
        && card.staticProgram === undefined
        && card.whenProgram === undefined
        && card.lentProgram === undefined
        && card.bearerPowerBonus === undefined
        && card.bearerSpellcasterElements === undefined
        && card.grantsBearerPower === undefined
        && card.castEntry === undefined)) {
      throw new RangeError(`${path} must define exactly one supported Artifact effect`);
    }
    if (card.manaCost === null) {
      if (card.token !== true) throw new RangeError(`${path}.manaCost may be null only for token artifacts`);
    } else if (!Number.isSafeInteger(card.manaCost) || card.manaCost < 0) {
      throw new RangeError(`${path}.manaCost must be a supported nonnegative safe integer or null for token artifacts`);
    }
    rejectUnknownThresholds(card.thresholds, path, elements);
    for (const element of elements) {
      if (!Number.isSafeInteger(card.thresholds[element]) || card.thresholds[element] < 0) {
        throw new RangeError(`${path}.thresholds.${element} must be a nonnegative safe integer`);
      }
    }
    return;
  }
  if (card.cardType === 'aura' || card.cardType === 'magic' || card.cardType === 'minion') {
    if (card.rarity !== undefined && !RARITIES.includes(card.rarity)) {
      throw new RangeError(`${path}.rarity is unsupported`);
    }
    if (card.rarity !== undefined && (card.rarity === 'ordinary') !== (card.ordinary === true)) {
      throw new RangeError(`${path}.rarity must agree with ordinary`);
    }
  }
  if ((card.cardType === 'aura' || card.cardType === 'magic')
    && card.ordinary !== undefined && card.ordinary !== true) {
    throw new RangeError(`${path}.ordinary must be true when defined`);
  }
  if (card.cardType === 'aura') {
    validateCardCharacteristics(card, path, elements);
    const lasting = 'staticProgram' in card ? card.staticProgram : undefined;
    if (lasting !== undefined) validateStaticProgram(lasting, `${path}.staticProgram`, 'aura');
    for (const field of ['disableMinionsAndArtifactsAtopAffectedSites', 'silenceMinionsAtAffectedSites', 'silenceAffectedSitesAndArtifactsThere'] as const) {
      if (card[field] !== undefined && card[field] !== true) throw new RangeError(`${path}.${field} must be true`);
    }
    if (card.immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns !== undefined
      && card.immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns !== true) {
      throw new RangeError(
        `${path}.immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns must be true`,
      );
    }
    if (card.atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep
      !== undefined
      && card.atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep !== 3) {
      throw new RangeError(
        `${path}.atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep must be 3`,
      );
    }
    if (card.atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf !== undefined
      && card.atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf !== true) {
      throw new RangeError(
        `${path}.atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf must be true`,
      );
    }
    if (card.atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent !== undefined
      && card.atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent !== 3) {
      throw new RangeError(
        `${path}.atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent must be 3`,
      );
    }
    if (card.affectedSitesAreFlooded !== undefined && card.affectedSitesAreFlooded !== true) {
      throw new RangeError(`${path}.affectedSitesAreFlooded must be true`);
    }
    if (card.affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold !== undefined
      && card.affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold !== true) {
      throw new RangeError(
        `${path}.affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold must be true`,
      );
    }
    if (card.affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities !== undefined
      && card.affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities !== true) {
      throw new RangeError(
        `${path}.affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities must be true`,
      );
    }
    const entry = 'atEntersPlaceProgram' in card ? card.atEntersPlaceProgram : undefined;
    if (entry !== undefined && canonicalJson(entry as JsonValue) !== canonicalJson(AURA_ENTERS_PLACE)) {
      throw new RangeError(`${path}.atEntersPlaceProgram may only submerge a minion that enters an affected water site, each time, and then return to hand`);
    }
    const shelter = 'shelterAffectedSitesUntilControllerTurn' in card
      ? card.shelterAffectedSitesUntilControllerTurn : undefined;
    if (shelter !== undefined && shelter !== true) {
      throw new RangeError(`${path}.shelterAffectedSitesUntilControllerTurn must be true`);
    }
    const eruption: unknown = 'atStartOfControllerTurnErupt' in card ? card.atStartOfControllerTurnErupt : undefined;
    if (eruption !== undefined && (!Array.isArray(eruption) || eruption.length !== 3
      || eruption.some((amount: unknown) =>
        typeof amount !== 'number' || !Number.isInteger(amount) || amount < 1 || amount > 255))) {
      throw new RangeError(`${path}.atStartOfControllerTurnErupt must be three amounts of 1-255`);
    }
    const scorch: unknown = 'atEndOfEachTurnScorchThenMoveWest' in card ? card.atEndOfEachTurnScorchThenMoveWest : undefined;
    if (scorch !== undefined && (!Array.isArray(scorch) || scorch.length !== 2
      || scorch.some((amount: unknown) =>
        typeof amount !== 'number' || !Number.isInteger(amount) || amount < 1 || amount > 255))) {
      throw new RangeError(`${path}.atEndOfEachTurnScorchThenMoveWest must be two amounts of 1-255`);
    }
    if (Number(entry !== undefined)
      + Number(lasting !== undefined || ('lentProgram' in card && card.lentProgram !== undefined))
      + Number(scorch !== undefined)
      + Number(shelter !== undefined)
      + Number(eruption !== undefined)
      + Number(card.disableMinionsAndArtifactsAtopAffectedSites === true)
      + Number(card.silenceMinionsAtAffectedSites === true)
      + Number(card.silenceAffectedSitesAndArtifactsThere === true)
      + Number(card.immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns === true)
      + Number(card.atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep === 3)
      + Number(card.atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf === true)
      + Number(card.atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent === 3)
      + Number(card.affectedSitesAreFlooded === true)
      + Number(card.affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold === true)
      + Number(card.affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities === true)
        !== 1) {
      throw new RangeError(`${path} must define exactly one supported Aura effect`);
    }
    if (!Number.isSafeInteger(card.manaCost) || card.manaCost < 0) {
      throw new RangeError(`${path}.manaCost must be a supported nonnegative safe integer`);
    }
    rejectUnknownThresholds(card.thresholds, path, elements);
    for (const element of elements) {
      if (!Number.isSafeInteger(card.thresholds[element]) || card.thresholds[element] < 0) {
        throw new RangeError(`${path}.thresholds.${element} must be a nonnegative safe integer`);
      }
    }
    return;
  }
  if (card.cardType === 'magic') {
    validateCardCharacteristics(card, path, elements);
    if (card.burrowAllMinionsAndArtifactsAtTargetLandSite !== undefined
      && card.burrowAllMinionsAndArtifactsAtTargetLandSite !== true) {
      throw new RangeError(
        `${path}.burrowAllMinionsAndArtifactsAtTargetLandSite must be true when defined`,
      );
    }
    if (card.burrowTargetAdjacentMinion !== undefined
      && card.burrowTargetAdjacentMinion !== true) {
      throw new RangeError(`${path}.burrowTargetAdjacentMinion must be true when defined`);
    }
    if (card.burrowTargetMinionOrArtifact !== undefined
      && card.burrowTargetMinionOrArtifact !== true) {
      throw new RangeError(`${path}.burrowTargetMinionOrArtifact must be true when defined`);
    }
    if (card.allyStrikesEachEnemyAtItsLocation !== undefined && card.allyStrikesEachEnemyAtItsLocation !== true) {
      throw new RangeError(`${path}.allyStrikesEachEnemyAtItsLocation must be true when defined`);
    }
    if (card.allySubmergesTargetNearbyMinion !== undefined && card.allySubmergesTargetNearbyMinion !== true) {
      throw new RangeError(`${path}.allySubmergesTargetNearbyMinion must be true when defined`);
    }
    if (card.allyTakesUpToTwoSteps !== undefined && card.allyTakesUpToTwoSteps !== true) {
      throw new RangeError(`${path}.allyTakesUpToTwoSteps must be true when defined`);
    }
    if (card.submergeTargetMinion !== undefined && card.submergeTargetMinion !== true) {
      throw new RangeError(`${path}.submergeTargetMinion must be true when defined`);
    }
    if (card.teleportAllyToTargetSite !== undefined && card.teleportAllyToTargetSite !== true) {
      throw new RangeError(`${path}.teleportAllyToTargetSite must be true when defined`);
    }
    if (card.teleportNearbyAllyThenDrawCard !== undefined
      && card.teleportNearbyAllyThenDrawCard !== true) {
      throw new RangeError(`${path}.teleportNearbyAllyThenDrawCard must be true when defined`);
    }
    if (card.teleportTargetMinionArtifactOrAuraOneDiagonal !== undefined
      && card.teleportTargetMinionArtifactOrAuraOneDiagonal !== true) {
      throw new RangeError(`${path}.teleportTargetMinionArtifactOrAuraOneDiagonal must be true when defined`);
    }
    if (card.returnMinionFromOwnCemetery !== undefined
      && card.returnMinionFromOwnCemetery !== true) {
      throw new RangeError(`${path}.returnMinionFromOwnCemetery must be true when defined`);
    }
    if (card.returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell !== undefined
      && card.returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell !== true) {
      throw new RangeError(`${path}.returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell must be true when defined`);
    }
    if (card.returnTargetArtifactFromOwnCemetery !== undefined
      && card.returnTargetArtifactFromOwnCemetery !== true) {
      throw new RangeError(`${path}.returnTargetArtifactFromOwnCemetery must be true when defined`);
    }
    if (card.returnTargetAuraFromOwnCemetery !== undefined
      && card.returnTargetAuraFromOwnCemetery !== true) {
      throw new RangeError(`${path}.returnTargetAuraFromOwnCemetery must be true when defined`);
    }
    if (card.returnTargetMagicFromOwnCemetery !== undefined
      && card.returnTargetMagicFromOwnCemetery !== true) {
      throw new RangeError(`${path}.returnTargetMagicFromOwnCemetery must be true when defined`);
    }
    if (card.returnTargetMinionToOwnerHand !== undefined
      && card.returnTargetMinionToOwnerHand !== true) {
      throw new RangeError(`${path}.returnTargetMinionToOwnerHand must be true when defined`);
    }
    if (card.returnTargetArtifactToOwnerHand !== undefined
      && card.returnTargetArtifactToOwnerHand !== true) {
      throw new RangeError(`${path}.returnTargetArtifactToOwnerHand must be true when defined`);
    }
    if (card.returnTargetAuraToOwnerHand !== undefined
      && card.returnTargetAuraToOwnerHand !== true) {
      throw new RangeError(`${path}.returnTargetAuraToOwnerHand must be true when defined`);
    }
    if (card.returnTargetSiteFromOwnCemetery !== undefined
      && card.returnTargetSiteFromOwnCemetery !== true) {
      throw new RangeError(`${path}.returnTargetSiteFromOwnCemetery must be true when defined`);
    }
    if (card.returnTargetSiteToOwnerHand !== undefined
      && card.returnTargetSiteToOwnerHand !== true) {
      throw new RangeError(`${path}.returnTargetSiteToOwnerHand must be true when defined`);
    }
    if (card.summonRandomMinionFromAnyCemetery !== undefined
      && card.summonRandomMinionFromAnyCemetery !== true) {
      throw new RangeError(
        `${path}.summonRandomMinionFromAnyCemetery must be true when defined`,
      );
    }
    if (card.summonTokenToAlliedMinionThenDrawSpell !== undefined) {
      requireCardId(
        card.summonTokenToAlliedMinionThenDrawSpell,
        `${path}.summonTokenToAlliedMinionThenDrawSpell`,
      );
    }
    if (card.summonTokenToEachControlledSiteBorderingEnemySite !== undefined) {
      requireCardId(
        card.summonTokenToEachControlledSiteBorderingEnemySite,
        `${path}.summonTokenToEachControlledSiteBorderingEnemySite`,
      );
    }
    if (card.disableTargetMinionWithinTwoStepsUntilDamaged !== undefined
      && card.disableTargetMinionWithinTwoStepsUntilDamaged !== true) {
      throw new RangeError(
        `${path}.disableTargetMinionWithinTwoStepsUntilDamaged must be true when defined`,
      );
    }
    if (card.disableTargetNearbyMinionUntilNextTurn !== undefined
      && card.disableTargetNearbyMinionUntilNextTurn !== true) {
      throw new RangeError(`${path}.disableTargetNearbyMinionUntilNextTurn must be true when defined`);
    }
    if (card.grantAirborneToAllyThisTurn !== undefined
      && card.grantAirborneToAllyThisTurn !== true) {
      throw new RangeError(`${path}.grantAirborneToAllyThisTurn must be true when defined`);
    }
    if (card.grantAirborneToAllyThisTurnThenDrawSpell !== undefined
      && card.grantAirborneToAllyThisTurnThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantAirborneToAllyThisTurnThenDrawSpell must be true when defined`,
      );
    }
    if (card.grantChargeToAllyThisTurn !== undefined
      && card.grantChargeToAllyThisTurn !== true) {
      throw new RangeError(`${path}.grantChargeToAllyThisTurn must be true when defined`);
    }
    if (card.grantDoubleDamageToAllyNextStrikeThisTurn !== undefined
      && card.grantDoubleDamageToAllyNextStrikeThisTurn !== true) {
      throw new RangeError(
        `${path}.grantDoubleDamageToAllyNextStrikeThisTurn must be true when defined`,
      );
    }
    if (card.grantFirstStrikeToAllyThisTurn !== undefined
      && card.grantFirstStrikeToAllyThisTurn !== true) {
      throw new RangeError(`${path}.grantFirstStrikeToAllyThisTurn must be true when defined`);
    }
    if (card.grantLethalToAllyThisTurn !== undefined
      && card.grantLethalToAllyThisTurn !== true) {
      throw new RangeError(`${path}.grantLethalToAllyThisTurn must be true when defined`);
    }
    if (card.grantLethalToAllyThisTurnThenDrawSpell !== undefined
      && card.grantLethalToAllyThisTurnThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantLethalToAllyThisTurnThenDrawSpell must be true when defined`,
      );
    }
    if (card.grantMovementOneToAllyThisTurnThenDrawSpell !== undefined
      && card.grantMovementOneToAllyThisTurnThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantMovementOneToAllyThisTurnThenDrawSpell must be true when defined`,
      );
    }
    if (card.grantRangedToAllyThisTurn !== undefined
      && card.grantRangedToAllyThisTurn !== true) {
      throw new RangeError(`${path}.grantRangedToAllyThisTurn must be true when defined`);
    }
    if (card.grantStealthToAlliedMinionsThenDrawSpell !== undefined
      && card.grantStealthToAlliedMinionsThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantStealthToAlliedMinionsThenDrawSpell must be true when defined`,
      );
    }
    if (card.grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell !== undefined
      && card.grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell must be true when defined`,
      );
    }
    if (card.grantPowerToAllyThisTurn !== undefined
      && card.grantPowerToAllyThisTurn !== 2) {
      throw new RangeError(`${path}.grantPowerToAllyThisTurn must be 2`);
    }
    if (card.grantPowerTwoToAllyThisTurnThenDrawSpell !== undefined
      && card.grantPowerTwoToAllyThisTurnThenDrawSpell !== true) {
      throw new RangeError(
        `${path}.grantPowerTwoToAllyThisTurnThenDrawSpell must be true when defined`,
      );
    }
    if (card.leapAttackAlly !== undefined && card.leapAttackAlly !== true) {
      throw new RangeError(`${path}.leapAttackAlly must be true when defined`);
    }
    if (card.fightAllyWithAdjacentEnemy !== undefined
      && card.fightAllyWithAdjacentEnemy !== true) {
      throw new RangeError(`${path}.fightAllyWithAdjacentEnemy must be true when defined`);
    }
    if (card.gainControlOfTargetEnemyMinionThisTurn !== undefined
      && card.gainControlOfTargetEnemyMinionThisTurn !== true) {
      throw new RangeError(`${path}.gainControlOfTargetEnemyMinionThisTurn must be true when defined`);
    }
    if (card.gainControlOfTargetEnemyMinionUntilStealthLost !== undefined
      && card.gainControlOfTargetEnemyMinionUntilStealthLost !== true) {
      throw new RangeError(`${path}.gainControlOfTargetEnemyMinionUntilStealthLost must be true when defined`);
    }
    if (card.gainControlOfTargetNearbyMinion !== undefined
      && card.gainControlOfTargetNearbyMinion !== true) {
      throw new RangeError(`${path}.gainControlOfTargetNearbyMinion must be true when defined`);
    }
    if (card.banishDemonAndUndeadMinionsAtLocationWithinTwoSteps !== undefined
      && card.banishDemonAndUndeadMinionsAtLocationWithinTwoSteps !== true) {
      throw new RangeError(`${path}.banishDemonAndUndeadMinionsAtLocationWithinTwoSteps must be true when defined`);
    }
    if (card.killMortalMinionsAtLocationWithinTwoSteps !== undefined
      && card.killMortalMinionsAtLocationWithinTwoSteps !== true) {
      throw new RangeError(`${path}.killMortalMinionsAtLocationWithinTwoSteps must be true when defined`);
    }
    if (card.killTargetMinion !== undefined
      && card.killTargetMinion !== true) {
      throw new RangeError(`${path}.killTargetMinion must be true when defined`);
    }
    if (card.killTargetWoundedMinion !== undefined
      && card.killTargetWoundedMinion !== true) {
      throw new RangeError(`${path}.killTargetWoundedMinion must be true when defined`);
    }
    if (card.lureEnemyMinionOneStepCloser !== undefined
      && card.lureEnemyMinionOneStepCloser !== true) {
      throw new RangeError(`${path}.lureEnemyMinionOneStepCloser must be true when defined`);
    }
    if (card.grantStealthToTargetMinion !== undefined
      && card.grantStealthToTargetMinion !== true) {
      throw new RangeError(`${path}.grantStealthToTargetMinion must be true when defined`);
    }
    if (card.grantWardToTargetMinion !== undefined && card.grantWardToTargetMinion !== true) {
      throw new RangeError(`${path}.grantWardToTargetMinion must be true when defined`);
    }
    if (card.wardEachAlliedMinionAtTargetWaterSite !== undefined
      && card.wardEachAlliedMinionAtTargetWaterSite !== true) {
      throw new RangeError(`${path}.wardEachAlliedMinionAtTargetWaterSite must be true when defined`);
    }
    if (card.wardNearbyMinionOrSite !== undefined && card.wardNearbyMinionOrSite !== true) {
      throw new RangeError(`${path}.wardNearbyMinionOrSite must be true when defined`);
    }
    if (card.silenceAndTapNearbyMinionThenMayDrawSpell !== undefined
      && card.silenceAndTapNearbyMinionThenMayDrawSpell !== true) {
      throw new RangeError(`${path}.silenceAndTapNearbyMinionThenMayDrawSpell must be true when defined`);
    }
    if (card.tapTargetMinion !== undefined && card.tapTargetMinion !== true) {
      throw new RangeError(`${path}.tapTargetMinion must be true when defined`);
    }
    if (card.untapTargetMinion !== undefined && card.untapTargetMinion !== true) {
      throw new RangeError(`${path}.untapTargetMinion must be true when defined`);
    }
    if (card.untapTargetMinionAfterDamage !== undefined
      && card.untapTargetMinionAfterDamage !== true) {
      throw new RangeError(`${path}.untapTargetMinionAfterDamage must be true when defined`);
    }
    if (card.damageEachAbovegroundMinion !== undefined
      && card.damageEachAbovegroundMinion !== 1) {
      throw new RangeError(`${path}.damageEachAbovegroundMinion must be 1`);
    }
    if (card.damageChainNearbyUnits !== undefined && card.damageChainNearbyUnits !== true) {
      throw new RangeError(`${path}.damageChainNearbyUnits must be true when defined`);
    }
    if (card.discardCardAsAdditionalCost !== undefined
      && card.discardCardAsAdditionalCost !== true) {
      throw new RangeError(`${path}.discardCardAsAdditionalCost must be true when defined`);
    }
    if (card.discardSiteAsAdditionalCost !== undefined
      && card.discardSiteAsAdditionalCost !== true) {
      throw new RangeError(`${path}.discardSiteAsAdditionalCost must be true when defined`);
    }
    if (card.discardCardAsAdditionalCost === true && card.discardSiteAsAdditionalCost === true) {
      throw new RangeError(`${path} competing additional discard costs are unsupported`);
    }
    if (card.castFromCemeteryThenBanished !== undefined && card.castFromCemeteryThenBanished !== true) {
      throw new RangeError(`${path}.castFromCemeteryThenBanished must be true when defined`);
    }
    if (card.alsoCastBy !== undefined && (!Array.isArray(card.alsoCastBy)
      || card.alsoCastBy.length < 1 || card.alsoCastBy.length > 4
      || (card.alsoCastBy as readonly unknown[]).some((name, index, names) => typeof name !== 'string'
        || name.length < 1 || new TextEncoder().encode(name).length > 32
        || (index > 0 && !(names[index - 1] as string < name))))) {
      throw new RangeError(`${path}.alsoCastBy must list 1-4 subtypes once each, in order`);
    }
    if (card.payLifeAsAdditionalCost !== undefined && (!Number.isSafeInteger(card.payLifeAsAdditionalCost)
      || card.payLifeAsAdditionalCost < 1
      || card.payLifeAsAdditionalCost > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.payLifeAsAdditionalCost must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.payLifeAsAdditionalCost !== undefined
      && (card.discardCardAsAdditionalCost === true || card.discardSiteAsAdditionalCost === true)) {
      throw new RangeError(`${path} competing additional costs are unsupported`);
    }
    if (card.destroyArtifactsAndAurasAtLocationWithinTwoSteps !== undefined
      && card.destroyArtifactsAndAurasAtLocationWithinTwoSteps !== true) {
      throw new RangeError(`${path}.destroyArtifactsAndAurasAtLocationWithinTwoSteps must be true when defined`);
    }
    if (card.destroyMinionsAtWaterSiteWithinTwoSteps !== undefined
      && card.destroyMinionsAtWaterSiteWithinTwoSteps !== true) {
      throw new RangeError(`${path}.destroyMinionsAtWaterSiteWithinTwoSteps must be true when defined`);
    }
    if (card.destroyOwnArtifactAtLocationForAreaDamage !== undefined
      && card.destroyOwnArtifactAtLocationForAreaDamage !== 3) {
      throw new RangeError(`${path}.destroyOwnArtifactAtLocationForAreaDamage must be 3`);
    }
    if (card.destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps !== undefined
      && card.destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps !== true) {
      throw new RangeError(`${path}.destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps must be true when defined`);
    }
    if (card.destroyTargetArtifact !== undefined && card.destroyTargetArtifact !== true) {
      throw new RangeError(`${path}.destroyTargetArtifact must be true when defined`);
    }
    if (card.destroyTargetAura !== undefined && card.destroyTargetAura !== true) {
      throw new RangeError(`${path}.destroyTargetAura must be true when defined`);
    }
    if (card.destroyTargetSite !== undefined && card.destroyTargetSite !== true) {
      throw new RangeError(`${path}.destroyTargetSite must be true when defined`);
    }
    const targetSiteDamage = card.damageUnitsAboveAndBelowTargetSiteByManhattanDistance;
    if (targetSiteDamage !== undefined
      && (!Array.isArray(targetSiteDamage)
        || targetSiteDamage.length !== 5
        || targetSiteDamage.some((amount) => !Number.isSafeInteger(amount)
          || amount < 1
          || amount > MAX_COMBAT_STAT))) {
      throw new RangeError(
        `${path}.damageUnitsAboveAndBelowTargetSiteByManhattanDistance must contain five supported positive damage values`,
      );
    }
    const targetSiteEffectFacts = Number(card.discardSiteAsAdditionalCost === true)
      + Number(card.destroyTargetSite === true)
      + Number(targetSiteDamage !== undefined);
    const simpleDestroyTargetSite = card.destroyTargetSite === true
      && card.discardSiteAsAdditionalCost !== true
      && targetSiteDamage === undefined;
    if (targetSiteEffectFacts !== 0 && targetSiteEffectFacts !== 3 && !simpleDestroyTargetSite) {
      throw new RangeError(
        `${path} site-destruction grid damage facts must be defined together`,
      );
    }
    const effectCount = Number(card.burrowAllMinionsAndArtifactsAtTargetLandSite === true)
      + Number(card.burrowTargetAdjacentMinion === true)
      + Number(card.burrowTargetMinionOrArtifact === true)
      + Number(card.allyStrikesEachEnemyAtItsLocation === true)
      + Number(card.allySubmergesTargetNearbyMinion === true)
      + Number(card.allyTakesUpToTwoSteps === true)
      + Number(card.submergeTargetMinion === true)
      + Number(card.damageChainNearbyUnits === true)
      + Number(card.damageEachAbovegroundMinion === 1)
      + Number(card.damageEachUnitAtLocationWithinTwoSteps !== undefined)
      + Number(card.damageRandomUnitAtLocation !== undefined)
      + Number(card.damageTargetUnit !== undefined)
      + Number(targetSiteEffectFacts === 3)
      + Number(simpleDestroyTargetSite)
      + Number(card.destroyArtifactsAndAurasAtLocationWithinTwoSteps === true)
      + Number(card.destroyMinionsAtWaterSiteWithinTwoSteps === true)
      + Number(card.destroyOwnArtifactAtLocationForAreaDamage === 3)
      + Number(card.destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps === true)
      + Number(card.destroyTargetArtifact === true)
      + Number(card.destroyTargetAura === true)
      + Number(card.disableTargetMinionWithinTwoStepsUntilDamaged === true)
      + Number(card.disableTargetNearbyMinionUntilNextTurn === true)
      + Number(card.fightAllyWithAdjacentEnemy === true)
      + Number(card.gainControlOfTargetEnemyMinionThisTurn === true)
      + Number(card.gainControlOfTargetEnemyMinionUntilStealthLost === true)
      + Number(card.gainControlOfTargetNearbyMinion === true)
      + Number(card.grantAirborneToAllyThisTurn === true)
      + Number(card.grantAirborneToAllyThisTurnThenDrawSpell === true)
      + Number(card.grantChargeToAllyThisTurn === true)
      + Number(card.grantDoubleDamageToAllyNextStrikeThisTurn === true)
      + Number(card.grantFirstStrikeToAllyThisTurn === true)
      + Number(card.grantLethalToAllyThisTurn === true)
      + Number(card.grantLethalToAllyThisTurnThenDrawSpell === true)
      + Number(card.grantMovementOneToAllyThisTurnThenDrawSpell === true)
      + Number(card.grantPowerToAllyThisTurn === 2)
      + Number(card.grantPowerTwoToAllyThisTurnThenDrawSpell === true)
      + Number(card.grantRangedToAllyThisTurn === true)
      + Number(card.grantStealthToAlliedMinionsThenDrawSpell === true)
      + Number(card.grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell === true)
      + Number(card.grantStealthToTargetMinion === true)
      + Number(card.grantWardToTargetMinion === true)
      + Number(card.wardEachAlliedMinionAtTargetWaterSite === true)
      + Number(card.wardNearbyMinionOrSite === true)
      + Number(card.silenceAndTapNearbyMinionThenMayDrawSpell === true)
      + Number(card.healController !== undefined)
      + Number(card.healTargetMinion !== undefined)
      + Number(card.drawSites !== undefined)
      + Number(card.drawSiteThenMayPlayLandSite === true)
      + Number(card.drawSiteThenMayPlayWaterSite === true)
      + Number(card.drawSpells !== undefined)
      + Number(card.banishDemonAndUndeadMinionsAtLocationWithinTwoSteps === true)
      + Number(card.killMortalMinionsAtLocationWithinTwoSteps === true)
      + Number(card.killTargetMinion === true)
      + Number(card.killTargetWoundedMinion === true)
      + Number(card.leapAttackAlly === true)
      + Number(card.lureEnemyMinionOneStepCloser === true)
      + Number(card.millSites !== undefined)
      + Number(card.millSpells !== undefined)
      + Number(card.targetPlayerDrawsSites !== undefined)
      + Number(card.targetPlayerDrawsSpells !== undefined)
      + Number(card.returnMinionFromOwnCemetery === true)
      + Number(card.returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell === true)
      + Number(card.returnTargetArtifactFromOwnCemetery === true)
      + Number(card.returnTargetAuraFromOwnCemetery === true)
      + Number(card.returnTargetMagicFromOwnCemetery === true)
      + Number(card.returnTargetArtifactToOwnerHand === true)
      + Number(card.returnTargetAuraToOwnerHand === true)
      + Number(card.returnTargetMinionToOwnerHand === true)
      + Number(card.returnTargetSiteFromOwnCemetery === true)
      + Number(card.returnTargetSiteToOwnerHand === true)
      + Number(card.summonRandomMinionFromAnyCemetery === true)
      + Number(card.summonTokenToAlliedMinionThenDrawSpell !== undefined)
      + Number(card.summonTokenToEachControlledSiteBorderingEnemySite !== undefined)
      + Number(card.targetPlayerDiscardsCards !== undefined)
      + Number(card.targetPlayerGainsLife !== undefined)
      + Number(card.targetPlayerLosesLife !== undefined)
      + Number(card.teleportAllyToTargetSite === true)
      + Number(card.tapTargetMinion === true)
      + Number(card.teleportNearbyAllyThenDrawCard === true)
      + Number(card.teleportTargetMinionArtifactOrAuraOneDiagonal === true)
      + Number(card.untapTargetMinion === true);
    if (card.effectProgram !== undefined) {
      validateEffectProgram(card.effectProgram, `${path}.effectProgram`, undefined, 'magic', true);
      if (card.effectProgram.effects.some((effect) =>
        effect.op === 'projectile' && effect.element !== undefined)) {
        throw new RangeError(`${path}.effectProgram element belongs to a source that is not Magic`);
      }
      if (card.effectProgram.effects.some((effect) =>
        (effect.op === 'strike' && (effect.striker === 'source' || effect.recipients === 'source'))
        || (effect.op === 'heal-units' && effect.recipients === 'source') || effect.op === 'teleport')
        || (card.effectProgram.selection?.kind === 'unit' && card.effectProgram.selection.power !== undefined)) {
        throw new RangeError(`${path}.effectProgram a step that uses the source itself requires a unit source`);
      }
      if (card.effectProgram.effects.some((effect) => effect.op === 'may')) {
        throw new RangeError(`${path}.effectProgram may is unsupported for Magic programs`);
      }
      if (effectCount !== 0) {
        throw new RangeError(`${path}.effectProgram cannot be mixed with legacy Magic effects`);
      }
    }
    const totalEffectCount = effectCount + Number(card.effectProgram !== undefined);
    if (totalEffectCount !== 1) {
      throw new RangeError(`${path} must define exactly one supported Magic effect`);
    }
    if (card.targetNearby !== undefined && typeof card.targetNearby !== 'boolean') {
      throw new RangeError(`${path}.targetNearby must be boolean`);
    }
    if (card.targetNearby !== undefined && card.damageTargetUnit === undefined) {
      throw new RangeError(`${path}.targetNearby requires damageTargetUnit`);
    }
    if (card.untapTargetMinionAfterDamage === true && card.damageTargetUnit === undefined) {
      throw new RangeError(`${path}.untapTargetMinionAfterDamage requires damageTargetUnit`);
    }
    if (card.damageTargetUnit !== undefined && (!Number.isSafeInteger(card.damageTargetUnit)
      || card.damageTargetUnit < 1
      || card.damageTargetUnit > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.damageTargetUnit must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.damageRandomUnitAtLocation !== undefined
      && (!Number.isSafeInteger(card.damageRandomUnitAtLocation)
        || card.damageRandomUnitAtLocation < 1
        || card.damageRandomUnitAtLocation > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.damageRandomUnitAtLocation must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.damageEachUnitAtLocationWithinTwoSteps !== undefined
      && (!Number.isSafeInteger(card.damageEachUnitAtLocationWithinTwoSteps)
        || card.damageEachUnitAtLocationWithinTwoSteps < 1
        || card.damageEachUnitAtLocationWithinTwoSteps > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.damageEachUnitAtLocationWithinTwoSteps must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.healController !== undefined && (!Number.isSafeInteger(card.healController)
      || card.healController < 1
      || card.healController > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.healController must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.healTargetMinion !== undefined && (!Number.isSafeInteger(card.healTargetMinion)
      || card.healTargetMinion < 1
      || card.healTargetMinion > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.healTargetMinion must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.targetPlayerLosesLife !== undefined && (!Number.isSafeInteger(card.targetPlayerLosesLife)
      || card.targetPlayerLosesLife < 1
      || card.targetPlayerLosesLife > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.targetPlayerLosesLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.targetPlayerGainsLife !== undefined && (!Number.isSafeInteger(card.targetPlayerGainsLife)
      || card.targetPlayerGainsLife < 1
      || card.targetPlayerGainsLife > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.targetPlayerGainsLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
    }
    if (card.drawSites !== undefined && (!Number.isSafeInteger(card.drawSites)
      || card.drawSites < 1
      || card.drawSites > MAX_DECK_CARDS)) {
      throw new RangeError(`${path}.drawSites must be a safe integer between 1 and ${MAX_DECK_CARDS}`);
    }
    if (card.drawSiteThenMayPlayLandSite !== undefined
      && card.drawSiteThenMayPlayLandSite !== true) {
      throw new RangeError(`${path}.drawSiteThenMayPlayLandSite must be true when defined`);
    }
    if (card.drawSiteThenMayPlayWaterSite !== undefined
      && card.drawSiteThenMayPlayWaterSite !== true) {
      throw new RangeError(`${path}.drawSiteThenMayPlayWaterSite must be true when defined`);
    }
    if (card.drawSpells !== undefined && (!Number.isSafeInteger(card.drawSpells)
      || card.drawSpells < 1
      || card.drawSpells > MAX_DECK_CARDS)) {
      throw new RangeError(`${path}.drawSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`);
    }
    if (card.millSites !== undefined && (!Number.isSafeInteger(card.millSites)
      || card.millSites < 1
      || card.millSites > MAX_DECK_CARDS)) {
      throw new RangeError(`${path}.millSites must be a safe integer between 1 and ${MAX_DECK_CARDS}`);
    }
    if (card.millSpells !== undefined && (!Number.isSafeInteger(card.millSpells)
      || card.millSpells < 1
      || card.millSpells > MAX_DECK_CARDS)) {
      throw new RangeError(`${path}.millSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`);
    }
    if (card.targetPlayerDrawsSites !== undefined
      && (!Number.isSafeInteger(card.targetPlayerDrawsSites)
        || card.targetPlayerDrawsSites < 1
        || card.targetPlayerDrawsSites > MAX_DECK_CARDS)) {
      throw new RangeError(
        `${path}.targetPlayerDrawsSites must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
      );
    }
    if (card.targetPlayerDrawsSpells !== undefined
      && (!Number.isSafeInteger(card.targetPlayerDrawsSpells)
        || card.targetPlayerDrawsSpells < 1
        || card.targetPlayerDrawsSpells > MAX_DECK_CARDS)) {
      throw new RangeError(
        `${path}.targetPlayerDrawsSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
      );
    }
    if (card.targetPlayerDiscardsCards !== undefined
      && (!Number.isSafeInteger(card.targetPlayerDiscardsCards)
        || card.targetPlayerDiscardsCards < 1
        || card.targetPlayerDiscardsCards > MAX_DECK_CARDS)) {
      throw new RangeError(
        `${path}.targetPlayerDiscardsCards must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
      );
    }
    if (!Number.isSafeInteger(card.manaCost) || card.manaCost < 0) {
      throw new RangeError(`${path}.manaCost must be a supported nonnegative safe integer`);
    }
    rejectUnknownThresholds(card.thresholds, path, elements);
    for (const element of elements) {
      if (!Number.isSafeInteger(card.thresholds[element]) || card.thresholds[element] < 0) {
        throw new RangeError(`${path}.thresholds.${element} must be a nonnegative safe integer`);
      }
    }
    return;
  }
  if (card.cardType !== 'minion') throw new RangeError(`${path}.cardType is unsupported`);
  if (card.airborne !== undefined && typeof card.airborne !== 'boolean') {
    throw new RangeError(`${path}.airborne must be boolean`);
  }
  if (card.disabledUnlessAdjacentAlliedSpellcaster !== undefined && card.disabledUnlessAdjacentAlliedSpellcaster !== true) {
    throw new RangeError(`${path}.disabledUnlessAdjacentAlliedSpellcaster must be true`);
  }
  if (card.charge !== undefined && typeof card.charge !== 'boolean') {
    throw new RangeError(`${path}.charge must be boolean`);
  }
  if (card.cannotAttackSites !== undefined && typeof card.cannotAttackSites !== 'boolean') {
    throw new RangeError(`${path}.cannotAttackSites must be boolean`);
  }
  if (card.cannotDefend !== undefined && typeof card.cannotDefend !== 'boolean') {
    throw new RangeError(`${path}.cannotDefend must be boolean`);
  }
  if (card.cannotDefendOrIntercept !== undefined && typeof card.cannotDefendOrIntercept !== 'boolean') {
    throw new RangeError(`${path}.cannotDefendOrIntercept must be boolean`);
  }
  if (card.connectsSides !== undefined && typeof card.connectsSides !== 'boolean') {
    throw new RangeError(`${path}.connectsSides must be boolean`);
  }
  if (card.connectsSides === true && 'occupiesSquareArea' in card) {
    throw new RangeError(`${path}.connectsSides is not supported for a minion that occupies several squares`);
  }
  if (card.turnsFromHand !== undefined) {
    const turn = card.turnsFromHand;
    if (typeof turn !== 'object' || turn === null || Object.keys(turn).sort().join() !== 'subtypes,thresholds'
      || !Array.isArray(turn.subtypes) || turn.subtypes.length === 0
      || !turn.subtypes.every((name: unknown) => typeof name === 'string' && name.length > 0)
      || typeof turn.thresholds !== 'object' || turn.thresholds === null) {
      throw new RangeError(`${path}.turnsFromHand needs subtypes and thresholds`);
    }
    for (const element of elements) {
      if (!Number.isSafeInteger(turn.thresholds[element]) || turn.thresholds[element] < 0) {
        throw new RangeError(`${path}.turnsFromHand.thresholds.${element} must be a non-negative integer`);
      }
    }
    rejectUnknownThresholds(card.turnsFromHand.thresholds, `${path}.turnsFromHand`, elements);
  }
  if (card.castFromCemetery !== undefined && card.castFromCemetery !== true) {
    throw new RangeError(`${path}.castFromCemetery must be true when defined`);
  }
  if (card.castPlace === 'burrowed' && card.burrowing !== true) {
    throw new RangeError(`${path}.castPlace burrowed needs Burrowing`);
  }
  if (card.castPlace !== undefined && (!CAST_PLACES.includes(card.castPlace) || card.voidwalk !== undefined
    || card.occupiesSquareArea !== undefined || card.occupiesOuterSquares !== undefined)) {
    throw new RangeError(`${path}.castPlace is unsupported`);
  }
  if (card.picksUpCarriedArtifactsCosting !== undefined && (!Number.isInteger(card.picksUpCarriedArtifactsCosting)
    || card.picksUpCarriedArtifactsCosting < 1 || card.picksUpCarriedArtifactsCosting > 255)) {
    throw new RangeError(`${path}.picksUpCarriedArtifactsCosting must be 1-255`);
  }
  if (card.mayCarry !== undefined) {
    const carry: unknown = card.mayCarry;
    if (carry === null || typeof carry !== 'object' || Array.isArray(carry)
      || !['ally', 'allied-minion', 'minion'].includes((carry as { who?: string }).who ?? '')
      || Object.entries(carry).some(([key, value]) => key !== 'who' && !((key === 'any' || key === 'weaker') && value === true))) {
      throw new RangeError(`${path}.mayCarry is unsupported`);
    }
  }
  validateNameWords(card.nameWords, `${path}.nameWords`);
  for (const field of ['projectilesConnectTopBottom', 'untapsAtFirstDamageEachTurn', 'isBear', 'alsoArtifact',
    'cannotBeDisabled', 'cannotBeImmobilized', 'sealsRealmEdges', 'collectionMark', 'excessAttackDamageHitsSite', 'disablesRestingMinionsHereAndAhead', 'nearbyAlliesUnaffectedBySites', 'cannotBeForciblyMoved', 'occupiesOuterSquares'] as const) {
    if (card[field] !== undefined && card[field] !== true) throw new RangeError(`${path}.${field} must be true`);
  }
  if (card.occupiesOuterSquares === true) {
    const alone = ['attack', 'cardType', 'defense', 'elements', 'manaCost', 'occupiesOuterSquares', 'rarity', 'subtypes', 'thresholds'];
    const other = Object.entries(card).find(([field, value]) => value !== false && value !== undefined && !alone.includes(field));
    if (other !== undefined) throw new RangeError(`${path}.occupiesOuterSquares cannot be combined with ${other[0]}`);
  }
  if (card.untapsAtFirstDamageEachTurn === true && (card.afterSurvivingDamageProgram !== undefined
    || card.staticProgram?.effects.some(({ op }) => op === 'prevent-damage'))) {
    throw new RangeError(`${path}.untapsAtFirstDamageEachTurn cannot be combined with another answer to damage`);
  }
  if (card.connectsTopBottom !== undefined && typeof card.connectsTopBottom !== 'boolean') {
    throw new RangeError(`${path}.connectsTopBottom must be boolean`);
  }
  if (card.deathriteDrawSite !== undefined && typeof card.deathriteDrawSite !== 'boolean') {
    throw new RangeError(`${path}.deathriteDrawSite must be boolean`);
  }
  if (card.deathriteDrawSpells !== undefined && typeof card.deathriteDrawSpells !== 'boolean') {
    throw new RangeError(`${path}.deathriteDrawSpells must be boolean`);
  }
  if (card.deathriteMillSites !== undefined && typeof card.deathriteMillSites !== 'boolean') {
    throw new RangeError(`${path}.deathriteMillSites must be boolean`);
  }
  if (card.deathriteMillSpells !== undefined && typeof card.deathriteMillSpells !== 'boolean') {
    throw new RangeError(`${path}.deathriteMillSpells must be boolean`);
  }
  if (card.atLeavesSiteDamageEachUnitThere !== undefined
    && (!Number.isSafeInteger(card.atLeavesSiteDamageEachUnitThere) || card.atLeavesSiteDamageEachUnitThere < 1
      || card.atLeavesSiteDamageEachUnitThere > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atLeavesSiteDamageEachUnitThere must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.deathriteDamageEachUnitHere !== undefined
    && (!Number.isSafeInteger(card.deathriteDamageEachUnitHere)
      || card.deathriteDamageEachUnitHere < 1
      || card.deathriteDamageEachUnitHere > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.deathriteDamageEachUnitHere must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.deathriteHeal !== undefined
    && (!Number.isSafeInteger(card.deathriteHeal)
      || card.deathriteHeal < 1
      || card.deathriteHeal > MAX_COMBAT_STAT)) {
    throw new RangeError(`${path}.deathriteHeal must be a safe integer between 1 and ${MAX_COMBAT_STAT}`);
  }
  if (card.deathriteLoseLifePerNearbySiteControlled !== undefined
    && card.deathriteLoseLifePerNearbySiteControlled !== 1) {
    throw new RangeError(`${path}.deathriteLoseLifePerNearbySiteControlled must be 1`);
  }
  if (card.discardSpellToDamageRandomOtherUnitHere !== undefined
    && (!Number.isSafeInteger(card.discardSpellToDamageRandomOtherUnitHere)
      || card.discardSpellToDamageRandomOtherUnitHere < 1
      || card.discardSpellToDamageRandomOtherUnitHere > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.discardSpellToDamageRandomOtherUnitHere must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.discardRandomCardInsteadOfMana !== undefined
    && card.discardRandomCardInsteadOfMana !== true) {
    throw new RangeError(`${path}.discardRandomCardInsteadOfMana must be true when defined`);
  }
  if (card.ordinary !== undefined && card.ordinary !== true) {
    throw new RangeError(`${path}.ordinary must be true when defined`);
  }
  if (card.sacrificeMinionAtSummoningLocationForManaDiscount !== undefined
    && card.sacrificeMinionAtSummoningLocationForManaDiscount !== 2) {
    throw new RangeError(
      `${path}.sacrificeMinionAtSummoningLocationForManaDiscount must be 2`,
    );
  }
  if (card.discardRandomCardInsteadOfMana === true
    && card.sacrificeMinionAtSummoningLocationForManaDiscount === 2) {
    throw new RangeError(`${path} competing alternative summon payments are unsupported`);
  }
  if (card.lethal !== undefined && typeof card.lethal !== 'boolean') {
    throw new RangeError(`${path}.lethal must be boolean`);
  }
  if (card.healsControllerForStrikeDamage !== undefined
    && typeof card.healsControllerForStrikeDamage !== 'boolean') {
    throw new RangeError(`${path}.healsControllerForStrikeDamage must be boolean`);
  }
  if (card.burrowing !== undefined && typeof card.burrowing !== 'boolean') {
    throw new RangeError(`${path}.burrowing must be boolean`);
  }
  if (card.genesisDrawSite !== undefined && typeof card.genesisDrawSite !== 'boolean') {
    throw new RangeError(`${path}.genesisDrawSite must be boolean`);
  }
  if (card.genesisDrawSpells !== undefined
    && (!Number.isSafeInteger(card.genesisDrawSpells)
      || card.genesisDrawSpells < 1
      || card.genesisDrawSpells > MAX_DECK_CARDS)) {
    throw new RangeError(
      `${path}.genesisDrawSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
    );
  }
  if (card.genesisDamageEachOtherUnitHere !== undefined
    && card.genesisDamageEachOtherUnitHere !== 1) {
    throw new RangeError(`${path}.genesisDamageEachOtherUnitHere must be 1`);
  }
  if (card.genesisDisableSelfUntilDamaged !== undefined
    && card.genesisDisableSelfUntilDamaged !== true) {
    throw new RangeError(`${path}.genesisDisableSelfUntilDamaged must be true when defined`);
  }
  if (card.genesisStrikeEachEnemyHere !== undefined
    && card.genesisStrikeEachEnemyHere !== true) {
    throw new RangeError(`${path}.genesisStrikeEachEnemyHere must be true when defined`);
  }
  if (card.genesisUntapAdjacentAllies !== undefined
    && card.genesisUntapAdjacentAllies !== true) {
    throw new RangeError(`${path}.genesisUntapAdjacentAllies must be true when defined`);
  }
  if (card.genesisEachPlayerControlledByPreviousPlayerNextTurn !== undefined
    && card.genesisEachPlayerControlledByPreviousPlayerNextTurn !== true) {
    throw new RangeError(
      `${path}.genesisEachPlayerControlledByPreviousPlayerNextTurn must be true when defined`,
    );
  }
  if (card.genesisGainControlOfTappedMinionsHereUntilThisLeaves !== undefined
    && card.genesisGainControlOfTappedMinionsHereUntilThisLeaves !== true) {
    throw new RangeError(
      `${path}.genesisGainControlOfTappedMinionsHereUntilThisLeaves must be true when defined`,
    );
  }
  if (card.deathriteProgram !== undefined) {
    // The Rust engine owns which operations a Deathrite admits.
    validateEffectProgram(card.deathriteProgram, `${path}.deathriteProgram`, undefined, 'deathrite');
    if (card.deathriteProgram.effects.some((effect) => effect.op === 'heal-units'
      || (effect.op === 'strike' && (effect.recipients === 'source'
        || (effect.striker === 'source' && card.deathriteProgram!.effects.length > 1
          && !(card.deathriteProgram!.effects.length === 2 && card.deathriteProgram!.effects[0]!.op === 'choose-unit')))))) {
      throw new RangeError(`${path}.deathriteProgram healing units or striking with the source is unsupported`);
    }
    const [first, second] = card.deathriteProgram.effects;
    const mayWard = first?.op === 'may' && second?.op === 'ward-source-site' && card.deathriteProgram.effects.length === 2;
    if (!mayWard && card.deathriteProgram.effects.some((effect) => effect.op === 'may' || effect.op === 'teleport')) {
      throw new RangeError(`${path}.deathriteProgram may and teleport are unsupported for Deathrite programs`);
    }
    if (card.deathriteProgram.selection) {
      throw new RangeError(
        `${path}.deathriteProgram declared selection is unsupported for Deathrite programs`,
      );
    }
    if (Object.keys(card)
      .some((field) => field.startsWith('deathrite') && field !== 'deathriteProgram')) {
      throw new RangeError(
        `${path}.deathriteProgram cannot be mixed with legacy Deathrite effects`,
      );
    }
  }
  if (card.staticProgram !== undefined) {
    validateStaticProgram(card.staticProgram, `${path}.staticProgram`, 'minion');
    if (card.occupiesSquareArea !== undefined && card.staticProgram.effects.some((effect) =>
      effect.op === 'mod-power' && effect.per != null && ('bodyOfWater' in effect.per || 'connectedLand' in effect.per))) {
      throw new RangeError(`${path}.staticProgram connected sites need a source that occupies one site`);
    }
    if (card.staticProgram.effects.some((effect) => effect.op === 'flood')
      && (card.occupiesSquareArea !== undefined || card.burrowing === true || card.waterbound === true
        || card.landbound === true || card.disabledUnlessAdjacentAlliedSpellcaster === true)) {
      throw new RangeError(`${path}.staticProgram a flood needs a source that occupies one site, `
        + 'cannot burrow, and does not depend on where it is');
    }
    if (card.disabledUnlessAdjacentAlliedSpellcaster === true && card.spellcaster !== true
      && card.staticProgram.effects.some((effect) => effect.op === 'mod-power')
      && (card.burrowing === true || card.submerge === true || card.entersCarrying !== undefined
        || card.gainsPowerRangedAndSpellcasterAtopTower !== undefined)) {
      throw new RangeError(`${path}.staticProgram a minion that needs a Spellcaster and changes power `
        + 'must have one way to enter');
    }
    if (card.otherNearbyAlliesPowerBonus !== undefined
      || card.otherControlledMortalsPowerBonus !== undefined) {
      throw new RangeError(
        `${path}.staticProgram cannot be mixed with legacy continuous power effects`,
      );
    }
  }
  if (card.genesisProgram !== undefined) {
    validateEffectProgram(card.genesisProgram, `${path}.genesisProgram`, undefined, 'genesis');
    const hasLegacyGenesisField = Object.keys(card)
      .some((field) => field.startsWith('genesis') && field !== 'genesisProgram');
    if (hasLegacyGenesisField) {
      throw new RangeError(
        `${path}.genesisProgram cannot be mixed with legacy Genesis effects`,
      );
    }
  }
  if (card.activatedProgram !== undefined) {
    validateActivatedProgram(card.activatedProgram, `${path}.activatedProgram`, false, true);
    if (card.activatedProgram.program.effects.some((effect) =>
      effect.op === 'flood-site' && effect.duration === 'until-used-again')) {
      throw new RangeError(
        `${path}.activatedProgram a flood until used again requires an avatar source`,
      );
    }
    if (card.tapToDamageEachUnitAtAdjacentLocation !== undefined) {
      throw new RangeError(
        `${path}.activatedProgram cannot be mixed with the legacy area damage activation`,
      );
    }
  }
  if (card.atEndOfControllerTurnProgram !== undefined) {
    validateEffectProgram(card.atEndOfControllerTurnProgram, `${path}.atEndOfControllerTurnProgram`, undefined, 'turn-end');
    if (card.atEndOfControllerTurnProgram.selection?.kind === 'location') {
      throw new RangeError(
        `${path}.atEndOfControllerTurnProgram location selection is unsupported for end-of-turn programs`,
      );
    }
    if (LEGACY_END_OF_TURN_FIELDS.some((field) => card[field] !== undefined)) {
      throw new RangeError(
        `${path}.atEndOfControllerTurnProgram cannot be mixed with legacy end-of-turn effects`,
      );
    }
  }
  if (card.afterSurvivingDamageProgram !== undefined) {
    const program: unknown = card.afterSurvivingDamageProgram;
    validateEffectProgram(program, `${path}.afterSurvivingDamageProgram`, undefined, 'survived-damage');
    const [heal, ...others] = program.effects;
    if (heal?.op !== 'heal-units' || heal.recipients !== 'source' || typeof heal.amount !== 'object'
      || !('damage' in heal.amount) || others.length > 0 || program.selection
      || program.optionalSelection) {
      throw new RangeError(
        `${path}.afterSurvivingDamageProgram only healing the source of all its damage is supported`,
      );
    }
  }
  if (card.atEntersPlaceProgram !== undefined) {
    const entryPath = `${path}.atEntersPlaceProgram`;
    const ability: unknown = card.atEntersPlaceProgram;
    if (ability === null || typeof ability !== 'object' || Array.isArray(ability)) {
      throw new RangeError(`${entryPath} must be an object`);
    }
    const value = ability as Record<string, unknown>;
    const unknownField = Object.keys(value).find((key) => !['limit', 'place', 'program', 'who'].includes(key));
    if (unknownField) throw new RangeError(`${entryPath}.${unknownField} is unsupported`);
    const ambush = value.who === 'enemy';
    if (ambush && (canonicalJson(ability as JsonValue) !== canonicalJson(AMBUSH) || card.burrowing !== true
      || card.occupiesSquareArea !== undefined)) {
      throw new RangeError(`${entryPath} may only let a one-square minion with Burrowing come up where an enemy enters`);
    }
    if (!ambush && value.who !== 'self') throw new RangeError(`${entryPath}.who must be self`);
    if (!ambush && value.place !== 'corner') throw new RangeError(`${entryPath}.place must be corner`);
    if (!ambush && value.limit !== 'first-per-place') throw new RangeError(`${entryPath}.limit must be first-per-place`);
    if (Object.keys(card).some((field) => field.startsWith('genesis'))) {
      throw new RangeError(`${entryPath} cannot be combined with Genesis effects`);
    }
    const program: unknown = value.program;
    validateEffectProgram(program, `${entryPath}.program`, undefined, 'enters-place');
    if (program.effects.length > 64 || program.effects.some((effect) => effect.op === 'draw'
      && (!Number.isInteger(effect.count) || effect.count < 1 || effect.count > 32
        || !['atlas', 'spellbook'].includes(effect.zone)))) {
      throw new RangeError(`${entryPath}.program is malformed`);
    }
    if (program.selection || program.optionalSelection || program.effects.length < 1
      || !ambush && program.effects.some((effect) => !['may', 'draw', 'draw-card'].includes(effect.op))) {
      throw new RangeError(`${entryPath}.program only draws are supported`);
    }
  }
  if (card.atStartOfControllerTurnProgram !== undefined) {
    validateEffectProgram(card.atStartOfControllerTurnProgram, `${path}.atStartOfControllerTurnProgram`, undefined, 'turn-start');
    if (card.atStartOfControllerTurnProgram.selection?.kind === 'location') {
      throw new RangeError(
        `${path}.atStartOfControllerTurnProgram location selection is unsupported for start-of-turn programs`,
      );
    }
    if (Object.keys(card).some((field) =>
      field.startsWith('atStartOf') && field !== 'atStartOfControllerTurnProgram')) {
      throw new RangeError(
        `${path}.atStartOfControllerTurnProgram cannot be mixed with legacy start-of-turn effects`,
      );
    }
  }
  if (card.nearbyAvatarsMayDiscardCardToGainControlOfThis !== undefined
    && card.nearbyAvatarsMayDiscardCardToGainControlOfThis !== true) {
    throw new RangeError(
      `${path}.nearbyAvatarsMayDiscardCardToGainControlOfThis must be true when defined`,
    );
  }
  if (card.genesisMayDamageTargetAdjacentUnit !== undefined
    && card.genesisMayDamageTargetAdjacentUnit !== 2) {
    throw new RangeError(`${path}.genesisMayDamageTargetAdjacentUnit must be 2`);
  }
  if (card.genesisHealController !== undefined && card.genesisHealController !== 2) {
    throw new RangeError(`${path}.genesisHealController must be 2`);
  }
  if (card.genesisLoseControllerLife !== undefined && card.genesisLoseControllerLife !== 2) {
    throw new RangeError(`${path}.genesisLoseControllerLife must be 2`);
  }
  if (card.gainsPowerRangedAndSpellcasterAtopTower !== undefined
    && card.gainsPowerRangedAndSpellcasterAtopTower !== 2) {
    throw new RangeError(`${path}.gainsPowerRangedAndSpellcasterAtopTower must be 2`);
  }
  if (card.diesAtEndOfControllerTurn !== undefined
    && card.diesAtEndOfControllerTurn !== true) {
    throw new RangeError(`${path}.diesAtEndOfControllerTurn must be true when defined`);
  }
  if (card.gainsStealthAtEndOfTurn !== undefined && typeof card.gainsStealthAtEndOfTurn !== 'boolean') {
    throw new RangeError(`${path}.gainsStealthAtEndOfTurn must be boolean`);
  }
  if (card.gainsStealthAtEndOfTurnIfNoEnemiesNearby !== undefined
    && typeof card.gainsStealthAtEndOfTurnIfNoEnemiesNearby !== 'boolean') {
    throw new RangeError(
      `${path}.gainsStealthAtEndOfTurnIfNoEnemiesNearby must be boolean`,
    );
  }
  if (card.gainsStealthAtEndOfTurn === true
    && card.gainsStealthAtEndOfTurnIfNoEnemiesNearby === true) {
    throw new RangeError(
      `${path} simultaneous unconditional and conditional end-turn Stealth are unsupported`,
    );
  }
  if (card.immobile !== undefined && typeof card.immobile !== 'boolean') {
    throw new RangeError(`${path}.immobile must be boolean`);
  }
  if (card.lanceCount !== undefined
    && (!Number.isSafeInteger(card.lanceCount) || card.lanceCount < 1 || card.lanceCount > 3)) {
    throw new RangeError(`${path}.lanceCount must be a safe integer between 1 and 3`);
  }
  if (card.mayStepAfterRangedStrike !== undefined
    && card.mayStepAfterRangedStrike !== true) {
    throw new RangeError(`${path}.mayStepAfterRangedStrike must be true when defined`);
  }
  if (card.mayRangedStrikeOnceDuringBasicMovement !== undefined
    && card.mayRangedStrikeOnceDuringBasicMovement !== true) {
    throw new RangeError(
      `${path}.mayRangedStrikeOnceDuringBasicMovement must be true when defined`,
    );
  }
  if (card.mayRangedStrikeOnceDuringBasicMovement === true && card.ranged !== true) {
    throw new RangeError(`${path}.mayRangedStrikeOnceDuringBasicMovement requires ranged`);
  }
  if (card.atStartOfControllerTurnDrawSites !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnDrawSites)
      || card.atStartOfControllerTurnDrawSites < 1
      || card.atStartOfControllerTurnDrawSites > MAX_DECK_CARDS)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnDrawSites must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
    );
  }
  if (card.atStartOfControllerTurnDrawSpells !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnDrawSpells)
      || card.atStartOfControllerTurnDrawSpells < 1
      || card.atStartOfControllerTurnDrawSpells > MAX_DECK_CARDS)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnDrawSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
    );
  }
  if (card.atStartOfControllerTurnMillSites !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnMillSites)
      || card.atStartOfControllerTurnMillSites < 1
      || card.atStartOfControllerTurnMillSites > MAX_DECK_CARDS)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnMillSites must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
    );
  }
  if (card.atStartOfControllerTurnMillSpells !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnMillSpells)
      || card.atStartOfControllerTurnMillSpells < 1
      || card.atStartOfControllerTurnMillSpells > MAX_DECK_CARDS)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnMillSpells must be a safe integer between 1 and ${MAX_DECK_CARDS}`,
    );
  }
  if (card.atStartOfControllerTurnControllerGainsLife !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnControllerGainsLife)
      || card.atStartOfControllerTurnControllerGainsLife < 1
      || card.atStartOfControllerTurnControllerGainsLife > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnControllerGainsLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atStartOfControllerTurnControllerGainsMana !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnControllerGainsMana)
      || card.atStartOfControllerTurnControllerGainsMana < 1
      || card.atStartOfControllerTurnControllerGainsMana > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnControllerGainsMana must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atStartOfControllerTurnControllerLosesLife !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnControllerLosesLife)
      || card.atStartOfControllerTurnControllerLosesLife < 1
      || card.atStartOfControllerTurnControllerLosesLife > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnControllerLosesLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atEndOfControllerTurnDamageEachOtherUnitHere !== undefined
    && (!Number.isSafeInteger(card.atEndOfControllerTurnDamageEachOtherUnitHere)
      || card.atEndOfControllerTurnDamageEachOtherUnitHere < 1
      || card.atEndOfControllerTurnDamageEachOtherUnitHere > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atEndOfControllerTurnDamageEachOtherUnitHere must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if ([
    card.atEndOfControllerTurnControllerGainsLife,
    card.atEndOfControllerTurnControllerLosesLife,
    card.atEndOfControllerTurnDamageEachOtherUnitHere,
  ].filter((fact) => fact !== undefined).length > 1) {
    throw new RangeError(
      `${path} end-of-turn life and damage facts cannot be combined: write one ability as atEndOfControllerTurnProgram`,
    );
  }
  if (card.atEndOfControllerTurnControllerGainsLife !== undefined
    && (!Number.isSafeInteger(card.atEndOfControllerTurnControllerGainsLife)
      || card.atEndOfControllerTurnControllerGainsLife < 1
      || card.atEndOfControllerTurnControllerGainsLife > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atEndOfControllerTurnControllerGainsLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atEndOfControllerTurnControllerLosesLife !== undefined
    && (!Number.isSafeInteger(card.atEndOfControllerTurnControllerLosesLife)
      || card.atEndOfControllerTurnControllerLosesLife < 1
      || card.atEndOfControllerTurnControllerLosesLife > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atEndOfControllerTurnControllerLosesLife must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atStartOfControllerTurnDamageEachOtherUnitHere !== undefined
    && (!Number.isSafeInteger(card.atStartOfControllerTurnDamageEachOtherUnitHere)
      || card.atStartOfControllerTurnDamageEachOtherUnitHere < 1
      || card.atStartOfControllerTurnDamageEachOtherUnitHere > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnDamageEachOtherUnitHere must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.atStartOfControllerTurnLureNearbyEnemyMinion !== undefined
    && card.atStartOfControllerTurnLureNearbyEnemyMinion !== true) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnLureNearbyEnemyMinion must be true when defined`,
    );
  }
  if (card.atStartOfControllerTurnTeleportToRandomSiteOrVoid !== undefined
    && card.atStartOfControllerTurnTeleportToRandomSiteOrVoid !== true) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnTeleportToRandomSiteOrVoid must be true when defined`,
    );
  }
  if (card.atStartOfControllerTurnTeleportToRandomSiteOrVoid === true
    && card.voidwalk !== true) {
    throw new RangeError(
      `${path}.atStartOfControllerTurnTeleportToRandomSiteOrVoid requires voidwalk`,
    );
  }
  if (card.rangedSteps !== undefined) {
    if (!Number.isSafeInteger(card.rangedSteps) || (card.rangedSteps as number) < 2
      || (card.rangedSteps as number) > 5) {
      throw new RangeError(`${path}.rangedSteps must be an integer from 2 to 5`);
    }
    if (card.ranged !== true) throw new RangeError(`${path}.rangedSteps requires ranged`);
  }
  if (card.movementBonus !== undefined
    && (!Number.isSafeInteger(card.movementBonus)
      || card.movementBonus < 1
      || card.movementBonus > 3)) {
    throw new RangeError(`${path}.movementBonus must be a safe integer between 1 and 3`);
  }
  if (card.demon !== undefined && card.demon !== true) {
    throw new RangeError(`${path}.demon must be true when defined`);
  }
  if (card.mortal !== undefined && card.mortal !== true) {
    throw new RangeError(`${path}.mortal must be true when defined`);
  }
  if (card.undead !== undefined && card.undead !== true) {
    throw new RangeError(`${path}.undead must be true when defined`);
  }
  if (card.nearbyEnemiesPermanentlyLoseStealth !== undefined
    && card.nearbyEnemiesPermanentlyLoseStealth !== true) {
    throw new RangeError(`${path}.nearbyEnemiesPermanentlyLoseStealth must be true when defined`);
  }
  if (card.otherNearbyAlliesPowerBonus !== undefined
    && card.otherNearbyAlliesPowerBonus !== 1) {
    throw new RangeError(`${path}.otherNearbyAlliesPowerBonus must be 1`);
  }
  if (card.otherControlledMortalsPowerBonus !== undefined
    && card.otherControlledMortalsPowerBonus !== 1) {
    throw new RangeError(`${path}.otherControlledMortalsPowerBonus must be 1`);
  }
  if (card.nearbyDamagePrevention !== undefined) {
    validateNearbyDamagePrevention(card.nearbyDamagePrevention, `${path}.nearbyDamagePrevention`);
  }
  if (card.preventsDamageFromUnitsWithPowerAtLeast !== undefined
    && (!Number.isSafeInteger(card.preventsDamageFromUnitsWithPowerAtLeast)
      || card.preventsDamageFromUnitsWithPowerAtLeast < 1
      || card.preventsDamageFromUnitsWithPowerAtLeast > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.preventsDamageFromUnitsWithPowerAtLeast must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.occupiesSquareArea !== undefined && card.occupiesSquareArea !== 2) {
    throw new RangeError(`${path}.occupiesSquareArea must be 2`);
  }
  if (card.movesOnlySideways !== undefined && typeof card.movesOnlySideways !== 'boolean') {
    throw new RangeError(`${path}.movesOnlySideways must be boolean`);
  }
  if (card.movesOnlyForward !== undefined && typeof card.movesOnlyForward !== 'boolean') {
    throw new RangeError(`${path}.movesOnlyForward must be boolean`);
  }
  if (card.movesOnlyForward && card.movesOnlySideways) {
    throw new RangeError(`${path} cannot move only forward and only sideways`);
  }
  if (card.mustBeCastBurrowed !== undefined && typeof card.mustBeCastBurrowed !== 'boolean') {
    throw new RangeError(`${path}.mustBeCastBurrowed must be boolean`);
  }
  if (card.mustBeCastBurrowed && !card.burrowing) {
    throw new RangeError(`${path}.mustBeCastBurrowed requires Burrowing`);
  }
  if (card.mustBeCastSubmerged !== undefined && typeof card.mustBeCastSubmerged !== 'boolean') {
    throw new RangeError(`${path}.mustBeCastSubmerged must be boolean`);
  }
  if (card.mustBeCastSubmerged && !card.submerge) {
    throw new RangeError(`${path}.mustBeCastSubmerged requires Submerge`);
  }
  if (card.mustBeCastBurrowed && card.mustBeCastSubmerged) {
    throw new RangeError(`${path} cannot require both burrowed and submerged casting`);
  }
  if (card.mustAttackAUnitIfAble !== undefined && card.mustAttackAUnitIfAble !== true) {
    throw new RangeError(`${path}.mustAttackAUnitIfAble must be true when defined`);
  }
  if (card.enemiesMustAttackThisIfAble !== undefined && card.enemiesMustAttackThisIfAble !== true) {
    throw new RangeError(`${path}.enemiesMustAttackThisIfAble must be true when defined`);
  }
  if (card.mustBeCastToWaterSite !== undefined && typeof card.mustBeCastToWaterSite !== 'boolean') {
    throw new RangeError(`${path}.mustBeCastToWaterSite must be boolean`);
  }
  if (card.ranged !== undefined && typeof card.ranged !== 'boolean') {
    throw new RangeError(`${path}.ranged must be boolean`);
  }
  if (card.tapToShootProjectileDamage !== undefined
    && (!Number.isSafeInteger(card.tapToShootProjectileDamage)
      || card.tapToShootProjectileDamage < 1
      || card.tapToShootProjectileDamage > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.tapToShootProjectileDamage must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.shootsDragProjectile !== undefined && typeof card.shootsDragProjectile !== 'boolean') {
    throw new RangeError(`${path}.shootsDragProjectile must be boolean`);
  }
  if (card.siteProvidesNoThreshold !== undefined && card.siteProvidesNoThreshold !== true) {
    throw new RangeError(`${path}.siteProvidesNoThreshold must be true when defined`);
  }
  if (card.siteProvidesNoThreshold === true && (card.landbound === true || card.waterbound === true
    || card.disabledUnlessAdjacentAlliedSpellcaster === true)) {
    throw new RangeError(
      `${path}.siteProvidesNoThreshold needs a minion whose abilities do not depend on where it is`,
    );
  }
  if (card.spellcaster !== undefined && typeof card.spellcaster !== 'boolean') {
    throw new RangeError(`${path}.spellcaster must be boolean`);
  }
  if (card.stealth !== undefined && typeof card.stealth !== 'boolean') {
    throw new RangeError(`${path}.stealth must be boolean`);
  }
  if (card.strikesFirstWhileAttacking !== undefined && typeof card.strikesFirstWhileAttacking !== 'boolean') {
    throw new RangeError(`${path}.strikesFirstWhileAttacking must be boolean`);
  }
  if (card.strikesFirstWhileDefending !== undefined && typeof card.strikesFirstWhileDefending !== 'boolean') {
    throw new RangeError(`${path}.strikesFirstWhileDefending must be boolean`);
  }
  if (card.submerge !== undefined && typeof card.submerge !== 'boolean') {
    throw new RangeError(`${path}.submerge must be boolean`);
  }
  if (card.takesLessDamage !== undefined
    && (!Number.isSafeInteger(card.takesLessDamage) || card.takesLessDamage < 1 || card.takesLessDamage > MAX_COMBAT_STAT)) {
    throw new RangeError(
      `${path}.takesLessDamage must be a safe integer between 1 and ${MAX_COMBAT_STAT}`,
    );
  }
  if (card.preventsDamageFrom !== undefined
    && !DAMAGE_PREVENTION_SOURCES.includes(card.preventsDamageFrom)) {
    throw new RangeError(`${path}.preventsDamageFrom is unsupported`);
  }
  if (card.token !== undefined && card.token !== true) {
    throw new RangeError(`${path}.token must be true when defined`);
  }
  if (card.ward !== undefined && typeof card.ward !== 'boolean') {
    throw new RangeError(`${path}.ward must be boolean`);
  }
  if (Number(card.takesLessDamage !== undefined)
      + Number(card.ward === true)
      + Number(card.preventsDamageFrom !== undefined)
      + Number(card.preventsDamageFromUnitsWithPowerAtLeast !== undefined) > 1) {
    throw new RangeError(`${path} competing damage prevention effects are unsupported`);
  }
  if (card.voidwalk !== undefined && typeof card.voidwalk !== 'boolean') {
    throw new RangeError(`${path}.voidwalk must be boolean`);
  }
  if (card.landbound !== undefined && typeof card.landbound !== 'boolean') {
    throw new RangeError(`${path}.landbound must be boolean`);
  }
  if (card.waterbound !== undefined && typeof card.waterbound !== 'boolean') {
    throw new RangeError(`${path}.waterbound must be boolean`);
  }
  if (card.outerbound !== undefined && typeof card.outerbound !== 'boolean') {
    throw new RangeError(`${path}.outerbound must be boolean`);
  }
  if (card.outerbound === true && (card.landbound === true || card.waterbound === true)) {
    throw new RangeError(`${path} Outerbound with Landbound or Waterbound is unsupported`);
  }
  if (card.landbound === true && card.waterbound === true) {
    throw new RangeError(`${path} Landbound with Waterbound is unsupported`);
  }
  if (card.summonToAnySite !== undefined && typeof card.summonToAnySite !== 'boolean') {
    throw new RangeError(`${path}.summonToAnySite must be boolean`);
  }
  for (const field of ['mustBeCastAwayFromAllies', 'cannotBeTargetedByMagic'] as const) {
    if (card[field] !== undefined && typeof card[field] !== 'boolean') {
      throw new RangeError(`${path}.${field} must be boolean`);
    }
  }
  if (card.mustBeCastAwayFromAllies === true
    && (['burrowing', 'submerge', 'voidwalk', 'occupiesSquareArea'] as const)
      .some((field) => card[field] !== undefined)) {
    throw new RangeError(`${path}.mustBeCastAwayFromAllies is supported only for a one-square minion of the surface`);
  }
  if (card.mustBeCastToOuterColumn !== undefined
    && typeof card.mustBeCastToOuterColumn !== 'boolean') {
    throw new RangeError(`${path}.mustBeCastToOuterColumn must be boolean`);
  }
  if (card.tapForMana !== undefined
    && (!Number.isSafeInteger(card.tapForMana) || card.tapForMana < 1 || card.tapForMana > MAX_COMBAT_STAT)) {
    throw new RangeError(path + '.tapForMana must be a safe integer between 1 and ' + MAX_COMBAT_STAT);
  }
  if (card.doesNotUntapDuringControllersStartPhase !== undefined
    && card.doesNotUntapDuringControllersStartPhase !== true) {
    throw new RangeError(
      `${path}.doesNotUntapDuringControllersStartPhase must be true when defined`,
    );
  }
  if (card.untapsAtEndOfControllerTurn !== undefined
    && card.untapsAtEndOfControllerTurn !== true) {
    throw new RangeError(`${path}.untapsAtEndOfControllerTurn must be true when defined`);
  }
  if (card.tapToDamageEachUnitAtAdjacentLocation !== undefined
    && card.tapToDamageEachUnitAtAdjacentLocation !== 2) {
    throw new RangeError(`${path}.tapToDamageEachUnitAtAdjacentLocation must be 2`);
  }
  if (card.provides !== undefined && !elements.includes(card.provides)) {
    throw new RangeError(`${path}.provides must be a supported element`);
  }
  validateMinionMetadata(card, path, elements);
  validateForm(card, path);
  for (const field of ['attack', 'defense'] as const) {
    if (!Number.isSafeInteger(card[field])
      || card[field] < 0
      || ((field === 'attack' || field === 'defense') && card[field] > MAX_COMBAT_STAT)) {
      throw new RangeError(`${path}.${field} must be a supported nonnegative safe integer`);
    }
  }
  if (!Object.prototype.hasOwnProperty.call(card, 'manaCost')) {
    throw new RangeError(`${path}.manaCost must be defined`);
  }
  if (card.manaCost === null) {
    if (card.token !== true && card.form !== true) {
      throw new RangeError(`${path}.manaCost may be null only for token minions`);
    }
  } else if (!Number.isSafeInteger(card.manaCost) || card.manaCost < 0) {
    throw new RangeError(`${path}.manaCost must be a supported nonnegative safe integer or null for token minions`);
  }
  rejectUnknownThresholds(card.thresholds, path, elements);
  for (const element of elements) {
    if (!Number.isSafeInteger(card.thresholds[element]) || card.thresholds[element] < 0) {
      throw new RangeError(`${path}.thresholds.${element} must be a nonnegative safe integer`);
    }
  }
}

function validateDeck(
  deck: GameDeckSpec,
  path: string,
  cards: Readonly<Record<string, GameCardDefinition>>,
): void {
  requireCardId(deck.avatar, `${path}.avatar`);
  for (const zone of ['atlas', 'spellbook'] as const) {
    if (deck[zone].length < 3 || deck[zone].length > MAX_DECK_CARDS) {
      throw new RangeError(`${path}.${zone} must contain 3-${MAX_DECK_CARDS} cards`);
    }
    deck[zone].forEach((cardId, index) => requireCardId(cardId, `${path}.${zone}[${index}]`));
  }
  if (cards[deck.avatar]?.cardType !== 'avatar') throw new RangeError(`${path}.avatar must reference an avatar`);
  deck.atlas.forEach((cardId, index) => {
    if (cards[cardId]?.cardType !== 'site') throw new RangeError(`${path}.atlas[${index}] must reference a site`);
  });
  const collection = deck.collection ?? [];
  if (collection.length > MAX_COLLECTION_CARDS) {
    throw new RangeError(`${path}.collection must contain at most ${MAX_COLLECTION_CARDS} cards`);
  }
  collection.forEach((cardId, index) => requireCardId(cardId, `${path}.collection[${index}]`));
  for (const [zone, spells] of [['spellbook', deck.spellbook], ['collection', collection]] as const) spells.forEach((cardId, index) => {
    const definition = cards[cardId];
    if (!(zone === 'collection' && definition?.cardType === 'site') && ((definition?.cardType !== 'artifact'
      && definition?.cardType !== 'aura'
      && definition?.cardType !== 'minion'
      && definition?.cardType !== 'magic')
      || definition?.cardType === 'minion' && (definition.token === true || definition.form === true)
      || definition?.cardType === 'artifact' && definition.token === true)) {
      throw new RangeError(`${path}.${zone}[${index}] references an unsupported spell`);
    }
  });
}

export function createGameManifest(input: GameManifestInput): GameManifest {
  if (!Number.isInteger(input.seed) || input.seed < 0 || input.seed > 0xffff_ffff) {
    throw new RangeError('seed must be an unsigned 32-bit integer');
  }
  if (input.firstSeat !== 'north' && input.firstSeat !== 'south') {
    throw new RangeError('firstSeat is unsupported');
  }
  if (input.authority.mode !== 'private-local' && input.authority.mode !== 'synthetic') {
    throw new RangeError('authority.mode is unsupported');
  }
  const cardEntries = Object.entries(input.cards).sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0);
  if (cardEntries.length === 0 || cardEntries.length > 5_000) {
    throw new RangeError('cards must contain 1-5000 definitions');
  }
  cardEntries.forEach(([cardId, card]) => {
    requireCardId(cardId, 'cards key');
    validateCardDefinition(card, `cards.${cardId}`);
  });
  const referencedCardIds = new Set((['north', 'south'] as const).flatMap((seat) => {
    const deck = input.decks[seat];
    return [deck.avatar, ...deck.atlas, ...deck.spellbook, ...deck.collection ?? []];
  }));
  for (const cardId of referencedCardIds) {
    const definition = input.cards[cardId];
    if (definition === undefined) continue;
    for (const requirement of tokenRequirements(definition)) {
      const token = input.cards[requirement.cardId];
      if (requirement.kind === 'form') {
        if (token?.cardType !== 'minion' || token.form !== true) {
          throw new RangeError(`cards.${cardId} transform-self must reference a minion form`);
        }
        referencedCardIds.add(requirement.cardId);
        continue;
      }
      if (token?.cardType !== requirement.kind || token.token !== true
        || (requirement.placement === 'carried'
          && token.cardType === 'artifact' && token.cannotBeCarried === true)) {
        throw new RangeError(`cards.${cardId} token effect must reference a token ${requirement.kind}`);
      }
      referencedCardIds.add(requirement.cardId);
    }
  }
  if (cardEntries.length !== referencedCardIds.size
    || cardEntries.some(([cardId]) => !referencedCardIds.has(cardId))) {
    throw new RangeError('cards must contain exactly the deck-referenced definitions');
  }
  const earthProgram = cardEntries.find(([, card]) => card.cardType === 'site'
    && card.genesisProgram !== undefined && card.elements.includes('earth'));
  if (earthProgram && cardEntries.some(([, card]) => card.cardType === 'avatar'
    && card.earthSitePlayCreatesAdjacentRubble === true)) {
    throw new RangeError(
      `cards.${earthProgram[0]}.genesisProgram on an earth site is unsupported beside an Avatar whose earth sites create Rubble`,
    );
  }
  if (cardEntries.some(([, card]) => card.cardType === 'magic'
    && card.effectProgram?.selection?.kind === 'location'
    && card.effectProgram.selection.orNear !== undefined)) {
    for (const [cardId, card] of cardEntries) {
      if (card.cardType === 'minion' && card.subtypes === undefined) {
        throw new RangeError(`orNear requires subtype metadata on minion ${cardId}`);
      }
    }
  }
  validateContinuousControl(cardEntries);
  validateSiteForms(input.cards);
  validateListedElements(cardEntries.map(([, card]) => card));
  validateDeck(input.decks.north, 'decks.north', input.cards);
  validateDeck(input.decks.south, 'decks.south', input.cards);
  requireCardId(input.authority.revisionId, 'authority.revisionId');
  if (!/^sha256:[0-9a-f]{64}$/.test(input.authority.contentHash)) {
    throw new RangeError('authority.contentHash must be a SHA-256 identity');
  }

  const body = deepFreeze({
    authority: { ...input.authority },
    cards: Object.fromEntries(cardEntries.map(([cardId, card]) => [cardId,
      card.cardType === 'avatar'
        ? {
          attack: card.attack,
          cardType: 'avatar' as const,
          defense: card.defense,
          drawSpell: card.drawSpell,
          ...(card.earthSitePlayCreatesAdjacentRubble === true
            ? { earthSitePlayCreatesAdjacentRubble: true as const }
            : {}),
          life: card.life,
          ...(card.staticProgram !== undefined
            ? { staticProgram: cloneEffectProgram(card.staticProgram) } : {}),
            ...('lentProgram' in card && card.lentProgram !== undefined
              ? { lentProgram: { ...structuredClone(card.lentProgram), program: cloneEffectProgram(card.lentProgram.program) } }
              : {}),
            ...(card.whenProgram !== undefined
              ? { whenProgram: { program: cloneEffectProgram(card.whenProgram.program), when: structuredClone(card.whenProgram.when) } }
              : {}),
          ...(card.activatedProgram !== undefined
            ? { activatedProgram: cloneEffectProgram(card.activatedProgram) }
            : {}),
          ...(card.replaceAdjacentRubbleWithTopAtlasSite === true
            ? { replaceAdjacentRubbleWithTopAtlasSite: true as const }
            : {}),
          ...(card.takesLessDamage !== undefined ? { takesLessDamage: card.takesLessDamage } : {}),
          ...(card.tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn === true
            ? { tapDamageRandomOtherUnitAtNearbyLocationPerAirThresholdCastThisTurn: true as const }
            : {}),
        }
        : card.cardType === 'artifact'
          ? {
            cardType: 'artifact' as const,
          ...(card.staticProgram !== undefined
            ? { staticProgram: cloneEffectProgram(card.staticProgram) } : {}),
            ...('lentProgram' in card && card.lentProgram !== undefined
              ? { lentProgram: { ...structuredClone(card.lentProgram), program: cloneEffectProgram(card.lentProgram.program) } }
              : {}),
            ...(card.whenProgram !== undefined
              ? { whenProgram: { program: cloneEffectProgram(card.whenProgram.program), when: structuredClone(card.whenProgram.when) } }
              : {}),
            ...(card.elements !== undefined ? { elements: [...card.elements] } : {}),
            ...(card.bearerUnitStrike !== undefined
              ? { bearerUnitStrike: { ...card.bearerUnitStrike } }
              : {}),
            ...(card.bearerPowerBonus !== undefined
              ? { bearerPowerBonus: card.bearerPowerBonus }
              : {}),
            ...(card.cannotBeCarried === true ? { cannotBeCarried: true as const } : {}),
            ...(card.surfacedSacrificeToDraw !== undefined
              ? { surfacedSacrificeToDraw: card.surfacedSacrificeToDraw } : {}),
            ...(card.castEntry !== undefined ? { castEntry: { ...card.castEntry } } : {}),
            ...(card.atEndOfControllerTurnUntapNearbyAllies === true
              ? { atEndOfControllerTurnUntapNearbyAllies: true as const }
              : card.atEndOfEachTurnSiteControllerLosesLife !== undefined
                ? {
                  atEndOfEachTurnSiteControllerLosesLife:
                    card.atEndOfEachTurnSiteControllerLosesLife,
                }
                : card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn !== undefined
                  ? {
                    atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn:
                      card.atStartOfSiteControllerTurnLoseLifeAndGainManaThisTurn,
                  }
                  : returnToOwnerHandAfterEachTurn(card) === true
                    ? { returnToOwnerHandAfterEachTurn: true as const }
                  : card.bearerControllerChoosesExtraRandomOutcome === true
                    ? { bearerControllerChoosesExtraRandomOutcome: true as const }
                    : card.grantsBearerPower === 2
                      ? { grantsBearerPower: 2 as const }
                      : card.grantsBearerLethal === true
                        ? { grantsBearerLethal: true as const }
                        : card.sacrificeToCastOrdinaryFromCollection === true
                          ? { sacrificeToCastOrdinaryFromCollection: true as const }
                        : card.sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves
                          === true
                          ? {
                            sacrificeThisToGainControlOfTargetEnemyMinionHereUntilBearerLeaves:
                              true as const,
                          }
                        : card.nearbyMinionsMustAttackIfAble === true
                          ? {
                            nearbyMinionsMustAttackIfAble: true as const,
                            ...(card.nearbyStrikesAgainstUnitsDealDoubleDamage === true
                              ? { nearbyStrikesAgainstUnitsDealDoubleDamage: true as const }
                              : {}),
                          }
                          : card.nearbyStrikesAgainstUnitsDealDoubleDamage === true
                            ? { nearbyStrikesAgainstUnitsDealDoubleDamage: true as const }
                            : card.tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps === 3
                              ? {
                                tapBearerAndAnotherAllyHereToDamageTargetWithinTwoSteps: 3 as const,
                              }
                              : card
                                .tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps
                                  === true
                                ? {
                                  tapBearerAndAnotherAllyHereAndDiscardCardToDamageEachUnitAtLocationWithinThreeSteps:
                                    true as const,
                                }
                                  : card.tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath === 4
                                    ? {
                                      tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath:
                                        4 as const,
                                    }
                                  : card.bearerPowerBonus !== undefined
                                    ? { bearerPowerBonus: card.bearerPowerBonus }
                                  : card.bearerUnitStrike !== undefined
                                    ? { bearerUnitStrike: { ...card.bearerUnitStrike } }
                                    : {}),
            ...(card.bearerSpellcasterElements !== undefined
              ? { bearerSpellcasterElements: [...card.bearerSpellcasterElements] } : {}),
            manaCost: card.manaCost,
            ...(card.rarity !== undefined ? { rarity: card.rarity } : {}),
            ...(card.subtypes !== undefined ? { subtypes: [...card.subtypes] } : {}),
            thresholds: { ...card.thresholds },
            ...(card.token === true ? { token: true as const } : {}),
          } as GameCardDefinition
          : card.cardType === 'site'
          ? {
            ...(card.activatedProgram !== undefined
              ? { activatedProgram: structuredClone(card.activatedProgram) }
              : {}),
            ...(card.trap === true ? { trap: true as const } : {}),
            ...(card.atStartOfControllerTurnProgram !== undefined
              ? { atStartOfControllerTurnProgram: cloneEffectProgram(card.atStartOfControllerTurnProgram) }
              : {}),
            ...(card.atEndOfControllerTurnProgram !== undefined
              ? { atEndOfControllerTurnProgram: cloneEffectProgram(card.atEndOfControllerTurnProgram) }
              : {}),
            ...(card.airborneMinionsAtopMoveFreelyAway === true
              ? { airborneMinionsAtopMoveFreelyAway: true as const }
              : {}),
            ...(card.blocksGroundMinionEntryWhileMinionAtop === true
              ? { blocksGroundMinionEntryWhileMinionAtop: true as const }
              : {}),
            cardType: 'site' as const,
          ...(card.staticProgram !== undefined
            ? { staticProgram: cloneEffectProgram(card.staticProgram) } : {}),
            ...('lentProgram' in card && card.lentProgram !== undefined
              ? { lentProgram: { ...structuredClone(card.lentProgram), program: cloneEffectProgram(card.lentProgram.program) } }
              : {}),
            ...(card.whenProgram !== undefined
              ? { whenProgram: { program: cloneEffectProgram(card.whenProgram.program), when: structuredClone(card.whenProgram.when) } }
              : {}),
            ...(card.subtypes !== undefined ? { subtypes: [...card.subtypes] } : {}),
            ...(card.connectsBurrowedAllies === true ? { connectsBurrowedAllies: true } : {}),
            elements: [...card.elements],
            ...(card.siteAffinity !== undefined ? { siteAffinity: { ...card.siteAffinity } } : {}),
            ...(card.flyToNearbyVoidOncePerTurnAtAirThreshold === 3
              ? { flyToNearbyVoidOncePerTurnAtAirThreshold: 3 as const }
              : {}),
            ...(card.genesisDiscardTopSpells === 2 ? { genesisDiscardTopSpells: 2 as const } : {}),
            ...(card.cannotBeMovedDestroyedOrModified === true
              ? { cannotBeMovedDestroyedOrModified: true as const }
              : {}),
            ...(card.genesisDrawSpellPerAdjacentSameCard === true
              ? { genesisDrawSpellPerAdjacentSameCard: true }
              : {}),
            ...(card.genesisCastMinionsUpToPowerTwoToAnySiteThisTurn === true
              ? { genesisCastMinionsUpToPowerTwoToAnySiteThisTurn: true }
              : {}),
            ...(card.genesisEnemiesLoseStealth === true
              ? { genesisEnemiesLoseStealth: true as const }
              : {}),
            ...(card.genesisGainMana ? { genesisGainMana: card.genesisGainMana } : {}),
            ...(card.genesisGainManaIfOnlyControlledCopy === 1
              ? { genesisGainManaIfOnlyControlledCopy: 1 as const }
              : {}),
            ...(card.genesisGainManaPerSite
              ? { genesisGainManaPerSite: { ...card.genesisGainManaPerSite } }
              : {}),
            ...(card.genesisHealNearbyAvatars === 3
              ? { genesisHealNearbyAvatars: 3 as const }
              : {}),
            ...(card.genesisImmobilizeNearbyUntilNextTurn === true
              ? { genesisImmobilizeNearbyUntilNextTurn: true as const }
              : {}),
            ...(card.genesisMayBottomNextSpell === true
              ? { genesisMayBottomNextSpell: true as const }
              : {}),
            ...(card.genesisPayOneManaToSummonToken
              ? { genesisPayOneManaToSummonToken: card.genesisPayOneManaToSummonToken }
              : {}),
            ...(card.genesisProgram !== undefined
              ? { genesisProgram: cloneEffectProgram(card.genesisProgram) }
              : {}),
            ...(card.genesisReorderNextSpells === 3
              ? { genesisReorderNextSpells: 3 as const }
              : {}),
            ...(card.isRiver === true ? { isRiver: true as const } : {}),
            ...(card.isTower === true ? { isTower: true as const } : {}),
            ...(card.ordinary === true ? { ordinary: true as const } : {}),
            ...(card.disabledHereUntilLeaving === true ? { disabledHereUntilLeaving: true as const } : {}),
            ...(card.minionsHereGainVoidwalkUntilLeavingVoid === true
              ? { minionsHereGainVoidwalkUntilLeavingVoid: true as const }
              : {}),
            ...(card.ordinaryMinionManaDiscount === 1
              ? { ordinaryMinionManaDiscount: 1 as const }
              : {}),
            ...(card.preventsUnitsWithPowerAtLeastFromEntering !== undefined
              ? {
                preventsUnitsWithPowerAtLeastFromEntering:
                  card.preventsUnitsWithPowerAtLeastFromEntering,
                }
              : {}),
            ...(card.evensAffinity !== undefined ? { evensAffinity: [...card.evensAffinity] as const } : {}),
            ...(card.rangedUnitsHereRangeBonus === 1
              ? { rangedUnitsHereRangeBonus: 1 as const }
              : {}),
            ...(card.ward === true ? { ward: true as const } : {}),
            ...(card.sacrificeToDestroyNearbySite === true
              ? { sacrificeToDestroyNearbySite: true as const }
              : {}),
            ...(card.playProgram !== undefined
              ? { playProgram: structuredClone(card.playProgram) }
              : {}),
            ...(card.siteEntryEffect === 'grantStealthToEnteringMinion'
              ? { siteEntryEffect: card.siteEntryEffect }
              : {}),
            ...(card.siteEntryUsage === 'firstEntry'
              ? { siteEntryUsage: card.siteEntryUsage }
              : {}),
            ...(card.rarity !== undefined ? { rarity: card.rarity } : {}),
            ...(card.uniqueOrLegendary === true
              ? { uniqueOrLegendary: true as const }
              : {}),
          }
          : card.cardType === 'aura'
            ? {
              ...('atEntersPlaceProgram' in card && card.atEntersPlaceProgram !== undefined
                ? { atEntersPlaceProgram: AURA_ENTERS_PLACE }
                : 'lentProgram' in card && card.lentProgram !== undefined
                ? {
                  lentProgram: { ...structuredClone(card.lentProgram), program: cloneEffectProgram(card.lentProgram.program) },
                  ...('staticProgram' in card && card.staticProgram !== undefined
                    ? { staticProgram: cloneEffectProgram(card.staticProgram) } : {}),
                }
                : 'staticProgram' in card && card.staticProgram !== undefined
                ? { staticProgram: cloneEffectProgram(card.staticProgram) }
                : 'shelterAffectedSitesUntilControllerTurn' in card
                  && card.shelterAffectedSitesUntilControllerTurn !== undefined
                ? { shelterAffectedSitesUntilControllerTurn: true as const }
                : 'atEndOfEachTurnScorchThenMoveWest' in card && card.atEndOfEachTurnScorchThenMoveWest !== undefined
                ? { atEndOfEachTurnScorchThenMoveWest: [...card.atEndOfEachTurnScorchThenMoveWest] as const }
                : 'atStartOfControllerTurnErupt' in card && card.atStartOfControllerTurnErupt !== undefined
                ? { atStartOfControllerTurnErupt: [...card.atStartOfControllerTurnErupt] as const }
                : card.atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf === true
                ? {
                  atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf: true as const,
                }
                : card.atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep === 3
                  ? {
                    atEndOfControllerTurnDamageRandomUnitAtAffectedSitesThenMayMoveOneStep:
                      3 as const,
                  }
                  : card.atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent === 3
                    ? {
                      atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent: 3 as const,
                    }
                  : card.affectedSitesAreFlooded === true
                    ? { affectedSitesAreFlooded: true as const }
                    : card.affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold === true
                      ? {
                        affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold: true as const,
                      }
                    : card.affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities
                      === true
                      ? {
                        affectedNonOrdinarySitesAreFloodedProvideOnlyWaterAndLoseOtherAbilities:
                          true as const,
                      }
                    : card.disableMinionsAndArtifactsAtopAffectedSites === true
                      ? { disableMinionsAndArtifactsAtopAffectedSites: true as const }
                    : card.silenceMinionsAtAffectedSites === true
                      ? { silenceMinionsAtAffectedSites: true as const }
                    : card.silenceAffectedSitesAndArtifactsThere === true
                      ? { silenceAffectedSitesAndArtifactsThere: true as const }
                    : {
                      immobilizeAndGroundMinionsAtAffectedSitesForThreeControllerTurns:
                        true as const,
                    }),
              cardType: 'aura' as const,
              ...(card.ordinary === true ? { ordinary: true as const } : {}),
              ...(card.rarity !== undefined ? { rarity: card.rarity } : {}),
              ...(card.elements !== undefined ? { elements: [...card.elements] } : {}),
              manaCost: card.manaCost,
              thresholds: { ...card.thresholds },
            }
          : card.cardType === 'magic'
            ? {
              cardType: 'magic' as const,
              ...(card.ordinary === true ? { ordinary: true as const } : {}),
              ...(card.rarity !== undefined ? { rarity: card.rarity } : {}),
              ...(card.elements !== undefined ? { elements: [...card.elements] } : {}),
              ...(card.effectProgram !== undefined
                ? { effectProgram: cloneEffectProgram(card.effectProgram) }
                : card.burrowAllMinionsAndArtifactsAtTargetLandSite === true
                ? { burrowAllMinionsAndArtifactsAtTargetLandSite: true as const }
                : card.discardSiteAsAdditionalCost === true
                  ? {
                    damageUnitsAboveAndBelowTargetSiteByManhattanDistance:
                      [...card.damageUnitsAboveAndBelowTargetSiteByManhattanDistance!] as [number, number, number, number, number],
                    destroyTargetSite: true as const,
                    discardSiteAsAdditionalCost: true as const,
                  }
                : card.destroyTargetSite === true
                  ? { destroyTargetSite: true as const }
                : card.destroyArtifactsAndAurasAtLocationWithinTwoSteps === true
                  ? { destroyArtifactsAndAurasAtLocationWithinTwoSteps: true as const }
                : card.destroyMinionsAtWaterSiteWithinTwoSteps === true
                  ? { destroyMinionsAtWaterSiteWithinTwoSteps: true as const }
                : card.destroyOwnArtifactAtLocationForAreaDamage === 3
                  ? { destroyOwnArtifactAtLocationForAreaDamage: 3 as const }
                : card.destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps === true
                  ? { destroyUndeadMinionsAndArtifactsAtLocationWithinTwoSteps: true as const }
                : card.destroyTargetArtifact === true
                  ? { destroyTargetArtifact: true as const }
                : card.destroyTargetAura === true
                  ? { destroyTargetAura: true as const }
                : card.burrowTargetAdjacentMinion === true
                  ? { burrowTargetAdjacentMinion: true as const }
                : card.burrowTargetMinionOrArtifact === true
                  ? { burrowTargetMinionOrArtifact: true as const }
                : card.allyStrikesEachEnemyAtItsLocation === true
                  ? { allyStrikesEachEnemyAtItsLocation: true as const }
                : card.allySubmergesTargetNearbyMinion === true
                  ? { allySubmergesTargetNearbyMinion: true as const }
                : card.allyTakesUpToTwoSteps === true
                  ? { allyTakesUpToTwoSteps: true as const }
                : card.submergeTargetMinion === true
                  ? { submergeTargetMinion: true as const }
                : card.damageChainNearbyUnits === true
                  ? { damageChainNearbyUnits: true as const }
                : card.damageEachAbovegroundMinion === 1
                  ? { damageEachAbovegroundMinion: 1 as const }
                : card.damageEachUnitAtLocationWithinTwoSteps !== undefined
                  ? { damageEachUnitAtLocationWithinTwoSteps: card.damageEachUnitAtLocationWithinTwoSteps }
                : card.damageRandomUnitAtLocation !== undefined
                  ? { damageRandomUnitAtLocation: card.damageRandomUnitAtLocation }
                : card.damageTargetUnit !== undefined
                  ? { damageTargetUnit: card.damageTargetUnit }
                  : card.disableTargetMinionWithinTwoStepsUntilDamaged === true
                    ? { disableTargetMinionWithinTwoStepsUntilDamaged: true as const }
                  : card.disableTargetNearbyMinionUntilNextTurn === true
                    ? { disableTargetNearbyMinionUntilNextTurn: true as const }
                  : card.fightAllyWithAdjacentEnemy === true
                    ? { fightAllyWithAdjacentEnemy: true as const }
                  : card.gainControlOfTargetEnemyMinionThisTurn === true
                    ? { gainControlOfTargetEnemyMinionThisTurn: true as const }
                  : card.gainControlOfTargetEnemyMinionUntilStealthLost === true
                    ? { gainControlOfTargetEnemyMinionUntilStealthLost: true as const }
                  : card.gainControlOfTargetNearbyMinion === true
                    ? { gainControlOfTargetNearbyMinion: true as const }
                  : card.grantAirborneToAllyThisTurn === true
                    ? { grantAirborneToAllyThisTurn: true as const }
                  : card.grantAirborneToAllyThisTurnThenDrawSpell === true
                    ? { grantAirborneToAllyThisTurnThenDrawSpell: true as const }
                  : card.grantChargeToAllyThisTurn === true
                    ? { grantChargeToAllyThisTurn: true as const }
                  : card.grantDoubleDamageToAllyNextStrikeThisTurn === true
                    ? { grantDoubleDamageToAllyNextStrikeThisTurn: true as const }
                  : card.grantFirstStrikeToAllyThisTurn === true
                    ? { grantFirstStrikeToAllyThisTurn: true as const }
                  : card.grantLethalToAllyThisTurn === true
                    ? { grantLethalToAllyThisTurn: true as const }
                  : card.grantLethalToAllyThisTurnThenDrawSpell === true
                    ? { grantLethalToAllyThisTurnThenDrawSpell: true as const }
                  : card.grantMovementOneToAllyThisTurnThenDrawSpell === true
                    ? { grantMovementOneToAllyThisTurnThenDrawSpell: true as const }
                  : card.grantRangedToAllyThisTurn === true
                    ? { grantRangedToAllyThisTurn: true as const }
                  : card.grantStealthToAlliedMinionsThenDrawSpell === true
                    ? { grantStealthToAlliedMinionsThenDrawSpell: true as const }
                  : card.grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell === true
                    ? { grantStealthToAlliedMinionOccupyingEnemySiteThenDrawSpell: true as const }
                  : card.grantPowerToAllyThisTurn === 2
                    ? { grantPowerToAllyThisTurn: 2 as const }
                  : card.grantPowerTwoToAllyThisTurnThenDrawSpell === true
                    ? { grantPowerTwoToAllyThisTurnThenDrawSpell: true as const }
                  : card.banishDemonAndUndeadMinionsAtLocationWithinTwoSteps === true
                    ? { banishDemonAndUndeadMinionsAtLocationWithinTwoSteps: true as const }
                  : card.killMortalMinionsAtLocationWithinTwoSteps === true
                    ? { killMortalMinionsAtLocationWithinTwoSteps: true as const }
                  : card.killTargetMinion === true
                    ? { killTargetMinion: true as const }
                  : card.killTargetWoundedMinion === true
                    ? { killTargetWoundedMinion: true as const }
                  : card.leapAttackAlly === true
                    ? { leapAttackAlly: true as const }
                  : card.lureEnemyMinionOneStepCloser === true
                    ? { lureEnemyMinionOneStepCloser: true as const }
                  : card.healController !== undefined
                    ? { healController: card.healController }
                  : card.healTargetMinion !== undefined
                    ? { healTargetMinion: card.healTargetMinion }
                  : card.drawSites !== undefined
                    ? { drawSites: card.drawSites }
                  : card.drawSiteThenMayPlayLandSite === true
                    ? { drawSiteThenMayPlayLandSite: true as const }
                  : card.drawSiteThenMayPlayWaterSite === true
                    ? { drawSiteThenMayPlayWaterSite: true as const }
                  : card.drawSpells !== undefined
                    ? { drawSpells: card.drawSpells }
                  : card.millSites !== undefined
                    ? { millSites: card.millSites }
                  : card.millSpells !== undefined
                    ? { millSpells: card.millSpells }
                  : card.targetPlayerDrawsSites !== undefined
                    ? { targetPlayerDrawsSites: card.targetPlayerDrawsSites }
                  : card.targetPlayerDrawsSpells !== undefined
                    ? { targetPlayerDrawsSpells: card.targetPlayerDrawsSpells }
                    : card.returnTargetMinionToOwnerHand === true
                      ? { returnTargetMinionToOwnerHand: true as const }
                    : card.returnTargetArtifactToOwnerHand === true
                      ? { returnTargetArtifactToOwnerHand: true as const }
                    : card.returnTargetAuraToOwnerHand === true
                      ? { returnTargetAuraToOwnerHand: true as const }
                    : card.returnTargetSiteToOwnerHand === true
                      ? { returnTargetSiteToOwnerHand: true as const }
                    : card.returnTargetSiteFromOwnCemetery === true
                      ? { returnTargetSiteFromOwnCemetery: true as const }
                    : card.returnMinionFromOwnCemetery === true
                      ? { returnMinionFromOwnCemetery: true as const }
                    : card.returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell === true
                      ? { returnUpToThreeCemeteryCardsToDeckBottomThenDrawSpell: true as const }
                    : card.returnTargetArtifactFromOwnCemetery === true
                      ? { returnTargetArtifactFromOwnCemetery: true as const }
                    : card.returnTargetAuraFromOwnCemetery === true
                      ? { returnTargetAuraFromOwnCemetery: true as const }
                    : card.returnTargetMagicFromOwnCemetery === true
                      ? { returnTargetMagicFromOwnCemetery: true as const }
                      : card.summonRandomMinionFromAnyCemetery === true
                        ? { summonRandomMinionFromAnyCemetery: true as const }
                        : card.summonTokenToAlliedMinionThenDrawSpell !== undefined
                        ? {
                          summonTokenToAlliedMinionThenDrawSpell:
                            card.summonTokenToAlliedMinionThenDrawSpell,
                        }
                        : card.summonTokenToEachControlledSiteBorderingEnemySite !== undefined
                        ? {
                          summonTokenToEachControlledSiteBorderingEnemySite:
                            card.summonTokenToEachControlledSiteBorderingEnemySite,
                        }
                        : card.targetPlayerDiscardsCards !== undefined
                          ? { targetPlayerDiscardsCards: card.targetPlayerDiscardsCards }
                        : card.targetPlayerGainsLife !== undefined
                          ? { targetPlayerGainsLife: card.targetPlayerGainsLife }
                        : card.targetPlayerLosesLife !== undefined
                          ? { targetPlayerLosesLife: card.targetPlayerLosesLife }
                        : card.grantStealthToTargetMinion === true
                          ? { grantStealthToTargetMinion: true as const }
                        : card.grantWardToTargetMinion === true
                          ? { grantWardToTargetMinion: true as const }
                        : card.wardEachAlliedMinionAtTargetWaterSite === true
                          ? { wardEachAlliedMinionAtTargetWaterSite: true as const }
                        : card.wardNearbyMinionOrSite === true
                          ? { wardNearbyMinionOrSite: true as const }
                        : card.silenceAndTapNearbyMinionThenMayDrawSpell === true
                          ? { silenceAndTapNearbyMinionThenMayDrawSpell: true as const }
                        : card.tapTargetMinion === true
                          ? { tapTargetMinion: true as const }
                        : card.untapTargetMinion === true
                          ? { untapTargetMinion: true as const }
                        : card.teleportTargetMinionArtifactOrAuraOneDiagonal === true
                          ? { teleportTargetMinionArtifactOrAuraOneDiagonal: true as const }
                        : card.teleportNearbyAllyThenDrawCard === true
                          ? { teleportNearbyAllyThenDrawCard: true as const }
                          : { teleportAllyToTargetSite: true as const }),
              manaCost: card.manaCost,
              ...(card.targetNearby === true ? { targetNearby: true } : {}),
              thresholds: { ...card.thresholds },
              ...(card.untapTargetMinionAfterDamage === true
                ? { untapTargetMinionAfterDamage: true as const }
                : {}),
              ...(card.discardCardAsAdditionalCost === true
                ? { discardCardAsAdditionalCost: true as const }
                : {}),
              ...(card.castFromCemeteryThenBanished === true ? { castFromCemeteryThenBanished: true as const } : {}),
              ...(card.alsoCastBy !== undefined ? { alsoCastBy: [...card.alsoCastBy] } : {}),
              ...(card.payLifeAsAdditionalCost !== undefined
                ? { payLifeAsAdditionalCost: card.payLifeAsAdditionalCost }
                : {}),
            }
          : {
            ...(card.airborne === true ? { airborne: true } : {}),
            ...(card.atStartOfControllerTurnControllerGainsLife !== undefined
              ? {
                atStartOfControllerTurnControllerGainsLife:
                  card.atStartOfControllerTurnControllerGainsLife,
              }
              : {}),
            ...(card.atStartOfControllerTurnControllerGainsMana !== undefined
              ? {
                atStartOfControllerTurnControllerGainsMana:
                  card.atStartOfControllerTurnControllerGainsMana,
              }
              : {}),
            ...(card.atStartOfControllerTurnControllerLosesLife !== undefined
              ? {
                atStartOfControllerTurnControllerLosesLife:
                  card.atStartOfControllerTurnControllerLosesLife,
              }
              : {}),
            ...(card.atEndOfControllerTurnDamageEachOtherUnitHere !== undefined
              ? {
                atEndOfControllerTurnDamageEachOtherUnitHere:
                  card.atEndOfControllerTurnDamageEachOtherUnitHere,
              }
              : {}),
            ...(card.atEndOfControllerTurnControllerGainsLife !== undefined
              ? {
                atEndOfControllerTurnControllerGainsLife:
                  card.atEndOfControllerTurnControllerGainsLife,
              }
              : {}),
            ...(card.atEndOfControllerTurnControllerLosesLife !== undefined
              ? {
                atEndOfControllerTurnControllerLosesLife:
                  card.atEndOfControllerTurnControllerLosesLife,
              }
              : {}),
            ...(card.atStartOfControllerTurnDamageEachOtherUnitHere !== undefined
              ? {
                atStartOfControllerTurnDamageEachOtherUnitHere:
                  card.atStartOfControllerTurnDamageEachOtherUnitHere,
              }
              : {}),
            ...(card.atStartOfControllerTurnDrawSites !== undefined
              ? { atStartOfControllerTurnDrawSites: card.atStartOfControllerTurnDrawSites }
              : {}),
            ...(card.atStartOfControllerTurnDrawSpells !== undefined
              ? { atStartOfControllerTurnDrawSpells: card.atStartOfControllerTurnDrawSpells }
              : {}),
            ...(card.atStartOfControllerTurnMillSites !== undefined
              ? { atStartOfControllerTurnMillSites: card.atStartOfControllerTurnMillSites }
              : {}),
            ...(card.atStartOfControllerTurnMillSpells !== undefined
              ? { atStartOfControllerTurnMillSpells: card.atStartOfControllerTurnMillSpells }
              : {}),
            ...(card.atStartOfControllerTurnLureNearbyEnemyMinion === true
              ? { atStartOfControllerTurnLureNearbyEnemyMinion: true as const }
              : {}),
            ...(card.atStartOfControllerTurnTeleportToRandomSiteOrVoid === true
              ? { atStartOfControllerTurnTeleportToRandomSiteOrVoid: true as const }
              : {}),
            attack: card.attack,
            ...(card.burrowing === true ? { burrowing: true } : {}),
            cardType: 'minion' as const,
            ...(card.disabledUnlessAdjacentAlliedSpellcaster === true ? { disabledUnlessAdjacentAlliedSpellcaster: true as const } : {}),
            ...(card.activatedProgram !== undefined
              ? { activatedProgram: cloneEffectProgram(card.activatedProgram) }
              : {}),
            ...(card.atEndOfControllerTurnProgram !== undefined
              ? { atEndOfControllerTurnProgram: cloneEffectProgram(card.atEndOfControllerTurnProgram) }
              : {}),
            ...(card.afterSurvivingDamageProgram !== undefined
              ? { afterSurvivingDamageProgram: cloneEffectProgram(card.afterSurvivingDamageProgram) }
              : {}),
            ...(card.atEntersPlaceProgram?.who === 'enemy' ? { atEntersPlaceProgram: AMBUSH } : {}),
            ...(card.atEntersPlaceProgram?.who === 'self'
              ? {
                atEntersPlaceProgram: {
                  limit: card.atEntersPlaceProgram.limit,
                  place: card.atEntersPlaceProgram.place,
                  program: cloneEffectProgram(card.atEntersPlaceProgram.program),
                  who: card.atEntersPlaceProgram.who,
                },
              }
              : {}),
            ...(card.atStartOfControllerTurnProgram !== undefined
              ? { atStartOfControllerTurnProgram: cloneEffectProgram(card.atStartOfControllerTurnProgram) }
              : {}),
            ...(card.deathriteProgram !== undefined
              ? { deathriteProgram: cloneEffectProgram(card.deathriteProgram) }
              : {}),
            ...(card.genesisProgram !== undefined
              ? { genesisProgram: cloneEffectProgram(card.genesisProgram) }
              : {}),
            ...(card.staticProgram !== undefined
              ? { staticProgram: cloneEffectProgram(card.staticProgram) }
              : {}),
            ...('lentProgram' in card && card.lentProgram !== undefined
              ? { lentProgram: { ...structuredClone(card.lentProgram), program: cloneEffectProgram(card.lentProgram.program) } }
              : {}),
            ...(card.whenProgram !== undefined
              ? { whenProgram: { program: cloneEffectProgram(card.whenProgram.program), when: structuredClone(card.whenProgram.when) } }
              : {}),
            ...(card.cannotAttackSites === true ? { cannotAttackSites: true } : {}),
            ...(card.charge === true ? { charge: true } : {}),
            ...(card.mustAttackAUnitIfAble === true ? { mustAttackAUnitIfAble: true as const } : {}),
            ...(card.enemiesMustAttackThisIfAble === true
              ? { enemiesMustAttackThisIfAble: true as const }
              : {}),
            ...(card.cannotDefend === true ? { cannotDefend: true } : {}),
            ...(card.cannotDefendOrIntercept === true ? { cannotDefendOrIntercept: true } : {}),
            ...(card.connectsTopBottom === true ? { connectsTopBottom: true } : {}),
            ...(card.connectsSides === true ? { connectsSides: true } : {}),
            ...(card.projectilesConnectTopBottom === true ? { projectilesConnectTopBottom: true as const } : {}),
            ...(card.untapsAtFirstDamageEachTurn === true ? { untapsAtFirstDamageEachTurn: true as const } : {}),
            ...(card.isBear === true ? { isBear: true as const } : {}),
            ...(card.picksUpCarriedArtifactsCosting !== undefined
              ? { picksUpCarriedArtifactsCosting: card.picksUpCarriedArtifactsCosting } : {}),
            ...(card.mayCarry !== undefined ? { mayCarry: { ...card.mayCarry } } : {}),
            ...(card.castFromCemetery === true ? { castFromCemetery: true as const } : {}),
            ...(card.castPlace !== undefined ? { castPlace: card.castPlace } : {}),
            ...(card.nameWords !== undefined ? { nameWords: [...card.nameWords] } : {}),
            ...(card.alsoArtifact === true ? { alsoArtifact: true as const } : {}),
            ...(card.occupiesOuterSquares === true ? { occupiesOuterSquares: true as const } : {}),
            ...(card.cannotBeDisabled === true ? { cannotBeDisabled: true as const } : {}),
            ...(card.cannotBeImmobilized === true ? { cannotBeImmobilized: true as const } : {}),
            ...(card.disablesRestingMinionsHereAndAhead === true ? { disablesRestingMinionsHereAndAhead: true as const } : {}),
            ...(card.excessAttackDamageHitsSite === true ? { excessAttackDamageHitsSite: true as const } : {}),
            ...(card.collectionMark === true ? { collectionMark: true as const } : {}),
            ...(card.sealsRealmEdges === true ? { sealsRealmEdges: true as const } : {}),
            ...(card.turnsFromHand !== undefined ? { turnsFromHand: {
              subtypes: [...card.turnsFromHand.subtypes], thresholds: { ...card.turnsFromHand.thresholds },
            } } : {}),
            ...(card.nearbyAlliesUnaffectedBySites === true ? { nearbyAlliesUnaffectedBySites: true as const } : {}),
            ...(card.cannotBeForciblyMoved === true ? { cannotBeForciblyMoved: true as const } : {}),
            ...(card.atLeavesSiteDamageEachUnitThere
              ? { atLeavesSiteDamageEachUnitThere: card.atLeavesSiteDamageEachUnitThere }
              : {}),
            ...(card.deathriteDamageEachUnitHere
              ? { deathriteDamageEachUnitHere: card.deathriteDamageEachUnitHere }
              : {}),
            ...(card.deathriteDrawSite === true ? { deathriteDrawSite: true } : {}),
            ...(card.deathriteDrawSpells === true ? { deathriteDrawSpells: true } : {}),
            ...(card.deathriteHeal ? { deathriteHeal: card.deathriteHeal } : {}),
            ...(card.deathriteMillSites === true ? { deathriteMillSites: true } : {}),
            ...(card.deathriteMillSpells === true ? { deathriteMillSpells: true } : {}),
            ...(card.deathriteLoseLifePerNearbySiteControlled === 1
              ? { deathriteLoseLifePerNearbySiteControlled: 1 as const }
              : {}),
            defense: card.defense,
            ...(card.discardSpellToDamageRandomOtherUnitHere !== undefined
              ? {
                discardSpellToDamageRandomOtherUnitHere:
                  card.discardSpellToDamageRandomOtherUnitHere,
              }
              : {}),
            ...(card.diesAtEndOfControllerTurn === true
              ? { diesAtEndOfControllerTurn: true as const }
              : {}),
            ...(card.elements !== undefined ? { elements: [...card.elements] } : {}),
            ...(card.entersCarrying !== undefined ? { entersCarrying: [...card.entersCarrying] } : {}),
            ...(card.discardRandomCardInsteadOfMana === true
              ? { discardRandomCardInsteadOfMana: true as const }
              : {}),
            ...(card.genesisDamageEachOtherUnitHere === 1
              ? { genesisDamageEachOtherUnitHere: 1 as const }
              : {}),
            ...(card.genesisDisableSelfUntilDamaged === true
              ? { genesisDisableSelfUntilDamaged: true as const }
              : {}),
            ...(card.genesisMayDamageTargetAdjacentUnit === 2
              ? { genesisMayDamageTargetAdjacentUnit: 2 as const }
              : {}),
            ...(card.genesisStrikeEachEnemyHere === true
              ? { genesisStrikeEachEnemyHere: true as const }
              : {}),
            ...(card.genesisUntapAdjacentAllies === true
              ? { genesisUntapAdjacentAllies: true as const }
              : {}),
            ...(card.genesisEachPlayerControlledByPreviousPlayerNextTurn === true
              ? { genesisEachPlayerControlledByPreviousPlayerNextTurn: true as const }
              : {}),
            ...(card.genesisGainControlOfTappedMinionsHereUntilThisLeaves === true
              ? { genesisGainControlOfTappedMinionsHereUntilThisLeaves: true as const }
              : {}),
            ...(card.nearbyAvatarsMayDiscardCardToGainControlOfThis === true
              ? { nearbyAvatarsMayDiscardCardToGainControlOfThis: true as const }
              : {}),
            ...(card.genesisDrawSpells !== undefined
              ? { genesisDrawSpells: card.genesisDrawSpells }
              : {}),
            ...(card.genesisDrawSite === true ? { genesisDrawSite: true } : {}),
            ...(card.genesisHealController === 2 ? { genesisHealController: 2 as const } : {}),
            ...(card.genesisLoseControllerLife === 2 ? { genesisLoseControllerLife: 2 as const } : {}),
            ...(card.gainsPowerRangedAndSpellcasterAtopTower === 2
              ? { gainsPowerRangedAndSpellcasterAtopTower: 2 as const }
              : {}),
            ...(card.gainsStealthAtEndOfTurn === true ? { gainsStealthAtEndOfTurn: true } : {}),
            ...(card.gainsStealthAtEndOfTurnIfNoEnemiesNearby === true
              ? { gainsStealthAtEndOfTurnIfNoEnemiesNearby: true }
              : {}),
            ...(card.immobile === true ? { immobile: true } : {}),
            ...(card.lanceCount !== undefined ? { lanceCount: card.lanceCount } : {}),
            ...(card.landbound === true ? { landbound: true } : {}),
            ...(card.outerbound === true ? { outerbound: true } : {}),
            ...(card.lethal === true ? { lethal: true } : {}),
            ...(card.healsControllerForStrikeDamage === true ? { healsControllerForStrikeDamage: true } : {}),
            manaCost: card.manaCost,
            ...(card.mayRangedStrikeOnceDuringBasicMovement === true
              ? { mayRangedStrikeOnceDuringBasicMovement: true as const }
              : {}),
            ...(card.mayStepAfterRangedStrike === true
              ? { mayStepAfterRangedStrike: true as const }
              : {}),
            ...(card.demon === true ? { demon: true as const } : {}),
            ...(card.mortal === true ? { mortal: true as const } : {}),
            ...(card.undead === true ? { undead: true as const } : {}),
            ...(card.rangedSteps ? { rangedSteps: card.rangedSteps } : {}),
            ...(card.movementBonus ? { movementBonus: card.movementBonus } : {}),
            ...(card.movesOnlyForward === true ? { movesOnlyForward: true } : {}),
            ...(card.movesOnlySideways === true ? { movesOnlySideways: true } : {}),
            ...(card.mustBeCastBurrowed === true ? { mustBeCastBurrowed: true } : {}),
            ...(card.mustBeCastSubmerged === true ? { mustBeCastSubmerged: true } : {}),
            ...(card.mustBeCastToWaterSite === true ? { mustBeCastToWaterSite: true } : {}),
            ...(card.nearbyEnemiesPermanentlyLoseStealth === true
              ? { nearbyEnemiesPermanentlyLoseStealth: true as const }
              : {}),
            ...(card.nearbyDamagePrevention !== undefined
              ? { nearbyDamagePrevention: { ...card.nearbyDamagePrevention } }
              : {}),
            ...(card.ordinary === true ? { ordinary: true as const } : {}),
            ...(card.rarity !== undefined ? { rarity: card.rarity } : {}),
            ...(card.occupiesSquareArea === 2 ? { occupiesSquareArea: 2 as const } : {}),
            ...(card.otherControlledMortalsPowerBonus === 1
              ? { otherControlledMortalsPowerBonus: 1 as const }
              : {}),
            ...(card.otherNearbyAlliesPowerBonus === 1
              ? { otherNearbyAlliesPowerBonus: 1 as const }
              : {}),
            ...(card.preventsDamageFrom !== undefined
              ? { preventsDamageFrom: card.preventsDamageFrom }
              : {}),
            ...(card.preventsDamageFromUnitsWithPowerAtLeast !== undefined
              ? {
                preventsDamageFromUnitsWithPowerAtLeast:
                  card.preventsDamageFromUnitsWithPowerAtLeast,
              }
              : {}),
            ...(card.provides ? { provides: card.provides } : {}),
            ...(card.ranged === true ? { ranged: true } : {}),
            ...(card.sacrificeMinionAtSummoningLocationForManaDiscount === 2
              ? { sacrificeMinionAtSummoningLocationForManaDiscount: 2 as const }
              : {}),
            ...(card.tapToShootProjectileDamage !== undefined
              ? { tapToShootProjectileDamage: card.tapToShootProjectileDamage }
              : {}),
            ...(card.shootsDragProjectile === true ? { shootsDragProjectile: true } : {}),
            ...(card.siteProvidesNoThreshold === true
              ? { siteProvidesNoThreshold: true as const }
              : {}),
            ...(card.subtypes !== undefined ? { subtypes: [...card.subtypes] } : {}),
            ...(card.spellcaster === true ? { spellcaster: true } : {}),
            ...(card.spellcasterElements !== undefined
              ? { spellcasterElements: [...card.spellcasterElements] }
              : {}),
            ...(card.stealth === true ? { stealth: true } : {}),
            ...(card.strikesFirstWhileAttacking === true ? { strikesFirstWhileAttacking: true } : {}),
            ...(card.strikesFirstWhileDefending === true ? { strikesFirstWhileDefending: true } : {}),
            ...(card.submerge === true ? { submerge: true } : {}),
            ...(card.mustBeCastAwayFromAllies === true ? { mustBeCastAwayFromAllies: true } : {}),
            ...(card.cannotBeTargetedByMagic === true ? { cannotBeTargetedByMagic: true } : {}),
            ...(card.summonToAnySite === true ? { summonToAnySite: true } : {}),
            ...(card.mustBeCastToOuterColumn === true ? { mustBeCastToOuterColumn: true } : {}),
            ...(card.tapToDamageEachUnitAtAdjacentLocation === 2
              ? { tapToDamageEachUnitAtAdjacentLocation: 2 as const }
              : {}),
            ...(card.tapForMana ? { tapForMana: card.tapForMana } : {}),
            ...(card.takesLessDamage !== undefined ? { takesLessDamage: card.takesLessDamage } : {}),
            thresholds: { ...card.thresholds },
            ...(card.token === true ? { token: true as const } : {}),
            ...(card.form === true ? { form: true as const } : {}),
            ...(card.doesNotUntapDuringControllersStartPhase === true
              ? { doesNotUntapDuringControllersStartPhase: true as const }
              : {}),
            ...(card.untapsAtEndOfControllerTurn === true
              ? { untapsAtEndOfControllerTurn: true as const }
              : {}),
            ...(card.voidwalk === true ? { voidwalk: true } : {}),
            ...(card.waterbound === true ? { waterbound: true } : {}),
            ...(card.ward === true ? { ward: true } : {}),
          },
    ])),
    decks: {
      north: {
        atlas: [...input.decks.north.atlas],
        avatar: input.decks.north.avatar,
        ...(input.decks.north.collection?.length
          ? { collection: [...input.decks.north.collection] } : {}),
        spellbook: [...input.decks.north.spellbook],
      },
      south: {
        atlas: [...input.decks.south.atlas],
        avatar: input.decks.south.avatar,
        ...(input.decks.south.collection?.length
          ? { collection: [...input.decks.south.collection] } : {}),
        spellbook: [...input.decks.south.spellbook],
      },
    },
    engineVersion: 'sorcery-core-v1' as const,
    firstSeat: input.firstSeat,
    schemaVersion: 1 as const,
    seed: input.seed,
  });
  return deepFreeze({ ...body, manifestId: identityHash(asJson(body)) });
}

export function assertCanonicalGameManifest(manifest: GameManifest): void {
  const rebuilt = createGameManifest({
    authority: manifest.authority,
    cards: manifest.cards,
    decks: manifest.decks,
    firstSeat: manifest.firstSeat,
    seed: manifest.seed,
  });
  if (canonicalJson(asJson(rebuilt)) !== canonicalJson(asJson(manifest))) {
    throw new RangeError('game manifest is not canonical');
  }
}

export function createGameSession(manifest: GameManifest): GameSession {
  assertCanonicalGameManifest(manifest);
  return createRustGameSession(manifest);
}

export function hashGameState(state: GameState): StateHash {
  return identityHash(asJson(state));
}

export function observeGame(state: GameState, viewer: GameSeat): GameObservation {
  return rustObserveGame(state, viewer);
}

export function legalGameActions(state: GameState, seat: GameSeat): readonly GameLegalAction[] {
  return rustLegalGameActions(state, seat);
}

export function stepGame(session: GameSession, request: GameActionRequest): GameStepResult {
  return rustStepGame(session, request);
}

export function replayGame(manifest: GameManifest, actionIds: readonly string[]): GameSession {
  return rustReplayGame(manifest, actionIds);
}

export function verifyGameReplay(expected: GameSession): boolean {
  return rustVerifyGameReplay(expected);
}
