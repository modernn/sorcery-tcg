import { createHash } from 'node:crypto';
import { lstat, mkdir, readdir, readFile, realpath, writeFile } from 'node:fs/promises';
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

import type { JsonValue } from '../authority/canonical-json.ts';
import { loadPrivateCardSnapshot } from '../authority/private-cards.ts';
import type { GameManifest } from '../engine/game.ts';
import { RustSessionClient } from '../engine/rust-engine.ts';
import { buildPresetCardPool } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';
import type { CoverageTally } from '../simulator/card-coverage.ts';
import {
  editResult, findPlantedMistake, LOG_EDITS, movePacket, packetText, recordGame,
  type CardInfo, type Move, type MovePacket,
} from '../simulator/move-check.ts';
import { jevAnswers, jevRequests, type JevScores } from '../simulator/move-check-jev.ts';
import {
  PLANTED_MISTAKES, scoreAnswers, type Answer, type KeyRow,
} from '../simulator/move-check-grading.ts';
import { CHECK_RULES } from '../simulator/move-check-rules.ts';
import { loadPrivateScenarioCatalog } from './run-private-game-check.ts';
import { runStarterGauntlet } from './run-starter-gauntlet.ts';
import { STARTER_DECK_LISTS, type StarterDeckId } from './starter-deck-presets.ts';

const REPOSITORY_ROOT = resolve(import.meta.dirname, '..', '..');
const MISTAKE_VARIABLE = 'SORCERY_PLANTED_MISTAKE';
/** The native session refuses its thousandth request. */
const ACTION_LIMIT = 900;

type GameInput = Readonly<{ game: string; manifest: GameManifest }>;
type Entry = Readonly<{ key: Omit<KeyRow, 'id' | 'ruleListed'>; move: Move }>;

function generator(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state ^ (state >>> 15), 0x2c1b3c6d) + 0x6d2b79f5) >>> 0;
    const value = Math.imul(state ^ (state >>> 12), 0x297a2d39);
    return ((value ^ (value >>> 15)) >>> 0) / 4_294_967_296;
  };
}

async function start(path: string, mistake = ''): Promise<RustSessionClient> {
  const expectedSha256 = createHash('sha256').update(await readFile(path)).digest('hex');
  // Several engines start at once, so the mistake belongs to one engine and never to this process.
  return RustSessionClient.start({ executablePath: path, expectedSha256 }, { [MISTAKE_VARIABLE]: mistake });
}

/** Packets hold official card text, so they may be written only where the repository keeps private files. */
export async function requirePrivate(out: string, root = REPOSITORY_ROOT): Promise<void> {
  let existing = out;
  let rest = '';
  for (;;) {
    try {
      const real = resolve(await realpath(existing), rest);
      const inside = relative(await realpath(resolve(root, '.local', 'authority')), real);
      if (inside === '' || inside.startsWith('..') || isAbsolute(inside)) break;
      return;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT' || dirname(existing) === existing) throw error;
      // A dangling link would be followed by the write, so only a name that isn't there may be skipped.
      if (await lstat(existing).then(() => true, () => false)) break;
      rest = join(basename(existing), rest);
      existing = dirname(existing);
    }
  }
  throw new Error('packets with card text may only be written inside .local/authority');
}

