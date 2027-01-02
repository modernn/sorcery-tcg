import { canonicalJson, type JsonValue } from '../../authority/canonical-json.ts';
import { identityHash } from '../../authority/hash.ts';
import type { RustLegalAction, RustSessionClient, RustStateChange } from '../../engine/rust-engine.ts';
import type { Move, Scenario } from './scenario.ts';

type Json = Readonly<Record<string, JsonValue>>;
type Seat = 'north' | 'south';
export type Observation = Readonly<Record<string, JsonValue>>;

const FREE = { air: 0, earth: 0, fire: 0, water: 0 };
/** Some cards ask every site for its rarity. This one is not about being Ordinary, Elite or Unique. */
const BLANK_SITE = { cardType: 'site', rarity: 'exceptional', subtypes: [] };
const PLAIN_AVATAR = { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 };
const PADDING = { attack: 1, cardType: 'minion', defense: 1, elements: [], manaCost: 0, rarity: 'exceptional', subtypes: [], thresholds: FREE };
/** Rubble is made as a game makes it: a site is played there and destroyed. */
const BREAKER = { cardType: 'magic', destroyTargetSite: true, elements: [], manaCost: 0, thresholds: FREE };
const MAX_SETUP_TURNS = 40;
const SPARE_CARDS = 1;
const MAX_CHOICE_DEPTH = 4;
/** Roles that say who acts, not what the player picked. */
const ACTOR_KEYS = new Set([
  'artifactInstanceId', 'auraInstanceId', 'cardInstanceId', 'casterInstanceId', 'minionInstanceId', 'shooterInstanceId',
  'sourceInstanceId', 'sourceSiteInstanceId', 'unitInstanceId',
]);
const PLAY_KINDS = new Set(['begin-chain-magic', 'cast-artifact', 'cast-aura', 'cast-magic', 'play-site', 'summon-minion']);
const ACTIVATE_KIND = /^(?:activate-|shoot-|fly-site$|draw-site$|draw-spell$|replace-rubble)/u;
const DECLINE_KIND = /^(?:decline-|resolve-chain-magic$|close-)/u;
const MAIN_KINDS = new Set(['end-turn']);

export class SetupError extends Error {}
/** Seen before anything was played, so another shuffle costs almost nothing. */
export class OpeningHandError extends SetupError {}

function record(value: JsonValue | undefined): Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Json : {};
}

function list(value: JsonValue | undefined): readonly JsonValue[] {
  return Array.isArray(value) ? value : [];
}

function column(cell: string): number { return cell.charCodeAt(0) - 65; }
function distance(left: string, right: string): number {
  return Math.abs(column(left) - column(right)) + Math.abs(Number(left[1]) - Number(right[1]));
}

/** How many blank sites must provide each element, after north's named sites have given theirs. */
function blankAffinity(scenario: Pick<Scenario, 'affinity' | 'realm'>, cards: Json): Readonly<Record<string, number>> {
  const named = scenario.realm.filter(({ seat }) => seat === 'north').map(({ name }) => record(cards[name]))
    .filter(({ cardType }) => cardType === 'site');
  return Object.fromEntries(Object.entries(scenario.affinity).map(([element, count]) =>
    [element, Math.max(0, (count ?? 0) - named.filter(({ elements }) => list(elements).includes(element)).length)]));
}

/** How many blank sites give an element: as many as are needed, or as many as there is room for. */
function richSites(scenario: Pick<Scenario, 'affinity' | 'mana' | 'realm'>, cards: Json): number {
  const named = scenario.realm.filter(({ name, seat }) => seat === 'north' && record(cards[name]).cardType === 'site').length;
  return Math.max(0, Math.min(scenario.mana - named, Math.max(0, ...Object.values(blankAffinity(scenario, cards)))));
}

/** The draws that a check names, which its decks must still have cards for once the board stands. */
function plannedDraws(when: Scenario['when']): Record<Seat, Record<'zone:atlas' | 'zone:spellbook', number>> {
  const draws = { north: { 'zone:atlas': 0, 'zone:spellbook': 0 }, south: { 'zone:atlas': 0, 'zone:spellbook': 0 } };
  let turn: Seat = 'north';
  for (const { act, picks } of when) {
    if (act === 'end-turn') turn = turn === 'north' ? 'south' : 'north';
    if (act === 'draw') for (const pick of picks) if (pick === 'zone:atlas' || pick === 'zone:spellbook') draws[turn][pick] += 1;
  }
  return draws;
}

