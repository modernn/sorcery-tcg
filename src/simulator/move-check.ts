import { canonicalJson, type JsonValue } from '../authority/canonical-json.ts';
import type { GameManifest } from '../engine/game.ts';
import type { RustLegalAction, RustMoveCauses, RustSessionClient } from '../engine/rust-engine.ts';
import { actionCard, chooseCoverageAction, type CoverageTally } from './card-coverage.ts';
import { rulesForMove, type CheckRule } from './move-check-rules.ts';

type Json = Readonly<Record<string, JsonValue>>;
type Seat = 'north' | 'south';

/** What a checker may read about a card. Private at run time: never commit an instance of this. */
export type CardInfo = Readonly<{ line: string; name: string; rulings?: readonly string[]; text: string }>;
export type CardBook = ReadonlyMap<string, CardInfo>;

export type Move = Readonly<{
  action: RustLegalAction;
  after: Json;
  before: Json;
  /** What caused each change, when the engine was asked for it. */
  causes?: RustMoveCauses;
  events: readonly Json[];
  /** One-based position in the game, so a finding can be replayed. */
  index: number;
  /** Every action the engine offered at this point. */
  offered: ReadonlySet<string>;
}>;

export type MovePacket = Readonly<{
  cards: readonly string[];
  changes: readonly string[];
  before: readonly string[];
  /** Who made each change. Absent when the engine was not asked. */
  causes?: readonly string[];
  id: string;
  log: readonly string[];
  move: string;
  rules: readonly CheckRule[];
}>;

const SEATS = ['north', 'south'] as const;
const FLAGS = ['tapped', 'summoningSickness', 'airborne', 'stealthed', 'warded', 'disabled', 'silenced',
  'immobile', 'token', 'deathMarked'] as const;
const FLAG_WORDS: Readonly<Record<string, string>> = {
  deathMarked: 'about to die', immobile: 'cannot move', stealthed: 'has stealth', summoningSickness: 'summoning sick',
  warded: 'has ward',
};

export function record(value: unknown): Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Json : {};
}

function list(value: unknown): readonly Json[] {
  return Array.isArray(value) ? value.map(record) : [];
}

const title = (seat: unknown): string => seat === 'north' ? 'North' : seat === 'south' ? 'South' : 'nobody';

/** The public view hides the other hand, and a checker needs both, so each seat's own view supplies its hand. */
async function fullView(client: RustSessionClient): Promise<Json> {
  const north = record((await client.publicView('north')).view);
  const south = record((await client.publicView('south')).view);
  return {
    ...north,
    players: { north: record(north.players).north!, south: record(south.players).south! },
  };
}

/** Takes one engine-issued action and keeps the board on both sides of it. */
export async function takeMove(
  client: RustSessionClient, action: RustLegalAction, index: number,
  offered: readonly RustLegalAction[], before?: Json, explained = false,
): Promise<Move> {
  const start = before ?? await fullView(client);
  const request = { actionId: action.actionId, seat: action.seat, stateVersion: action.stateVersion };
  const step = explained ? await client.stepExplained(request) : { ...await client.step(request), causes: undefined };
  if (!step.accepted) throw new Error('the engine rejected an action it had issued');
  const events = list(record(step.receipt).events).map(({ payload, type }) => ({ payload: payload!, type: type! }));
  return {
    action, after: await fullView(client), before: start, events, index,
    offered: new Set(offered.map(({ actionId }) => actionId)),
    ...(step.causes === undefined ? {} : { causes: step.causes }),
  };
}

export async function issuedActions(client: RustSessionClient): Promise<readonly RustLegalAction[]> {
  const north = await client.legalActions('north');
  return north.length > 0 ? north : client.legalActions('south');
}

function finished(view: Json): boolean {
  return record(view.terminal).status === 'finished';
}