async function privateGames(deckIds: readonly string[], seeds: number, rulings: string | undefined) {
  const root = resolve(REPOSITORY_ROOT, '.local', 'authority');
  const authority = await loadPrivateCardSnapshot(resolve(root, 'scenarios/vanilla-constructed.json'), REPOSITORY_ROOT);
  const pool = await loadReviewedCardBindings(root, authority,
    buildPresetCardPool(authority, await loadPrivateScenarioCatalog()));
  const games: GameInput[] = [];
  await runStarterGauntlet({
    authority,
    decks: Object.fromEntries(deckIds.map((id) => [id, STARTER_DECK_LISTS[id as StarterDeckId]])),
    pool,
    // Only the manifests are wanted: the recorder plays the games itself, and nobody reads this stand-in report.
    runBatch: async (jobs) => {
      games.push(...jobs.map(({ manifest, north, seed, south }) => ({ game: `${north}-vs-${south}-seed-${seed}`, manifest })));
      return { ok: true, reports: jobs.map(() => ({
        acceptedActionCount: 0, replayVerified: true, terminal: { result: 'draw' as const, status: 'finished' as const }, turnCount: 0,
      })) };
    },
    seeds: Array.from({ length: seeds }, (_, index) => index + 1),
  });
  const extra = rulings === undefined ? {} : JSON.parse(await readFile(rulings, 'utf8')) as Record<string, string[]>;
  const book = new Map<string, CardInfo>(authority.cards.map((card) => {
    const cost = card.manaCost === null ? '' : `, cost ${card.manaCost}`;
    const needs = Object.entries(card.thresholds ?? {}).filter(([, amount]) => Number(amount) > 0)
      .map(([element, amount]) => `${element} ${String(amount)}`).join(' ');
    const power = card.attack === null ? '' : `, power ${card.attack}/${card.defense ?? card.attack}`;
    return [card.stableId, {
      line: `${[...card.subtypes, card.cardType].join(' ')}${cost}${needs === '' ? '' : `, threshold ${needs}`}${power}`,
      name: card.name,
      text: card.rulesText.replaceAll(/\s+/gu, ' ').trim(),
      ...(extra[card.name] === undefined ? {} : { rulings: extra[card.name]! }),
    }];
  }));
  return { book, games };
}

function publicBook(manifest: GameManifest): Map<string, CardInfo> {
  return new Map(Object.entries(manifest.cards).map(([id, facts]) => {
    const card = facts as unknown as Record<string, JsonValue>;
    return [id, { line: `${String(card.cardType)}, made-up card, ${JSON.stringify(facts)}`, name: id, text: '' }];
  }));
}

/** Spreads real moves over every kind of action, so that draws and passes don't crowd out fights and spells. */
function sampleReal(games: readonly { game: string; moves: readonly Move[] }[], wanted: number, random: () => number): Entry[] {
  const byKind = new Map<string, Entry[]>();
  for (const { game, moves } of games) {
    for (const move of moves) {
      const kind = String(move.action.descriptor.kind);
      if (kind !== 'mulligan') byKind.set(kind, [...byKind.get(kind) ?? [], real(game, move, 'random')]);
    }
  }
  const chosen: Entry[] = [];
  while (chosen.length < wanted && byKind.size > 0) {
    for (const [kind, entries] of byKind) {
      if (chosen.length >= wanted) break;
      chosen.push(...entries.splice(Math.floor(random() * entries.length), 1));
      if (entries.length === 0) byKind.delete(kind);
    }
  }
  return chosen;
}

function place(game: string, move: Move) {
  return { actionKind: String(move.action.descriptor.kind), game, move: move.index, turn: Number(move.before.turnNumber) };
}

function real(game: string, move: Move, source: 'random' | 'twin'): Entry {
  return { key: { expected: 'ok', level: null, mistake: null, rules: [], source, ...place(game, move) }, move };
}