export function scenarioManifest(
  scenario: Pick<Scenario, 'affinity' | 'avatars' | 'cards' | 'hand' | 'mana' | 'realm' | 'rubble' | 'subject' | 'top' | 'when'>,
  subject: Json | undefined,
  tokens: Readonly<Record<string, Json>>,
  seed = 1,
): Json {
  const cards: Record<string, JsonValue> = { padding: PADDING, ...tokens };
  // An invented card that lists no elements or subtypes has none. The engine would take that as unknown.
  const unlisted: Readonly<Record<string, Json>> = {
    artifact: { elements: [] }, aura: { elements: [] }, magic: { elements: [] }, minion: { elements: [], subtypes: [] }, site: { subtypes: [] },
  };
  for (const [name, definition] of Object.entries(scenario.cards)) {
    cards[name] = { ...unlisted[String(definition.cardType)], ...definition as Json };
  }
  // A card that is nowhere on the board is in no deck, and the engine takes no unused cards.
  const absent = ![...scenario.realm.map(({ name }) => name), ...scenario.hand, ...scenario.top.atlas, ...scenario.top.spellbook, ...Object.values(scenario.avatars)].includes(scenario.subject);
  if (scenario.subject !== undefined && !absent) {
    if (subject === undefined) throw new SetupError('the card under test has no engine data');
    cards[scenario.subject] = subject;
  }
  // Small decks: everything named is drawn within a few turns, whatever the shuffle.
  const lands = scenario.mana + scenario.rubble.length + 8;
  const isSite = (name: string): boolean => record(cards[name]).cardType === 'site';
  const draws = plannedDraws(scenario.when);
  const planned = Object.values(draws).map((one) => one['zone:atlas'] + one['zone:spellbook']);
  const size = 26 + Math.max(...planned);
  const deck = (seat: Seat): JsonValue => {
    const avatar = scenario.avatars[seat] ?? `${seat}-avatar`;
    if (cards[avatar] === undefined) cards[avatar] = PLAIN_AVATAR;
    const mine = [...scenario.realm.filter((entry) => entry.seat === seat).map(({ name }) => name),
      ...(seat === 'north' ? [...scenario.hand, ...scenario.top.atlas, ...scenario.top.spellbook] : [])];
    const atlas = mine.filter(isSite);
    const spells = mine.filter((name) => !isSite(name));
    if (seat === 'north') {
      for (const at of scenario.rubble) { spells.push(`breaker-${at.toLowerCase()}`); cards[`breaker-${at.toLowerCase()}`] = BREAKER; }
    }
    // A named home site has to be in the opening hand, so that atlas stays small.
    const home = scenario.realm.some((entry) => entry.seat === seat && entry.at === (seat === 'north' ? 'C4' : 'C1') && isSite(entry.name));
    // That side then needs blank sites only where no named one goes, and a few to draw.
    const built = scenario.realm.filter((entry) => entry.seat === seat && isSite(entry.name)).length;
    const dearest = Math.max(3, ...spells.map((name) => Number(record(cards[name]).manaCost ?? 0)));
    const wanted = seat === 'north' ? scenario.mana + scenario.rubble.length : dearest;
    const blanks = home ? Math.max(0, wanted - built) + 6 + draws[seat]['zone:atlas'] : lands + (mine.some(isSite) ? 0 : 8);
    for (let index = 0; index < blanks; index += 1) {
      const name = `${seat}-land-${index}`;
      atlas.push(name);
      cards[name] = { ...BLANK_SITE, elements: [] };
    }
    // A side with a small atlas would run out of cards before the other one is ready.
    while (spells.length < 8 || spells.length + atlas.length < size) spells.push('padding');
    return { atlas: atlas.sort(), avatar, spellbook: spells.sort() };
  };
  // Give the first lands exactly the affinity asked for.
  const north = deck('north');
  const south = deck('south');
  // The engine wants a site's elements in one fixed order.
  const order = ['earth', 'fire', 'water', 'air'];
  const ordered = Object.entries(blankAffinity(scenario, cards)).sort(([a], [b]) => order.indexOf(a) - order.indexOf(b));
  const rich = richSites(scenario, cards);
  for (let index = 0; cards[`north-land-${index}`] !== undefined && index < lands; index += 1) {
    // With fewer blank sites than elements asked for, some of them give more than one of the same.
    const given = ordered.map(([name, count]) => [name, Math.floor((count + rich - 1 - index) / rich)] as const).filter(([, count]) => index < rich && count > 0);
    cards[`north-land-${index}`] = {
      ...BLANK_SITE, elements: given.map(([name]) => name),
      ...(given.some(([, count]) => count > 1) ? { siteAffinity: { ...FREE, ...Object.fromEntries(given) } } : {}),
    };
  }
  // South's own cards need elements as well. Its blank sites have only those, because a water site changes the board.
  const foes = scenario.realm.filter(({ name, seat }) => seat === 'south' && !isSite(name)).map(({ name }) => record(record(cards[name]).thresholds));
  const needed = order.filter((element) => foes.some((threshold) => Number(threshold[element] ?? 0) > 0));
  if (needed.length > 0) {
    for (const name of Object.keys(cards)) if (/^south-land-/u.test(name)) cards[name] = { ...BLANK_SITE, elements: needed };
  }
  const body = {
    authority: { contentHash: identityHash({ fixture: 'card-check-v1' }), mode: 'synthetic', revisionId: 'card-check-v1' },
    cards,
    decks: { north, south },
    engineVersion: 'sorcery-core-v1',
    firstSeat: 'north',
    schemaVersion: 1,
    seed,
  } as JsonValue;
  return { ...record(body), manifestId: identityHash(body) };
}

/** Where the engine keeps a player's observed number, when the name differs. */
const PLAYER_FIELDS: Readonly<Record<string, string>> = {
  'at-deaths-door': 'avatar', 'hand-sites': 'hand', 'hand-spells': 'hand', life: 'avatar',
};