function instanceCards(view: Json, cards: Map<string, string>): void {
  const visit = (value: JsonValue): void => {
    if (Array.isArray(value)) value.forEach(visit);
    else if (typeof value === 'object' && value !== null) {
      const row = value as Json;
      if (typeof row.instanceId === 'string' && typeof row.cardId === 'string') cards.set(row.instanceId, row.cardId);
      Object.values(row).forEach(visit);
    }
  };
  visit(view as JsonValue);
}

/** Plays a whole game on the trusted engine. Coverage play seeks rare cards; policy play looks like a normal game. */
export async function recordGame(
  client: RustSessionClient, manifest: GameManifest,
  options: Readonly<{ explained?: boolean; maxActions: number; random: () => number; tally?: CoverageTally }>,
): Promise<readonly Move[]> {
  await client.newSession(canonicalJson(manifest as unknown as JsonValue));
  const cards = new Map<string, string>();
  const moves: Move[] = [];
  let view = await fullView(client);
  while (!finished(view) && moves.length < options.maxActions) {
    instanceCards(view, cards);
    const offered = await issuedActions(client);
    const action = options.tally === undefined
      ? await client.selectPolicyAction(2)
      : chooseCoverageAction(offered, options.tally, cards, options.random);
    if (options.tally !== undefined) {
      const cardId = actionCard(action.descriptor, cards) ?? '';
      const kinds = options.tally.get(cardId) ?? new Map<string, number>();
      const kind = String(action.descriptor.kind);
      options.tally.set(cardId, kinds.set(kind, (kinds.get(kind) ?? 0) + 1));
    }
    const move = await takeMove(client, action, moves.length + 1, offered, view, options.explained);
    moves.push(move);
    view = move.after;
  }
  return moves;
}

export type Planted = Readonly<{
  how: 'illegal-move' | 'wrong-result';
  move: Move;
  /** The trusted engine's version of the same move, when that move is legal. */
  twin: Move | null;
}>;

/** Replays a trusted game on an engine with one planted mistake and stops where the mistake first shows.
 * Both engines hold the same board before that move, so the move itself carries the only error. */
export async function findPlantedMistake(
  faulty: RustSessionClient, manifest: GameManifest, game: readonly Move[],
  options: Readonly<{ explained?: boolean; random: () => number; takeChance: number }>,
): Promise<Planted | null> {
  await faulty.newSession(canonicalJson(manifest as unknown as JsonValue));
  for (const real of game) {
    const offered = await issuedActions(faulty);
    const illegal = offered.filter(({ actionId }) => !real.offered.has(actionId));
    if (illegal.length > 0 && options.random() < options.takeChance) {
      const action = illegal[Math.floor(options.random() * illegal.length)]!;
      return { how: 'illegal-move', move: await takeMove(faulty, action, real.index, offered, real.before, options.explained), twin: null };
    }
    const action = offered.find(({ actionId }) => actionId === real.action.actionId);
    if (action === undefined) return null;
    const move = await takeMove(faulty, action, real.index, offered, real.before, options.explained);
    if (!same(move.after, real.after)) return { how: 'wrong-result', move, twin: real };
  }
  return null;
}

function same(left: Json, right: Json): boolean {
  return canonicalJson(left as JsonValue) === canonicalJson(right as JsonValue);
}

/** Turns engine ids into names a reader can follow, the same name before and after the move. */
class Names {
  readonly cards = new Map<string, string>();
  private readonly labels = new Map<string, string>();
  private readonly book: CardBook;

  constructor(move: Move, book: CardBook) {
    this.book = book;
    instanceCards(move.before, this.cards);
    instanceCards(move.after, this.cards);
    for (const { payload } of move.events) instanceCards({ payload: payload! }, this.cards);
    const byName = new Map<string, string[]>();
    for (const [instance, cardId] of this.cards) {
      const name = this.card(cardId);
      byName.set(name, [...byName.get(name) ?? [], instance]);
    }
    for (const [name, instances] of byName) {
      instances.forEach((instance, index) =>
        this.labels.set(instance, instances.length === 1 ? name : `${name} (#${index + 1})`));
    }
  }