export async function buildGradedSet(input: Readonly<{
  bookFor: (game: GameInput) => ReadonlyMap<string, CardInfo>;
  engine: string;
  explained?: boolean;
  faultyEngine: string;
  games: readonly GameInput[];
  perMistake: number;
  realMoves: number;
  seed: number;
  workers: number;
}>) {
  const random = generator(input.seed);
  const tally: CoverageTally = new Map();
  const recorded: { game: string; input: GameInput; moves: readonly Move[] }[] = [];
  const trusted = await start(input.engine);
  try {
    for (const [index, game] of input.games.entries()) {
      const moves = await recordGame(trusted, game.manifest, {
        explained: input.explained ?? false, maxActions: ACTION_LIMIT, random, ...(index % 4 === 3 ? {} : { tally }),
      });
      recorded.push({ game: game.game, input: game, moves });
    }
  } finally {
    await trusted.close();
  }
  const plant = async (mistake: string, order: number) => {
    const { level, rules } = PLANTED_MISTAKES[mistake]!;
    // Each mistake has its own stream, so the set doesn't depend on which worker finishes first.
    const pick = generator(input.seed + order + 1);
    const found: (Entry & { input: GameInput })[] = [];
    const kinds = new Map<string, number>();
    let count = 0;
    const faulty = await start(input.faultyEngine, mistake);
    try {
      const shuffledGames = recorded.map((game) => ({ game, order: pick() })).sort((a, b) => a.order - b.order);
      for (const { game: { game, input: source, moves } } of shuffledGames) {
        if (count >= input.perMistake) break;
        const planted = await findPlantedMistake(faulty, source.manifest, moves, {
          explained: input.explained ?? false, random: pick, takeChance: 0.3,
        });
        if (planted === null) continue;
        const kind = String(planted.move.action.descriptor.kind);
        // A mistake that can show in several kinds of move should not be graded on only one of them.
        if ((kinds.get(kind) ?? 0) > 0 && pick() < 0.5) continue;
        kinds.set(kind, (kinds.get(kind) ?? 0) + 1);
        count += 1;
        found.push({ input: source, move: planted.move,
          key: { expected: 'broken', level, mistake, rules, source: 'planted', ...place(game, planted.move) } });
        if (planted.twin !== null && count === 1) found.push({ input: source, ...real(game, planted.twin, 'twin') });
      }
    } finally {
      await faulty.close();
    }
    return { count, found, mistake };
  };
  const queue = (input.perMistake === 0 ? [] : Object.keys(PLANTED_MISTAKES)).map((mistake, order) => ({ mistake, order }));
  const results: Awaited<ReturnType<typeof plant>>[] = [];
  await Promise.all(Array.from({ length: input.workers }, async () => {
    for (let job = queue.shift(); job !== undefined; job = queue.shift()) {
      results[job.order] = await plant(job.mistake, job.order);
    }
  }));
  const entries = results.flatMap(({ found }) => found);
  const unseen = results.filter(({ count }) => count === 0).map(({ mistake }) => mistake);
  const inputs = new Map(recorded.map(({ game, input: source }) => [game, source]));
  const locate = (entry: Entry) => ({ ...entry, input: inputs.get(entry.key.game)! });
  const realEntries = sampleReal(recorded, input.realMoves + LOG_EDITS.length * 4, random);
  // With no planted mistakes this is a plain check of real moves, so nothing is edited either.
  const spare = realEntries.splice(input.realMoves);
  if (input.perMistake === 0) spare.length = 0;
  for (const [index, entry] of spare.entries()) {
    const edit = LOG_EDITS[index % LOG_EDITS.length]!;
    const move = editResult(entry.move, edit, random);
    if (move !== null && entries.filter(({ key }) => key.mistake === `edit-${edit}`).length < 2) {
      entries.push(locate({ move, key: {
        ...entry.key, expected: 'broken', level: 'obvious', mistake: `edit-${edit}`, rules: ['nothing-else'], source: 'edited',
      } }));
    }
  }
  entries.push(...realEntries.map(locate));
  const shuffled = entries.map((entry) => ({ entry, order: random() })).sort((a, b) => a.order - b.order);
  const packets: MovePacket[] = [];
  const key: KeyRow[] = [];
  for (const [index, { entry }] of shuffled.entries()) {
    const packet = movePacket(`m${String(index + 1).padStart(3, '0')}`, entry.move, input.bookFor(entry.input));
    packets.push(packet);
    key.push({ ...entry.key, id: packet.id,
      ruleListed: entry.key.expected === 'ok' || packet.rules.some(({ id }) => entry.key.rules.includes(id)) });
  }
  return { key, packets, unseen, moves: recorded.reduce((total, { moves }) => total + moves.length, 0) };
}