/** Names what the engine reports. It reads state; it never decides what should have happened. */
export class Table {
  readonly client: RustSessionClient;
  readonly scenario: Scenario;
  private readonly names = new Map<string, string>();
  /** How many blank sites give an element, and whether anything asks for one. */
  private rich = 0;
  private needsElements = false;
  /** Whether the card under test does something as it enters. */
  private arrives = false;
  private subjectIsSite = false;
  /** Whether the card under test came in, and was paid for, in the turn that the check starts in. */
  paidLate = false;
  /** Where each site is. The engine asks for a site by its cell. */
  private readonly siteCells = new Map<string, string>();
  /** The last unit that moved. An attack is declared by it, and the engine doesn't say so again. */
  private mover: string | undefined;
  private readonly entities: ReadonlySet<string>;
  private readonly changes: RustStateChange[] = [];
  /** Banished cards leave the engine's state, so its own account of the move is what tells. */
  private readonly banished = new Set<string>();

  constructor(client: RustSessionClient, scenario: Scenario) {
    this.client = client;
    this.scenario = scenario;
    this.entities = new Set([
      ...Object.keys(scenario.cards), ...(scenario.subject === undefined ? [] : [scenario.subject]),
      scenario.avatars.north ?? 'north-avatar', scenario.avatars.south ?? 'south-avatar',
    ]);
  }

  async open(manifest: Json): Promise<void> {
    const subject = record(record(manifest.cards)[this.scenario.subject ?? '']);
    this.subjectIsSite = subject.cardType === 'site';
    this.arrives = subject.cardType === 'minion' && subject.genesisProgram !== undefined;
    this.rich = richSites(this.scenario, record(manifest.cards));
    this.needsElements = Object.values(blankAffinity(this.scenario, record(manifest.cards))).some((count) => count > 0);
    // Nothing seen in an earlier shuffle is about this one.
    for (const known of [this.names, this.siteCells, this.banished]) known.clear();
    this.changes.length = 0;
    this.mover = undefined;
    await this.client.newSession(canonicalJson(manifest));
    this.learn(await this.state());
  }

  async state(): Promise<Json> {
    const state = record(record(await this.client.exportSession() as JsonValue).state);
    for (const [at, site] of Object.entries(record(record(state.realm).sites))) this.siteCells.set(String(record(site).cardId), at);
    return state;
  }

  private learn(value: JsonValue): void {
    if (Array.isArray(value)) { value.forEach((item) => this.learn(item)); return; }
    if (typeof value !== 'object' || value === null) return;
    const row = value as Json;
    if (typeof row.instanceId === 'string' && typeof row.cardId === 'string') this.names.set(row.instanceId, row.cardId);
    Object.values(row).forEach((item) => this.learn(item));
  }

  async actions(): Promise<readonly RustLegalAction[]> {
    const north = await this.client.legalActions('north');
    return north.length > 0 ? north : await this.client.legalActions('south');
  }

  async take(action: RustLegalAction): Promise<void> {
    const step = await this.client.step({ actionId: action.actionId, seat: action.seat, stateVersion: action.stateVersion });
    if (!step.accepted) throw new Error('the engine rejected an action it had issued');
  }

  /** As `take`, keeping the engine's own account of what caused each change. */
  private async takeWatched(action: RustLegalAction): Promise<void> {
    const step = await this.client.stepExplained({ actionId: action.actionId, seat: action.seat, stateVersion: action.stateVersion });
    if (!step.accepted) throw new Error('the engine rejected an action it had issued');
    if (action.descriptor.kind === 'move-and-attack') this.mover = this.actor(action);
    this.changes.push(...step.causes?.changes ?? []);
    this.noteBanished(step.receipt ?? null);
  }

  private noteBanished(value: JsonValue): void {
    if (Array.isArray(value)) { value.forEach((item) => this.noteBanished(item)); return; }
    if (typeof value !== 'object' || value === null) return;
    const row = value as Json;
    if (Object.values(row).some((item) => typeof item === 'string' && /^(?:artifact|aura|minion)-banished$/u.test(item))) {
      const about = (item: JsonValue): void => {
        if (Array.isArray(item)) item.forEach(about);
        else if (typeof item === 'object' && item !== null) {
          const name = this.names.get(String((item as Json).instanceId));
          if (name !== undefined && this.entities.has(name)) this.banished.add(name);
          Object.values(item as Json).forEach(about);
        }
      };
      about(row);
      return;
    }
    Object.values(row).forEach((item) => this.noteBanished(item));
  }

  /** The cards and steps that touched this entity or player since the first move, to help find a fault. */
  causes(path: string): readonly string[] {
    const name = path.slice(0, path.indexOf('.'));
    const seat = (['north', 'south'] as const).find((item) => name === item || name === (this.scenario.avatars[item] ?? `${item}-avatar`));
    const field = path.slice(path.indexOf('.') + 1);
    const found = new Set<string>();
    for (const { path: keys, rule, step } of this.changes) {
      const about = keys.some((key) => this.names.get(key) === name)
        || (seat !== undefined && keys.includes(seat) && (name !== seat ? keys.includes('avatar') : keys.includes(PLAYER_FIELDS[field] ?? field)));
      if (!about) continue;
      if (step) found.add(`${step.cardId}'s ${step.ability}, step ${step.position + 1} (${step.operation})`);
      else if (rule !== undefined) found.add(rule);
      else found.add('the move itself, not a card step');
    }
    return [...found];
  }