  card(cardId: unknown): string {
    return this.book.get(String(cardId))?.name ?? String(cardId);
  }

  instance(id: unknown): string {
    return this.labels.get(String(id)) ?? 'an unseen card';
  }

  /** The card behind a program step, which may have left play and be known only by its card id. */
  owner({ cardId, instanceId }: Readonly<{ cardId: string; instanceId: string }>): string {
    return this.labels.get(instanceId) ?? this.card(cardId);
  }

  /** One short line for a log payload or a move's details. */
  describe(value: Json): string {
    const show = (item: JsonValue): string => {
      if (typeof item === 'string') {
        if (item.startsWith('sha256:')) return this.instance(item);
        return this.book.has(item) ? this.card(item) : item;
      }
      if (Array.isArray(item)) return item.length === 0 ? 'none' : item.map(show).join(' > ');
      if (typeof item === 'object' && item !== null) {
        const row = item as Json;
        if (typeof row.cell === 'string' && typeof row.region === 'string') return `${row.cell} ${row.region}`;
        return `(${this.describe(row)})`;
      }
      return String(item);
    };
    return Object.entries(value)
      .filter(([key, item]) => item !== null && !(key === 'cardId' && ('instanceId' in value || 'cardInstanceId' in value)))
      .map(([key, item]) => `${key.replace(/InstanceIds?$/u, '').replace(/^instanceId$/u, 'card')
        .replace(/([A-Z])/gu, (letter) => ` ${letter.toLowerCase()}`)}: ${show(item)}`)
      .join(', ');
  }
}

type Row = Readonly<{
  facts: Readonly<Record<string, string>>;
  label: string;
  /** Values with no name of their own here. They are shown only when they change or arrive. */
  others: Readonly<Record<string, string>>;
}>;

/** Every field of a row that `boardRows` doesn't already name, so that no change can go missing. */
function unnamed(row: Json, names: Names, named: readonly string[]): Readonly<Record<string, string>> {
  return Object.fromEntries(Object.entries(row).filter(([key]) => !named.includes(key))
    .map(([key, value]) => [key, names.describe({ value }).slice('value: '.length) || 'none']));
}

function flags(row: Json): string {
  const on = FLAGS.filter((flag) => row[flag] === true).map((flag) => FLAG_WORDS[flag] ?? flag);
  return on.length === 0 ? 'none' : on.join(', ');
}

/** Fields that `boardRows` names for every kind of card. */
const ROW_FIELDS = [...FLAGS, 'attack', 'cardId', 'carriedLanceCount', 'controller', 'defense', 'instanceId', 'location',
  'region', 'temporaryModifiers'];