const READING = `How to read a move:
- The realm has columns A to E and rows 1 to 4. A1 is next to A2 and B1. B2 is diagonal from A1.
- One player decision is one move. An attack therefore takes several moves: move-and-attack, then declare-attack or decline-attack, then the other player's defend, close-defend, intercept or close-intercept, and sometimes allocate-strike. A fight resolves only when that window closes, so nothing is wrong if an earlier move leaves an attack open.
- "What changed" is the complete difference between the board before and after. Anything it doesn't list stayed the same.
- "What made each change", when given, is the program's own record of the card or turn step behind each change. Use it to find the place, not as proof that the change was right.
- "Engine log" is what the program says it did. It can be wrong too.
- Neither list gives engine bookkeeping: version numbers, random state, the hidden order of the decks, and which decision comes next when it isn't shown. "Board before" gives the main facts. A lesser fact appears only when it changes.
- An automatic change of step or of the player who decides next is normal.
- "Summoning sick" only marks a minion that entered this turn. One with Charge can still act.
- Power is written attack/defence.`;

export const INSTRUCTIONS = `You check moves from a simulated game of Sorcery: Contested Realm for rule mistakes.
Each move below was made by a computer program that may contain bugs. Some moves are correct and some are not. Don't assume either.

${READING}

For each move, decide whether the choice was legal and whether every change was right and complete, using the cards and the rules listed for that move.
Answer "broken" only if you can name the rule and the exact fact that breaks it. If the information isn't enough to decide, answer "unsure".

Give one answer for every move: id, verdict ("ok", "broken" or "unsure"), rule (the id of the one rule that was broken most directly, or null), and why (one short sentence).`;

export const ANSWER_SCHEMA = {
  type: 'object', additionalProperties: false, required: ['answers'],
  properties: { answers: { type: 'array', items: {
    type: 'object', additionalProperties: false, required: ['id', 'verdict', 'rule', 'why'],
    properties: {
      id: { type: 'string' },
      verdict: { type: 'string', enum: ['ok', 'broken', 'unsure'] },
      rule: { type: ['string', 'null'], enum: [...CHECK_RULES.map(({ id }) => id), null] },
      why: { type: 'string' },
    },
  } } },
} as const;

export function promptFor(packets: readonly MovePacket[]): string {
  const used = CHECK_RULES.filter(({ id }) => packets.some(({ rules }) => rules.some((rule) => rule.id === id)));
  return [INSTRUCTIONS, `RULES\n${used.map(({ id, text }) => `[${id}] ${text}`).join('\n')}`,
    ...packets.map(packetText)].join('\n\n') + '\n';
}

const lines = (rows: readonly unknown[]): string => rows.map((row) => JSON.stringify(row)).join('\n') + '\n';
const readLines = async <Row>(path: string): Promise<Row[]> =>
  (await readFile(path, 'utf8')).split('\n').filter((line) => line !== '').map((line) => JSON.parse(line) as Row);