  private actor(action: RustLegalAction): string | undefined {
    for (const key of ['cardInstanceId', 'sourceInstanceId', 'sourceSiteInstanceId', 'artifactInstanceId',
      'shooterInstanceId', 'minionInstanceId', 'unitInstanceId', 'auraInstanceId']) {
      const id = action.descriptor[key];
      if (typeof id === 'string') return this.names.get(id);
    }
    const kind = String(action.descriptor.kind);
    if (kind === 'declare-attack') return this.mover;
    if (kind === 'draw-site' || kind === 'draw-spell') return this.scenario.avatars[action.seat] ?? `${action.seat}-avatar`;
    return undefined;
  }

  /** Every entity, cell and region the player commits to by taking this action. */
  private picks(action: RustLegalAction): ReadonlySet<string> {
    const found = new Set<string>();
    // The kind of these actions says which deck is drawn from.
    if (action.descriptor.kind === 'draw-site') found.add('zone:atlas');
    if (action.descriptor.kind === 'draw-spell') found.add('zone:spellbook');
    // A card played below the surface has its square and its layer side by side.
    const { cell, region } = action.descriptor;
    if (typeof cell === 'string' && typeof region === 'string') found.add(`${cell}:${region}`);
    if (action.descriptor.kind === 'choose-ability-draw-split') found.add(`split:${String(action.descriptor.sites)}-${String(action.descriptor.spells)}`);
    const visit = (value: JsonValue, key: string): void => {
      if (Array.isArray(value)) { value.forEach((item) => visit(item, key)); return; }
      if (typeof value === 'object' && value !== null) {
        const row = value as Json;
        if (typeof row.cell === 'string' && typeof row.region === 'string') found.add(`${row.cell}:${row.region}`);
        for (const [name, item] of Object.entries(row)) visit(item, name);
        return;
      }
      if (typeof value !== 'string') return;
      const name = this.names.get(value);
      if (name !== undefined) found.add(name);
      else if (/^[A-E][1-4]$/u.test(value)) found.add(value);
      else if (key === 'zone' || key === 'drawZone') found.add(`zone:${value}`);
      else if (key === 'direction' || key === 'shotDirection') found.add(`direction:${value}`);
      else if (key === 'choice') found.add(`choice:${value}`);
    };
    for (const [key, value] of Object.entries(action.descriptor)) {
      if (key !== 'kind' && key !== 'cardId' && key !== 'path' && key !== 'from' && key !== 'hit' && !ACTOR_KEYS.has(key)) visit(value, key);
    }
    return found;
  }

  private opens(action: RustLegalAction, move: Move): boolean {
    const kind = String(action.descriptor.kind);
    if (move.card !== undefined && this.actor(action) !== move.card) return false;
    switch (move.act) {
      case 'play': return PLAY_KINDS.has(kind) && (move.at === undefined || this.picks(action).has(move.at));
      case 'activate': return ACTIVATE_KIND.test(kind);
      case 'move': return kind === 'move-and-attack' && record(action.descriptor.to).cell === move.at;
      case 'attack': return kind === 'declare-attack';
      case 'choose': return action.descriptor.accept !== false && !PLAY_KINDS.has(kind) && !ACTIVATE_KIND.test(kind) && !MAIN_KINDS.has(kind);
      case 'decline': return DECLINE_KIND.test(kind) || action.descriptor.accept === false
        || (kind === 'choose-ability' && action.descriptor.target === undefined);
      case 'end-turn': return kind === 'end-turn';
      case 'draw': return kind === 'draw';
    }
  }

  private continues(action: RustLegalAction): boolean {
    const kind = String(action.descriptor.kind);
    return !PLAY_KINDS.has(kind) && !ACTIVATE_KIND.test(kind) && !MAIN_KINDS.has(kind)
      && kind !== 'move-and-attack' && kind !== 'mulligan' && kind !== 'draw';
  }

  /** Finds the issued actions that make this move, following the choices the engine asks for. */
  async route(move: Move): Promise<readonly RustLegalAction[] | null> {
    const start = await this.client.checkpoint() as JsonValue;
    const search = async (at: JsonValue, left: readonly string[], depth: number): Promise<RustLegalAction[] | null> => {
      const candidates = (await this.actions())
        .filter((action) => depth === 0 ? this.opens(action, move) : this.continues(action))
        .map((action) => ({ action, picks: this.picks(action) }))
        .filter(({ picks }) => this.onlyAsked(picks, move))
        .map(({ action, picks }) => ({ action, left: left.filter((pick) => !picks.has(pick) && !this.picksSite(action, picks, pick)),
          again: this.repeats(picks, move, left) }))
        .filter((candidate) => depth === 0 || candidate.left.length < left.length || candidate.again)
        .sort((a, b) => a.left.length - b.left.length);
      const done = candidates.find((candidate) => candidate.left.length === 0);
      if (done) return [done.action];
      if (depth >= MAX_CHOICE_DEPTH) return null;
      for (const candidate of candidates) {
        await this.take(candidate.action);
        const rest = await search(await this.client.checkpoint() as JsonValue, candidate.left, depth + 1);
        await this.client.resume(at);
        if (rest) return [candidate.action, ...rest];
      }
      return null;
    };
    try {
      return await search(start, move.picks, 0);
    } finally {
      await this.client.resume(start);
    }
  }

  /** Whether a site is picked by its cell. Entering at a square is no choice of the site there. */
  private picksSite(action: RustLegalAction, picks: ReadonlySet<string>, pick: string): boolean {
    const cell = this.siteCells.get(pick);
    return cell !== undefined && picks.has(cell) && !(action.descriptor.kind === 'summon-minion' && action.descriptor.cell === cell);
  }