/** Flattens a board into named facts, so that text and differences come from one source. */
function boardRows(view: Json, names: Names): ReadonlyMap<string, Row> {
  const rows = new Map<string, Row>();
  const players = record(view.players);
  const realm = record(view.realm);
  const combat = record(view.pendingCombat);
  rows.set('game', { label: 'Game', facts: {
    turn: `${String(view.turnNumber)} (${title(view.activeSeat)}'s turn)`,
    step: String(view.phase),
    'waiting for': title(view.decisionSeat),
    result: finished(view) ? `over, ${names.describe(record(view.terminal))}` : 'still playing',
    'open attack': view.pendingCombat === null || view.pendingCombat === undefined ? 'none' : names.describe(combat),
  }, others: {
    ...unnamed(view, names, ['activeSeat', 'decisionSeat', 'pendingCombat', 'phase', 'players', 'realm', 'schemaVersion',
      'stateVersion', 'terminal', 'turnNumber', 'viewer']),
    ...unnamed(realm, names, ['artifacts', 'auras', 'sites', 'units']),
  } });
  for (const seat of SEATS) {
    const player = record(players[seat]);
    const avatar = record(player.avatar);
    const hand = record(player.hand);
    const held = [...list(hand.atlas), ...list(hand.spellbook)].map(({ instanceId }) => names.instance(instanceId));
    const affinity = Object.entries(record(player.affinity)).filter(([, amount]) => amount !== 0)
      .map(([element, amount]) => `${element} ${String(amount)}`);
    rows.set(seat, { label: `${title(seat)} (player)`, facts: {
      life: String(avatar.life),
      mana: `${String(player.mana)}${player.manaDeficit === undefined ? '' : ` (owes ${String(player.manaDeficit)})`}`,
      affinity: affinity.join(', ') || 'none',
      hand: held.sort().join('; ') || 'empty',
      'cards left': `${String(player.atlasCount)} in atlas, ${String(player.spellbookCount)} in spellbook`,
      cemetery: list(player.cemetery).map(({ instanceId }) => names.instance(instanceId)).sort().join('; ') || 'empty',
    }, others: unnamed(player, names, ['affinity', 'atlasCount', 'avatar', 'cemetery', 'hand', 'mana', 'manaDeficit', 'spellbookCount']) });
    rows.set(String(avatar.instanceId), { label: `${names.instance(avatar.instanceId)} (${title(seat)}'s avatar)`, facts: {
      at: `${String(avatar.location)} ${String(avatar.region ?? 'surface')}`,
      power: `${String(avatar.attack)} attack, ${String(avatar.defense)} defence`,
      status: flags(avatar),
      ...(avatar.deathDoorTurn === null ? {} : { "death's door": `since turn ${String(avatar.deathDoorTurn)}` }),
      ...extras(avatar, names),
    }, others: unnamed(avatar, names, [...ROW_FIELDS, 'deathDoorTurn', 'life']) });
  }
  for (const [cell, value] of Object.entries(record(realm.sites))) {
    const site = record(value);
    rows.set(String(site.instanceId), { label: `Site ${names.instance(site.instanceId)}`, facts: {
      at: cell,
      controller: title(site.controller),
      elements: Array.isArray(site.elements) && site.elements.length > 0 ? site.elements.join(', ') : 'none',
      status: flags(site),
    }, others: unnamed(site, names, [...ROW_FIELDS, 'elements']) });
  }
  for (const unit of list(realm.units)) {
    rows.set(String(unit.instanceId), { label: names.instance(unit.instanceId), facts: {
      controller: title(unit.controller),
      at: `${Array.isArray(unit.occupiedCells) ? unit.occupiedCells.join('+') : String(unit.location)} ${String(unit.region)}`,
      power: `${String(unit.attack)} attack, ${String(unit.defense)} defence`,
      damage: String(unit.damage),
      status: flags(unit),
      ...extras(unit, names),
    }, others: unnamed(unit, names, [...ROW_FIELDS, 'damage', 'occupiedCells']) });
  }
  for (const [kind, items] of [['Artifact', list(realm.artifacts)], ['Aura', list(realm.auras)]] as const) {
    for (const item of items) {
      const { cardId: _card, instanceId, ...rest } = item;
      void _card;
      rows.set(String(instanceId), { label: `${kind} ${names.instance(instanceId)}`, facts: { details: names.describe(rest) }, others: {} });
    }
  }
  return rows;
}

function extras(row: Json, names: Names): Readonly<Record<string, string>> {
  return {
    ...(row.carriedLanceCount === undefined ? {} : { lances: String(row.carriedLanceCount) }),
    ...(row.temporaryModifiers === undefined ? {}
      : { 'temporary effects': names.describe({ list: row.temporaryModifiers }) }),
  };
}

const factLine = ({ facts, label }: Row): string =>
  `${label}: ${Object.entries(facts).filter(([key, value]) => !(key === 'status' && value === 'none'))
    .map(([key, value]) => `${key} ${value}`).join(' | ')}`;