export async function main(argv: readonly string[]): Promise<string> {
  const { positionals: [command], values } = parseArgs({
    args: [...argv], allowPositionals: true, strict: true,
    options: {
      answers: { type: 'string' },
      causes: { type: 'boolean', default: false },
      batch: { type: 'string', default: '10' },
      decks: { type: 'string', default: 'beta-air,beta-earth' },
      engine: { type: 'string' },
      'faulty-engine': { type: 'string' },
      manifest: { type: 'string' },
      out: { type: 'string' },
      'per-mistake': { type: 'string', default: '2' },
      real: { type: 'string', default: '40' },
      rulings: { type: 'string' },
      seeds: { type: 'string', default: '10' },
      workers: { type: 'string', default: '4' },
    },
  });
  if (values.out === undefined) throw new Error('--out names the folder for this graded set');
  const out = resolve(values.out);
  const whole = (name: 'batch' | 'per-mistake' | 'real' | 'seeds' | 'workers', least: number): number => {
    const value = Number(values[name]);
    if (!/^\d+$/u.test(values[name]) || !Number.isSafeInteger(value) || value < least) {
      throw new Error(`--${name} must be a whole number, at least ${least}`);
    }
    return value;
  };
  if (command === 'build') {
    const [seeds, perMistake, realMoves, workers, batch] = [whole('seeds', 1), whole('per-mistake', 0), whole('real', 0),
      whole('workers', 1), whole('batch', 1)];
    if (values.manifest === undefined) await requirePrivate(out);
    if ((await readdir(out).catch(() => [])).length > 0) throw new Error('--out must name a new or empty folder');
    if (values.engine === undefined || (values['faulty-engine'] === undefined && perMistake !== 0)) {
      throw new Error('build needs --engine and, unless --per-mistake is 0, --faulty-engine');
    }
    let games: readonly GameInput[];
    let bookFor: (game: GameInput) => ReadonlyMap<string, CardInfo>;
    if (values.manifest === undefined) {
      const loaded = await privateGames(values.decks.split(','), seeds, values.rulings);
      games = loaded.games;
      bookFor = () => loaded.book;
    } else {
      const manifests = await readLines<GameManifest>(values.manifest);
      games = manifests.map((manifest, index) => ({ game: `public-${index + 1}`, manifest }));
      bookFor = ({ manifest }) => publicBook(manifest);
    }
    const set = await buildGradedSet({
      bookFor, engine: resolve(values.engine), explained: values.causes, faultyEngine: resolve(values['faulty-engine'] ?? values.engine), games,
      perMistake, realMoves, seed: 20261231, workers,
    });
    await mkdir(resolve(out, 'prompts'), { recursive: true });
    await writeFile(resolve(out, 'packets.jsonl'), lines(set.packets), { mode: 0o600 });
    await writeFile(resolve(out, 'key.jsonl'), lines(set.key), { mode: 0o600 });
    await writeFile(resolve(out, 'answer-schema.json'), JSON.stringify(ANSWER_SCHEMA), { mode: 0o600 });
    for (let index = 0; index < set.packets.length; index += batch) {
      await writeFile(resolve(out, 'prompts', `${String(index / batch + 1).padStart(2, '0')}.md`),
        promptFor(set.packets.slice(index, index + batch)), { mode: 0o600 });
    }
    return JSON.stringify({
      games: games.length, movesPlayed: set.moves, graded: set.key.length,
      broken: set.key.filter(({ expected }) => expected === 'broken').length,
      mistakesThatNeverShowed: set.unseen,
      rightRuleNotOffered: set.key.filter(({ ruleListed }) => !ruleListed).map(({ id, mistake }) => ({ id, mistake })),
      characters: set.packets.map(packetText).join('').length,
    }, null, 1);
  }
  if (command === 'score') {
    if (values.answers === undefined) throw new Error('score needs --answers, one JSON answer per line');
    return JSON.stringify(scoreAnswers(await readLines<KeyRow>(resolve(out, 'key.jsonl')),
      await readLines<Answer>(values.answers)), null, 1);
  }
  if (command === 'jev-requests') {
    const requests = jevRequests(await readLines<MovePacket>(resolve(out, 'packets.jsonl')), READING);
    const text = lines(requests);
    await writeFile(resolve(out, 'jev-requests.jsonl'), text, { mode: 0o600 });
    return JSON.stringify({ nothingSent: true, requests: requests.length, characters: text.length,
      questions: requests.reduce((total, { body }) => total + Object.keys(body.questions).length, 0),
      largestRequest: Math.max(...requests.map(({ body }) => JSON.stringify(body).length)) }, null, 1);
  }
  if (command === 'jev-score') {
    if (values.answers === undefined) throw new Error('jev-score needs --answers, one line of rule scores per move');
    const key = await readLines<KeyRow>(resolve(out, 'key.jsonl'));
    const rows = await readLines<JevScores>(values.answers);
    return JSON.stringify(Object.fromEntries([0.3, 0.5, 0.7, 0.9].map((threshold) =>
      [threshold, scoreAnswers(key, jevAnswers(rows, threshold))])), null, 1);
  }
  throw new Error('use: run-move-check.ts build|score|jev-requests|jev-score --out <folder>');
}

if (process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main(process.argv.slice(2)).then((text) => process.stdout.write(text + '\n')).catch((error: unknown) => {
    process.stderr.write(`${error instanceof Error ? error.message : 'move check failed'}\n`);
    process.exitCode = 1;
  });
}