  /** The engine sometimes asks twice about one pick, such as who is hit and then whether to hurt it. */
  private repeats(picks: ReadonlySet<string>, move: Move, left: readonly string[]): boolean {
    const units = [...picks].filter((pick) => this.entities.has(pick));
    return units.length > 0 && units.every((pick) => move.picks.includes(pick) && !left.includes(pick));
  }

  /** An action that also picks another named entity is a different move. */
  private onlyAsked(picks: ReadonlySet<string>, move: Move): boolean {
    return [...picks].every((pick) => !this.entities.has(pick) || move.picks.includes(pick));
  }

  async perform(move: Move): Promise<void> {
    const route = await this.route(move);
    if (route === null) throw new Error(`the play is not available: ${JSON.stringify(move)}`);
    // Replaying from the same checkpoint issues identical action IDs.
    for (const action of route) await this.takeWatched(action);
    for (let step = 0; step < MAX_CHOICE_DEPTH; step += 1) {
      const asked = await this.actions();
      if (!asked.every((action) => this.continues(action))) break;
      const again = asked.filter((action) => this.repeats(this.picks(action), move, []));
      if (again.length !== 1) break;
      await this.takeWatched(again[0]!);
    }
    this.learn(await this.state());
  }

  /**
   * After a move the engine asks about an attack even when there is nothing to attack. Declining is then the only action.
   * An ability that finds nobody is also announced, as one action that names nobody. Neither is a choice.
   */
  async settle(next?: Move): Promise<void> {
    for (let step = 0; step < MAX_CHOICE_DEPTH; step += 1) {
      const actions = await this.actions();
      if (actions.length !== 1) return;
      const kind = String(actions[0]!.descriptor.kind);
      if (!/^decline-/u.test(kind)) {
        if (!/^resolve-.*-trigger$/u.test(kind) || this.picks(actions[0]!).size > 0) return;
        // The check may answer it in words of its own.
        if (next && await this.route(next) !== null) return;
      }
      await this.takeWatched(actions[0]!);
    }
  }

  /** Names every pending choice, so an unscripted prompt is reported and never answered silently. */
  async pendingChoice(): Promise<string | null> {
    const actions = await this.actions();
    if (actions.length === 0 || !actions.every((action) => this.continues(action))) return null;
    return [...new Set(actions.map((action) => String(action.descriptor.kind)))].sort().join(', ');
  }

  async observe(): Promise<Observation> {
    const state = await this.state();
    this.learn(state);
    const seen: Record<string, JsonValue> = {};
    const put = (name: string, fields: Json): void => {
      for (const [key, value] of Object.entries(fields)) seen[`${name}.${key}`] = value;
    };
    const others: string[] = [];
    for (const seat of ['north', 'south'] as const) {
      const player = record(record(state.players)[seat]);
      const avatar = record(player.avatar);
      const hand = record(player.hand);
      put(seat, {
        life: avatar.life ?? null, mana: player.mana ?? null,
        atlas: list(player.atlas).length, spellbook: list(player.spellbook).length,
        'hand-sites': list(hand.atlas).length, 'hand-spells': list(hand.spellbook).length,
        cemetery: list(player.cemetery).length, 'at-deaths-door': (avatar.deathDoorTurn ?? null) !== null,
      });
      put(this.scenario.avatars[seat] ?? `${seat}-avatar`, {
        zone: 'realm', at: avatar.location ?? null, region: avatar.region ?? null, tapped: avatar.tapped ?? null,
        ...this.extras(avatar),
      });
      for (const [zone, cards] of [['atlas', player.atlas], ['spellbook', player.spellbook], ['hand', hand.atlas],
        ['hand', hand.spellbook], ['cemetery', player.cemetery]] as const) {
        for (const card of list(cards)) {
          const name = String(record(card).cardId);
          if (this.entities.has(name)) put(name, { zone });
        }
      }
    }
    const realm = record(state.realm);
    // The full state lists floods apart from the sites they are on.
    const flooded = new Set(list(state.siteFloods).map((flood) => record(record(record(flood).site).reference).instanceId));
    for (const [zone, value] of Object.entries(realm)) {
      if (zone === 'sites') {
        for (const [cell, site] of Object.entries(record(value))) {
          const row = record(site);
          const name = row.rubble === true ? 'rubble' : String(row.cardId);
          if (this.entities.has(name)) {
            put(name, { zone: 'realm', at: cell, controller: row.controller ?? null, flooded: flooded.has(row.instanceId ?? null), ...this.extras(row) });
          }
          else if (!/-land-\d+$/u.test(name)) others.push(`${name}@${cell}`);
        }
        continue;
      }
      for (const unit of list(value)) {
        const row = record(unit);
        const name = String(row.cardId);
        // An aura lies on squares, one or several, and has no single location.
        const cells = list(row.cells).map(String).sort();
        const at = row.location ?? row.cell ?? (cells.length > 1 ? cells : cells[0]) ?? null;
        if (!this.entities.has(name)) { others.push(`${name}@${String(at)}/${String(row.controller)}`); continue; }
        put(name, {
          zone: 'realm', at, region: row.region ?? null, controller: row.controller ?? null,
          damage: row.damage ?? 0, tapped: row.tapped ?? false, stealth: row.stealthed ?? false, ward: row.warded ?? false,
          ...this.extras(row),
        });
      }
    }
    for (const name of this.banished) if (seen[`${name}.zone`] === undefined) put(name, { zone: 'banished' });
    seen['realm.tokens'] = others.sort();
    seen['game.turn'] = state.activeSeat ?? null;
    seen['game.result'] = record(state.terminal).status === 'finished' ? record(state.terminal).winner ?? 'draw' : null;
    return seen;
  }