function changesBetween(before: ReadonlyMap<string, Row>, after: ReadonlyMap<string, Row>): readonly string[] {
  const lines: string[] = [];
  for (const [id, row] of after) {
    const old = before.get(id);
    if (old === undefined) {
      const others = Object.entries(row.others).filter(([, value]) => value !== 'false' && value !== 'none');
      lines.push([`NEW on the board: ${factLine(row)}`, ...others.map(([key, value]) => `${key} ${value}`)].join(' | '));
      continue;
    }
    const [then, now] = [{ ...old.others, ...old.facts }, { ...row.others, ...row.facts }];
    for (const key of new Set([...Object.keys(then), ...Object.keys(now)])) {
      const [was, is] = [then[key] ?? 'none', now[key] ?? 'none'];
      if (was !== is) lines.push(`${row.label}: ${key} was ${was}, now ${is}`);
    }
  }
  for (const [id, row] of before) if (!after.has(id)) lines.push(`GONE from the board: ${row.label}`);
  return lines;
}

/** One line for each card operation or turn step behind the move, with the values it changed. */
function causeLines(causes: RustMoveCauses, names: Names): readonly string[] {
  const groups = new Map<string, { lines: string[]; owner: string }>();
  for (const { after, before, order, path, rule, step } of causes.changes) {
    // READING tells the checker about these: which decision comes next, the engine's counters and
    // random state, and the hidden order of each deck.
    if (/^(?:pending|decision|phase|engine|stateVersion)/u.test(path[0]!) || order !== undefined
      || (path[0] === 'players' && (path[2] === 'atlas' || path[2] === 'spellbook'))) continue;
    const owner = step !== undefined
      ? `${names.owner(step)}'s ${step.ability.replaceAll('-', ' ')} ability, step ${step.position + 1} (${step.operation})`
      : rule === undefined ? 'The chosen move' : `The ${rule.replaceAll('-', ' ')} step`;
    const where = path.filter((key) => !['players', 'realm', 'units'].includes(key))
      .map((key) => names.describe({ key }).slice('key: '.length)).join(' ');
    const show = (value: JsonValue | undefined) => names.describe({ value: value! }).slice('value: '.length) || 'none';
    const line = before === undefined ? `${where} appeared`
      : after === undefined ? `${where} is gone` : `${where} ${show(before)} -> ${show(after)}`;
    // Two copies of a card are two causes, even when their names can't be told apart.
    const key = `${step?.instanceId ?? ''} ${owner}`;
    const group = groups.get(key) ?? { lines: [], owner };
    group.lines.push(line);
    groups.set(key, group);
  }
  return [...groups.values()].map(({ lines, owner }) => `${owner}: ${lines.join('; ')}`);
}

/** Everything a checker sees about one move. It never says where the move came from. */
export function movePacket(id: string, move: Move, book: CardBook): MovePacket {
  const names = new Names(move, book);
  const before = boardRows(move.before, names);
  const after = boardRows(move.after, names);
  const { kind, ...details } = move.action.descriptor;
  const inPlay = new Set<string>();
  for (const view of [move.before, move.after]) {
    for (const id of boardRows(view, names).keys()) {
      const cardId = names.cards.get(id);
      if (cardId !== undefined) inPlay.add(cardId);
    }
  }
  // Blank cards elsewhere on the board can't affect the move.
  const involved = new Set<string>();
  const visit = (value: JsonValue): void => {
    if (typeof value === 'string') {
      const cardId = names.cards.get(value) ?? value;
      if (book.has(cardId)) involved.add(cardId);
    } else if (typeof value === 'object' && value !== null) Object.values(value).forEach(visit);
  };
  visit(move.action.descriptor as JsonValue);
  move.events.forEach((event) => visit(event as JsonValue));
  const infos = [...new Set([...inPlay].filter((cardId) => book.get(cardId)?.text !== '').concat([...involved]))]
    .flatMap((cardId) => book.get(cardId) ?? [])
    .sort((left, right) => left.name < right.name ? -1 : 1);
  const players = [record(move.before.players), record(move.after.players)] as const;
  return {
    id,
    move: `${title(move.action.seat)} chose: ${String(kind)}${Object.keys(details).length === 0 ? '' : ` (${names.describe(details)})`}`,
    before: [...before.values()].map(factLine),
    log: move.events.map(({ payload, type }) => {
      const text = names.describe(record(payload));
      return `${String(type)}${text === '' ? '' : `: ${text}`}`;
    }),
    changes: changesBetween(before, after),
    ...(move.causes === undefined ? {} : { causes: causeLines(move.causes, names) }),
    cards: infos.map((info) => `${info.name} [${info.line}]: ${info.text || '(no rules text)'}${
      (info.rulings ?? []).map((ruling) => ` Ruling: ${ruling}`).join('')}`),
    rules: rulesForMove({
      actionKind: String(kind),
      avatarDamaged: SEATS.some((seat) => record(record(players[0][seat]).avatar).life
        !== record(record(players[1][seat]).avatar).life),
      cardText: infos.map(({ text }) => text).join('\n'),
      eventTypes: move.events.map(({ type }) => String(type)),
    }),
  };
}