  /** Engine fields without a rules-level name still count as changes. */
  private extras(row: Json): Json {
    const granted = list(row.temporaryModifiers).map((item) => {
      const { amount, kind } = record(item);
      return kind === 'movement' || kind === 'power' ? `${kind} ${String(amount)}` : String(kind);
    }).sort();
    const known = new Set(['card', 'cardId', 'cell', 'cells', 'controller', 'damage', 'deathDoorTurn', 'floods', 'instanceId', 'lastActivatedTurn', 'lastDamagedTurn', 'lastInteractedTurn',
      'life', 'location', 'owner', 'realmEntry', 'region', 'skipsNextUntap', 'source', 'stealthed', 'summoningSickness', 'tapped', 'temporaryModifiers', 'turnCounters', 'visitedCells', 'warded']);
    const named = (value: JsonValue): JsonValue => {
      if (typeof value === 'string') return this.names.get(value) ?? value;
      if (Array.isArray(value)) return value.map(named);
      if (typeof value === 'object' && value !== null) {
        return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, named(item)]));
      }
      return value;
    };
    return {
      ...Object.fromEntries(Object.entries(row).filter(([key]) => !known.has(key)).map(([key, value]) => [key, named(value)])),
      ...(granted.length > 0 ? { granted } : {}),
      ...(row.skipsNextUntap === true ? { 'skips-next-untap': true } : {}),
    };
  }

  /** Reaches the starting board through legal play only, then waits a full round so everything is ready. */
  async setUp(): Promise<void> {
    const { realm, hand, mana, subject, top, when } = this.scenario;
    // A card tested at the end of the turn comes in last. Waiting a round would set it off during setup.
    // A site can't wait: the rest of the board is built on it.
    const last = !this.subjectIsSite && when[0]?.act === 'end-turn' && realm.some(({ name, seat }) => name === subject && seat === 'north')
      ? subject : undefined;
    this.paidLate = last !== undefined;
    const richTotal = this.rich;
    if (this.needsElements && richTotal === 0) throw new SetupError('the board needs a site with an element, but has room for 0');
    const waiting = new Map(realm.map((entry) => [entry.name, entry]));
    let turns = 0;
    let busy = true;
    let unhurt: string | undefined;
    const opening = await this.state();
    const homeless = new Set<string>();
    for (const [seat, home] of [['north', 'C4'], ['south', 'C1']] as const) {
      const needed = realm.find((entry) => entry.seat === seat && entry.at === home && this.isSite(entry.name));
      const lands = list(record(record(record(opening.players)[seat]).hand).atlas).map((card) => record(card).cardId);
      if (needed && !lands.includes(needed.name)) homeless.add(seat);
    }
    while (turns <= MAX_SETUP_TURNS) {
      const actions = await this.actions();
      const kinds = new Set(actions.map(({ descriptor }) => String(descriptor.kind)));
      const first = actions[0];
      if (!first) throw new SetupError('no legal action while setting up');
      if (kinds.has('mulligan')) {
        // A player whose home site is missing sends back the blank sites and looks once more.
        const blank = (id: JsonValue): boolean => /-land-/u.test(this.names.get(String(id)) ?? '');
        const { seat } = first;
        const choices = actions.filter(({ descriptor }) => list(descriptor.spellbookOrder).length === 0
          && (homeless.has(seat) ? list(descriptor.atlasOrder).every(blank) : list(descriptor.atlasOrder).length === 0))
          .sort((a, b) => list(b.descriptor.atlasOrder).length - list(a.descriptor.atlasOrder).length);
        await this.take(choices[0] ?? first);
        if (homeless.has(seat)) {
          const home = realm.find((entry) => entry.seat === seat && entry.at === (seat === 'north' ? 'C4' : 'C1') && this.isSite(entry.name))!;
          const lands = list(record(record(record((await this.state()).players)[seat]).hand).atlas).map((card) => record(card).cardId);
          if (!lands.includes(home.name)) throw new OpeningHandError('a named home site was not in the opening hand');
        }
        continue;
      }
      const { seat } = first;
      const state = await this.state();
      const player = record(record(state.players)[seat]);
      const names = (cards: JsonValue | undefined): string[] => list(cards).map((card) => String(record(card).cardId));
      if (kinds.has('draw')) {
        const unbroken = this.scenario.rubble.filter((at) => record(record(record(state.realm).sites)[at]).rubble !== true);
        const wanted = new Set([...waiting.keys(), ...(seat === 'north' ? [...hand, ...unbroken.map((at) => `breaker-${at.toLowerCase()}`)] : [])]);
        const needsSpell = names(player.spellbook).some((name) => wanted.has(name));
        const owned = Object.values(record(record(state.realm).sites)).filter((site) => record(site).controller === seat).length;
        const shortOfLand = names(record(player.hand).atlas).length === 0 && owned < (seat === 'north' ? mana + unbroken.length : 2);
        const spare = list(player.spellbook).length > list(player.atlas).length ? 'spellbook' : 'atlas';
        const zone = shortOfLand ? 'atlas' : needsSpell ? 'spellbook' : spare;
        await this.take(actions.find(({ descriptor }) => descriptor.zone === zone) ?? first);
        continue;
      }
      if (!kinds.has('end-turn') && !kinds.has('play-site')) {
        // One issued action is not a choice, for example a trigger with nothing to affect.
        if (actions.length === 1) { await this.take(first); continue; }
        // The card under test may have to pick someone as it enters. An avatar can lose life and still be as it was.
        const spared = this.arrives ? this.avatarPick(actions) : undefined;
        if (spared) {
          unhurt ??= await this.avatarsApartFromLife();
          await this.take(spared);
          continue;
        }
        throw new SetupError(`unexpected choice while setting up: ${[...kinds].join(', ')}`);
      }
      const held = [...names(record(player.hand).spellbook), ...names(record(player.hand).atlas)];
      if (seat === 'north' && [...top.atlas, ...top.spellbook].some((name) => held.includes(name))) {
        throw new OpeningHandError('a card that has to be next in a deck was drawn already');
      }
      const rubble = new Set<string>(seat === 'north' ? this.scenario.rubble : []);
      const unbroken = [...rubble].filter((at) => record(record(record(state.realm).sites)[at]).rubble !== true);
      const mine = Object.entries(record(record(state.realm).sites))
        .filter(([at, site]) => record(site).controller === seat && !rubble.has(at)).map(([at]) => at);
      const richPlaced = Object.values(record(record(state.realm).sites))
        .filter((site) => seat === 'north' && this.isAffinityLand(String(record(site).cardId))).length;
      // Every card is untapped when a check starts, on both sides.
      const rested = [...(['north', 'south'] as const).map((one) => record(record(state.players)[one]).avatar), ...Object.entries(record(state.realm))
        .flatMap(([zone, cards]) => zone === 'sites' ? [] : list(cards))].every((card) => record(card).tapped !== true);
      const placed = mine.length === mana && richPlaced === Math.min(richTotal, mana) && hand.every((name) => held.includes(name)) && unbroken.length === 0;
      const ready = waiting.size === 0 && placed && (rested || last !== undefined);
      if (seat === 'north' && ready && (!busy || last !== undefined)) {
        const north = record(record(state.players).north);
        for (const deck of ['atlas', 'spellbook'] as const) {
          if (top[deck].some((name, index) => names(north[deck])[index] !== name)) throw new SetupError(`${top[deck].join()} is not the next card of the ${deck}`);
        }
        // Someone who can't draw loses, which would end the check for a reason of its own.
        const draws = plannedDraws(when);
        const left = (['north', 'south'] as const).flatMap((one) => {
          const { atlas, spellbook } = record(record(state.players)[one]);
          return [list(atlas).length - draws[one]['zone:atlas'], list(spellbook).length - draws[one]['zone:spellbook']];
        });
        // Cards draw too, often without a pick, so some are left on top of the draws the check names.
        if (left.some((count) => count < SPARE_CARDS)) throw new SetupError('too few cards were left to draw');
        if (unhurt !== undefined && unhurt !== await this.avatarsApartFromLife()) throw new SetupError('entering left an avatar changed');
        return;
      }
      if (seat === 'north') busy = false;
      const early = last === undefined || (placed && rested && waiting.size === 1) ? waiting : new Map([...waiting].filter(([name]) => name !== last));
      // A card that acts as it enters comes in before any other minion, so that it finds nobody to choose or to change.
      const alone = this.arrives && last === undefined && waiting.has(subject ?? '');
      const now = alone ? new Map([...early].filter(([name]) => name === subject || this.isSite(name))) : early;
      const next = this.breaking(actions, unbroken, new Set([...waiting.values()].map(({ at }) => at))) ?? this.setupAction(actions, seat, now, mine, richPlaced, unbroken);
      if (next) {
        const name = String(next.descriptor.cardId);
        waiting.delete(name);
        busy = true;
        await this.take(next);
        continue;
      }
      if (seat === 'north' && !ready) busy = true;
      const pass = actions.find(({ descriptor }) => descriptor.kind === 'end-turn');
      if (!pass) {
        // A player's first site is compulsory.
        const land = actions.filter(({ descriptor }) => /-land-/u.test(String(descriptor.cardId)))
          .sort((a, b) => Number(this.isAffinityLand(String(b.descriptor.cardId))) - Number(this.isAffinityLand(String(a.descriptor.cardId))))[0];
        if (!land) throw new OpeningHandError('the opening site is one the check needs elsewhere');
        // Named sites still to come take up room as well.
        const room = mana - mine.length - [...waiting.values()].filter((entry) => entry.seat === 'north' && this.isSite(entry.name)).length;
        if (seat === 'north' && !this.isAffinityLand(String(land.descriptor.cardId)) && room <= richTotal - richPlaced) {
          throw new OpeningHandError('no site with the needed element was in the opening hand');
        }
        await this.take(land);
        busy = true;
        continue;
      }
      await this.take(pass);
      turns += 1;
    }
    throw new SetupError(`the starting board was not reached: waiting for ${[...waiting.keys()].join(', ') || 'mana or hand'}`);
  }

  /** The pick of an avatar and nobody else, the opposing one if it can be. */
  private avatarPick(actions: readonly RustLegalAction[]): RustLegalAction | undefined {
    for (const seat of ['south', 'north'] as const) {
      const avatar = this.scenario.avatars[seat] ?? `${seat}-avatar`;
      const only = actions.find((action) => {
        const units = [...this.picks(action)].filter((pick) => this.entities.has(pick));
        return units.length === 1 && units[0] === avatar;
      });
      if (only) return only;
    }
    return undefined;
  }

  /** Both avatars as a check sees them, without their life. Too little life would be a change as well. */
  private async avatarsApartFromLife(): Promise<string> {
    const seen = await this.observe();
    return canonicalJson((['north', 'south'] as const).map((seat) => {
      const name = `${this.scenario.avatars[seat] ?? `${seat}-avatar`}.`;
      return [seen[`${seat}.at-deaths-door`]!, Number(seen[`${seat}.life`]) > 5, Object.fromEntries(Object.entries(seen).filter(([key]) =>
        key.startsWith(name) && key !== `${name}tapped`))];
    }));
  }

  /** The next step of turning a cell into rubble: destroy the site there, or play a blank one.
   * Whoever belongs there comes first, because a unit stays when its site is destroyed. */
  private breaking(actions: readonly RustLegalAction[], cells: readonly string[], occupied: ReadonlySet<string>): RustLegalAction | undefined {
    const wrecks = actions.find(({ descriptor }) => descriptor.kind === 'cast-magic'
      && cells.some((at) => !occupied.has(at) && JSON.stringify(descriptor).includes(`"${at}"`)) && /^breaker-/u.test(String(descriptor.cardId)));
    return wrecks ?? actions.find(({ descriptor }) => descriptor.kind === 'play-site' && cells.includes(String(descriptor.cell))
      && /^north-land-/u.test(String(descriptor.cardId)) && !this.isAffinityLand(String(descriptor.cardId)));
  }

  private isSite(name: string): boolean {
    return name === this.scenario.subject ? this.subjectIsSite : record((this.scenario.cards[name] ?? {}) as Json).cardType === 'site';
  }

  private isAffinityLand(name: string): boolean {
    const index = /^north-land-(\d+)$/u.exec(name)?.[1];
    return index !== undefined && Number(index) < this.rich;
  }

  private setupAction(
    actions: readonly RustLegalAction[],
    seat: Seat,
    waiting: ReadonlyMap<string, Scenario['realm'][number]>,
    mine: readonly string[],
    richPlaced: number,
    unbroken: readonly string[],
  ): RustLegalAction | undefined {
    const plays = actions.filter(({ descriptor }) => PLAY_KINDS.has(String(descriptor.kind)));
    const named = plays.find(({ descriptor }) => {
      const entry = waiting.get(String(descriptor.cardId));
      return entry !== undefined && entry.seat === seat && descriptor.cell === entry.at && descriptor.region === undefined;
    });
    if (named) return named;
    const lands = plays.filter(({ descriptor }) => descriptor.kind === 'play-site'
      && String(descriptor.cardId).startsWith(`${seat}-land-`));
    const isSite = (name: string): boolean => this.isSite(name);
    const open = [...waiting.values()].filter((entry) => entry.seat === seat);
    // South stays off every cell north needs, including those whose minion is already there.
    const north = seat === 'south' ? this.scenario.realm.filter((entry) => entry.seat === 'north').map(({ at }) => at) : [];
    const reserved = new Set([...north, ...this.scenario.clear, ...this.scenario.rubble, ...[...waiting.values()].filter(({ name }) => isSite(name)).map(({ at }) => at)]);
    const covered = [...waiting.values()].filter(({ name }) => !isSite(name));
    const budget = seat === 'north' ? this.scenario.mana - mine.length - open.filter(({ name }) => isSite(name)).length
      : open.length > 0 ? 1 : 0;
    if (budget <= 0) return undefined;
    // Walk toward a cell that still needs ground, else stay on the home row and out of the way.
    const goals = [...open.map(({ at }) => at), ...unbroken, ...(seat === 'north' ? covered.map(({ at }) => at) : [])]
      .filter((at) => !mine.includes(at));
    const home = seat === 'north' ? '4' : '1';
    const cost = (action: RustLegalAction): number => {
      const cell = String(action.descriptor.cell);
      const goal = goals.length === 0 ? (cell[1] === home ? 0 : 10) + Math.abs(column(cell) - 2)
        : Math.min(...goals.map((at) => distance(cell, at)));
      return goal * 100 + (seat === 'north' && !this.isAffinityLand(String(action.descriptor.cardId)) ? 1 : 0);
    };
    const choices = lands.filter(({ descriptor }) => !reserved.has(String(descriptor.cell)));
    const affinityLeft = seat === 'north' && this.rich > 0;
    const plain = choices.filter(({ descriptor }) => !this.isAffinityLand(String(descriptor.cardId)));
    const rich = choices.filter(({ descriptor }) => this.isAffinityLand(String(descriptor.cardId)));
    const richTotal = this.rich;
    // Only as many plain lands as leave room for every affinity land.
    const pool = !affinityLeft ? choices : rich.length > 0 ? rich
      : budget > richTotal - richPlaced ? plain : [];
    const best = [...pool].sort((a, b) => cost(a) - cost(b))[0];
    return best;
  }
}