export function packetText(packet: MovePacket): string {
  const block = (heading: string, lines: readonly string[]) =>
    `${heading}\n${lines.length === 0 ? '- nothing' : lines.map((line) => `- ${line}`).join('\n')}`;
  return [
    `=== MOVE ${packet.id} ===`,
    packet.move,
    block('Board before:', packet.before),
    block('What changed (complete list):', packet.changes),
    ...(packet.causes === undefined ? [] : [block('What made each change:', packet.causes)]),
    block('Engine log:', packet.log),
    block('Cards:', packet.cards),
    `Rules to check: ${packet.rules.map(({ id }) => id).join(', ')}`,
  ].join('\n');
}

export const LOG_EDITS = ['life-lost', 'unit-teleported', 'extra-card', 'bystander-tapped', 'minion-vanished'] as const;
export type LogEdit = (typeof LOG_EDITS)[number];

/** Spoils only the written result of a real move. Weaker evidence than an engine mistake, but it covers "nothing else changes". */
export function editResult(move: Move, edit: LogEdit, random: () => number): Move | null {
  const after = structuredClone(move.after) as Record<string, JsonValue>;
  const touched = canonicalJson([move.action.descriptor, move.events] as unknown as JsonValue);
  const realm = after.realm as Record<string, JsonValue>;
  const units = realm.units as Record<string, JsonValue>[];
  const was = new Map(list(record(move.before.realm).units).map((unit) => [unit.instanceId, unit]));
  const bystanders = units.filter((unit) => !touched.includes(String(unit.instanceId)) && was.has(unit.instanceId!));
  const pick = <Item>(items: readonly Item[]): Item | undefined => items[Math.floor(random() * items.length)];
  const player = (after.players as Record<Seat, Record<string, JsonValue>>)[pick(SEATS)!];
  if (edit === 'life-lost') {
    const avatar = player.avatar as Record<string, JsonValue>;
    if (Number(avatar.life) < 3) return null;
    avatar.life = Number(avatar.life) - 2;
  } else if (edit === 'extra-card') {
    const hand = player.hand as Record<string, Json[]>;
    const card = pick(list(player.cemetery));
    if (card === undefined) return null;
    hand.spellbook!.push(card);
    player.cemetery = list(player.cemetery).filter((item) => item !== card) as unknown as JsonValue;
  } else {
    const unit = pick(edit === 'bystander-tapped' ? bystanders.filter(({ tapped }) => tapped === false) : bystanders);
    if (unit === undefined) return null;
    if (edit === 'bystander-tapped') unit.tapped = true;
    else if (edit === 'minion-vanished') realm.units = units.filter((item) => item !== unit) as unknown as JsonValue;
    else {
      const cell = pick(Object.keys(record(realm.sites)).filter((site) => site !== unit.location));
      if (cell === undefined || unit.occupiedCells !== undefined) return null;
      unit.location = cell;
    }
  }
  return { ...move, after };
}
