import { spawn } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { identityHash } from '../authority/hash.ts';
import { loadPrivateCardRevision, loadPrivateCardSnapshot, type PrivateCardSnapshot } from '../authority/private-cards.ts';
import { readBoundedWithinAuthorityRoot, resolveWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import {
  createGameManifest,
  tokenDependencies,
  type GameDeckSpec,
  type GameManifest,
} from '../engine/game.ts';
import { createCardNameIndex, lookupListedName } from '../ingestion/card-name-index.ts';
import { carryReviewedCards, loadConvertedCards, parseOfficialDetails } from '../ingestion/converted-cards.ts';
import { buildPresetCardPool, type PresetCardBinding } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';
import { RustSessionClient } from '../engine/rust-engine.ts';
import {
  finishedWinner,
  newDeckEvidence,
  playCoverageGame,
  type CoverageGame,
  type CoverageTally,
  type DeckEvidence,
} from '../simulator/card-coverage.ts';
import { loadPrivateScenarioCatalog } from './run-private-game-check.ts';
import {
  BETA_STARTER_IDS,
  STARTER_DECK_LISTS,
  type StarterDeckId,
  type StarterDeckList,
} from './starter-deck-presets.ts';
import { fillWithStandIns, TEST_DECK_NOTE, type StandIn } from './starter-test-decks.ts';

const REPOSITORY_ROOT = resolve(import.meta.dirname, '..', '..');
const MAX_BATCH_JOBS = 256;
const MAX_SEEDS = 10_000;
/** A full batch reports well under 1 MiB, so more than this means a broken child process. */
const MAX_PROCESS_OUTPUT_BYTES = 64 * 1_048_576;
const DEFAULT_BATCH_MINUTES = 60;
/** The native session refuses its thousandth request. */
const COVERAGE_ACTION_LIMIT = 900;

type Pool = ReadonlyMap<string, PresetCardBinding>;
/** Card name to the engine pieces it still needs. Private planning data, never a rule source. */
export type MissingPieces = Readonly<Record<string, readonly string[]>>;

export type MissingCard = Readonly<{
  copies: number;
  name: string;
  pieces: readonly string[];
  reason: 'not-in-card-snapshot' | 'ambiguous-name' | 'no-binding' | 'token-without-binding';
}>;

export type ResolvedStarterDeck = Readonly<{
  id: string;
  label: string;
  distinctCards: number;
  missing: readonly MissingCard[];
  /** Every card and token that has a binding, whether or not the whole deck does. */
  loaded: ReadonlySet<string>;
  /** Absent whenever any card is missing: a deck is never played with cards left out. */
  spec: GameDeckSpec | null;
}>;

export type GameJob = Readonly<{ manifest: GameManifest; north: string; seed: number; south: string }>;

export type GameReport = Readonly<{
  acceptedActionCount: number;
  replayVerified: boolean;
  terminal: Readonly<{ loser: 'north' | 'south'; status: 'finished'; winner: 'north' | 'south' }>
    | Readonly<{ result: 'draw'; status: 'finished' }>;
  turnCount: number;
}>;

export type BatchOutcome =
  | Readonly<{ ok: true; reports: readonly GameReport[] }>
  | Readonly<{ ok: false; error: string }>;

export type GameStop = Readonly<{
  /** The card whose action, or the choice following it, stopped the game. Only the coverage player can name it. */
  card?: string | null;
  kind: 'unsupported-mechanic' | 'unsupported-card-fact' | 'action-limit' | 'engine-error';
  north: string;
  reason: string;
  seed: number;
  south: string;
}>;

type Finished = Readonly<{
  acceptedActionCount: number;
  job: GameJob;
  turnCount?: number;
  winner: 'north' | 'south' | null;
}>;
/** A failure that did not come back when its games were played again. Names every game it may have been. */
export type BatchFailure = Readonly<{
  games: readonly Pick<GameJob, 'north' | 'seed' | 'south'>[];
  kind: GameStop['kind'];
  reason: string;
}>;
type Played = Readonly<{
  batchFailures: readonly BatchFailure[];
  finished: readonly Finished[];
  stops: readonly GameStop[];
}>;

export function resolveStarterDeck(
  id: string,
  list: StarterDeckList,
  authority: PrivateCardSnapshot,
  pool: Pool,
  missingPieces: MissingPieces = {},
): ResolvedStarterDeck {
  const index = createCardNameIndex(authority.cards);
  const names = new Map(authority.cards.map((card) => [card.stableId, card.name]));
  const pieces = new Map(Object.entries(missingPieces));
  const missing: MissingCard[] = [];
  const miss = (name: string, copies: number, reason: MissingCard['reason']): void => {
    if (missing.some((card) => card.name === name)) return;
    missing.push({ copies, name, pieces: pieces.get(name) ?? [], reason });
  };
  const bind = (name: string, copies: number): string[] => {
    const { cards } = lookupListedName(index, name);
    const cardId = cards[0]?.stableId;
    if (cardId === undefined) miss(name, copies, 'not-in-card-snapshot');
    else if (cards.length > 1) miss(name, copies, 'ambiguous-name');
    else if (!pool.has(cardId)) miss(name, copies, 'no-binding');
    else {
      for (const token of tokenClosure([cardId], pool).missing) {
        miss(names.get(token) ?? token, 0, 'token-without-binding');
      }
      return Array<string>(copies).fill(cardId);
    }
    return [];
  };
  const [avatar] = bind(list.avatar, 1);
  const atlas = Object.entries(list.atlas).flatMap(([name, copies]) => bind(name, copies)).sort();
  const spellbook = Object.entries(list.spellbook).flatMap(([name, copies]) => bind(name, copies)).sort();
  const collection = Object.entries(list.collection ?? {}).flatMap(([name, copies]) => bind(name, copies)).sort();
  return {
    id,
    label: list.label,
    distinctCards: 1 + Object.keys(list.atlas).length + Object.keys(list.spellbook).length,
    loaded: tokenClosure([...(avatar === undefined ? [] : [avatar]), ...atlas, ...spellbook, ...collection], pool).bound,
    missing,
    spec: missing.length > 0 || avatar === undefined ? null
      : { atlas, avatar, ...(collection.length > 0 ? { collection } : {}), spellbook },
  };
}

function tokenClosure(cardIds: Iterable<string>, pool: Pool): { bound: Set<string>; missing: Set<string> } {
  const bound = new Set<string>();
  const missing = new Set<string>();
  const queue = [...cardIds];
  while (queue.length > 0) {
    const cardId = queue.pop()!;
    if (bound.has(cardId)) continue;
    const binding = pool.get(cardId);
    if (binding === undefined) {
      missing.add(cardId);
      continue;
    }
    bound.add(cardId);
    queue.push(...tokenDependencies(binding.definition));
  }
  return { bound, missing };
}

function pairingJobs(
  left: ResolvedStarterDeck,
  right: ResolvedStarterDeck,
  authority: PrivateCardSnapshot,
  pool: Pool,
  seeds: readonly number[],
): readonly GameJob[] {
  const decks = [left.spec!, right.spec!];
  const { bound, missing } = tokenClosure(
    decks.flatMap((deck) => [deck.avatar, ...deck.atlas, ...deck.spellbook, ...deck.collection ?? []]), pool);
  if (missing.size > 0) throw new Error('resolved starter deck lost a card binding');
  const cards = Object.fromEntries([...bound].map((id) => [id, pool.get(id)!.definition]));
  return seeds.flatMap((seed) => ([[left, right], [right, left]] as const).map(([north, south]) => ({
    north: north.id,
    seed,
    south: south.id,
    manifest: createGameManifest({
      authority: { contentHash: authority.authorityHash, mode: 'private-local', revisionId: authority.revisionId },
      cards,
      decks: { north: north.spec!, south: south.spec! },
      firstSeat: 'north',
      seed,
    }),
  })));
}

export function classifyStop(error: string): Pick<GameStop, 'kind' | 'reason'> {
  const mechanic = /exercised rule mechanic is not yet supported: (.+)/u.exec(error)?.[1];
  if (mechanic) return { kind: 'unsupported-mechanic', reason: mechanic.trim() };
  const fact = /manifest fact is not yet supported by Rust: (.+)/u.exec(error)?.[1];
  if (fact) return { kind: 'unsupported-card-fact', reason: fact.trim() };
  if (/did not terminate/u.test(error)) return { kind: 'action-limit', reason: 'no result within the action limit' };
  return { kind: 'engine-error', reason: error.replace(/batch job \d+ /u, 'batch job ').trim() || 'the engine failed without a message' };
}

/** The engine's output is only trusted as a result once it has the shape of a finished game. */
function checkedWinner(value: unknown): 'north' | 'south' | null {
  const row = value as Partial<GameReport> | null | undefined;
  const count = (number: unknown): boolean => Number.isSafeInteger(number) && (number as number) >= 0;
  if (typeof row?.replayVerified !== 'boolean' || !count(row.acceptedActionCount) || !count(row.turnCount)
    || row.acceptedActionCount === 0) {
    throw new Error('the engine reported a game without a valid result');
  }
  return finishedWinner(row.terminal);
}

const message = (error: unknown): string => error instanceof Error ? error.message : String(error);

/**
 * The native batch is all or nothing, so split a failing batch until each stopped game stands alone.
 * Every job ends as a finished game or a stop, and nothing thrown here loses earlier results.
 */
export async function playIsolated(
  jobs: readonly GameJob[],
  runBatch: (jobs: readonly GameJob[]) => Promise<BatchOutcome>,
): Promise<Played> {
  if (jobs.length === 0) return { batchFailures: [], finished: [], stops: [] };
  const stop = ({ north, seed, south }: GameJob, error: string): GameStop =>
    ({ ...classifyStop(error), north, seed, south });
  let outcome: BatchOutcome;
  try {
    outcome = await runBatch(jobs);
    if (outcome.ok) {
      if (!Array.isArray(outcome.reports) || outcome.reports.length !== jobs.length) {
        throw new Error('the engine did not report every game in the batch');
      }
    }
  } catch (error) {
    // The process or its output is broken, not one game, so splitting would only repeat the failure.
    return { batchFailures: [], finished: [], stops: jobs.map((job) => stop(job, message(error))) };
  }
  if (outcome.ok) {
    const finished: Finished[] = [];
    const stops: GameStop[] = [];
    for (const [index, job] of jobs.entries()) {
      const report = outcome.reports[index]!;
      try {
        const winner = checkedWinner(report);
        if (!report.replayVerified) throw new Error('the game did not replay identically');
        finished.push({ acceptedActionCount: report.acceptedActionCount, job, turnCount: report.turnCount, winner });
      } catch (error) {
        stops.push(stop(job, message(error)));
      }
    }
    return { batchFailures: [], finished, stops };
  }
  if (jobs.length === 1) return { batchFailures: [], finished: [], stops: [stop(jobs[0]!, outcome.error)] };
  const middle = Math.ceil(jobs.length / 2);
  const left = await playIsolated(jobs.slice(0, middle), runBatch);
  const right = await playIsolated(jobs.slice(middle), runBatch);
  const stops = [...left.stops, ...right.stops];
  const batchFailures = [...left.batchFailures, ...right.batchFailures];
  const cause = classifyStop(outcome.error);
  // A failure that did not come back on replay must stay visible, or a flaky engine would pass.
  const blamed = jobs[Number(/batch job (\d+)/u.exec(outcome.error)?.[1] ?? NaN)];
  const suspects = (blamed === undefined ? jobs : [blamed]).map(({ north, seed, south }) => ({ north, seed, south }));
  const later = [...stops.map((row) => ({ ...row, games: [row] })), ...batchFailures];
  const explained = later.some(({ games, kind, reason }) => kind === cause.kind && reason === cause.reason
    && games.every((game) => suspects.some(({ north, seed, south }) =>
      game.north === north && game.seed === seed && game.south === south)));
  if (!explained) batchFailures.push({ ...cause, games: suspects });
  return { batchFailures, finished: [...left.finished, ...right.finished], stops };
}

/** Plays for breadth instead of strength, sharing one tally so later games seek what earlier ones missed. */
export async function playForCoverage(
  jobs: readonly GameJob[],
  chosen: CoverageTally,
  byDeck: Map<string, DeckEvidence>,
  nameOf: (cardId: string) => string,
  startSession: () => Promise<RustSessionClient> = () => RustSessionClient.start(),
): Promise<Played> {
  const finished: Finished[] = [];
  const stops: GameStop[] = [];
  let client: RustSessionClient | undefined;
  const batchFailures: BatchFailure[] = [];
  const evidence = (deck: string): DeckEvidence => {
    const tally = byDeck.get(deck) ?? newDeckEvidence();
    byDeck.set(deck, tally);
    return tally;
  };
  try {
    for (const job of jobs) {
      const { north, seed, south } = job;
      let game: CoverageGame;
      try {
        client ??= await startSession();
        game = await playCoverageGame(client, job.manifest, {
          chosen, north: evidence(north), south: evidence(south),
        }, COVERAGE_ACTION_LIMIT);
      } catch (error) {
        // The session is no longer trustworthy. Report this game, then give the next one a fresh session.
        await client?.close();
        client = undefined;
        stops.push({
          ...classifyStop(message(error)), north, seed, south,
        });
        continue;
      }
      if (game.status === 'stopped') {
        const card = game.cardId === null ? null : nameOf(game.cardId);
        stops.push({ ...classifyStop(game.error), card, north, seed, south });
        if (game.sessionLost) {
          await client.close();
          client = undefined;
        }
      } else if (!game.replayVerified) {
        stops.push({ kind: 'engine-error', north, reason: 'the game did not replay identically', seed, south });
      } else if (game.status === 'action-limit') {
        stops.push({ ...classifyStop('did not terminate'), north, seed, south });
      } else {
        finished.push({ acceptedActionCount: game.acceptedActionCount, job, winner: game.winner });
      }
    }
  } finally {
    await client?.close();
  }
  const last = jobs.at(-1);
  if (client?.failure && last) {
    // It surfaced only after the last reply, so no later request could report it as a stop.
    const { north, seed, south } = last;
    batchFailures.push({ ...classifyStop(client.failure.message), games: [{ north, seed, south }] });
  }
  return { batchFailures, finished, stops };
}

function summarize(ids: readonly [string, string], finished: readonly Finished[]) {
  const wins: Record<string, { first: number; second: number }> = {
    [ids[0]]: { first: 0, second: 0 }, [ids[1]]: { first: 0, second: 0 },
  };
  let draws = 0;
  for (const { job, winner } of finished) {
    if (winner === null) draws += 1;
    else if (winner === 'north') wins[job.north]!.first += 1;
    else wins[job.south]!.second += 1;
  }
  const spread = (values: readonly number[]) => {
    const sorted = [...values].sort((a, b) => a - b);
    return sorted.length === 0 ? null
      : { max: sorted.at(-1)!, median: sorted[Math.floor(sorted.length / 2)]!, min: sorted[0]! };
  };
  return {
    actions: spread(finished.map(({ acceptedActionCount }) => acceptedActionCount)),
    draws,
    turns: spread(finished.flatMap(({ turnCount }) => turnCount ?? [])),
    wins,
  };
}

export async function runStarterGauntlet(input: Readonly<{
  authority: PrivateCardSnapshot;
  decks: Readonly<Record<string, StarterDeckList>>;
  missingPieces?: MissingPieces;
  pool: Pool;
  /** Absent for coverage play, which picks its own actions in a session. */
  runBatch?: (jobs: readonly GameJob[]) => Promise<BatchOutcome>;
  seeds: readonly number[];
  /** Cards whose engine data nobody has compared with their text. Every result using one says so. */
  unreviewed?: ReadonlySet<string>;
  /** Cards the converter refused, played on purpose from their older reviewed entry. */
  kept?: ReadonlySet<string>;
  /** Cards the converter's file doesn't mention, played from their reviewed entry. */
  notInFile?: ReadonlySet<string>;
  /** What differs from the card snapshot in each converted card that differs. */
  printedDifferences?: ReadonlyMap<string, readonly string[]>;
  /** Replaces each blocked deck by a labelled test deck. Such a run is only for finding bugs and never passes. */
  standIns?: boolean;
}>) {
  if (input.seeds.length === 0) throw new RangeError('a starter gauntlet needs at least one seed');
  const names = new Map(input.authority.cards.map((card) => [card.stableId, card.name]));
  const nameOf = (cardId: string): string => names.get(cardId) ?? cardId;
  const chosen: CoverageTally = new Map();
  const byDeck = new Map<string, DeckEvidence>();
  const standIns = new Map<string, readonly StandIn[]>();
  const decks = Object.entries(input.decks).map(([id, list]) => {
    const real = resolveStarterDeck(id, list, input.authority, input.pool, input.missingPieces);
    if (!input.standIns || real.spec !== null) return real;
    const filled = fillWithStandIns(list, input.authority,
      (cardId) => input.pool.has(cardId) && tokenClosure([cardId], input.pool).missing.size === 0);
    if (filled === undefined) return real;
    const test = resolveStarterDeck(`${id}-test`, filled.list, input.authority, input.pool, input.missingPieces);
    if (test.spec === null) return real;
    standIns.set(test.id, filled.standIns);
    // The report still names what the real deck lacks.
    return { ...test, distinctCards: real.distinctCards, missing: real.missing };
  });
  const pairings = [];
  for (const [index, left] of decks.entries()) {
    for (const right of decks.slice(index + 1)) {
      const blockedBy = [left, right].filter(({ spec }) => spec === null).map(({ id }) => id);
      const base = { decks: [left.id, right.id] as const };
      if (blockedBy.length > 0) {
        pairings.push({ ...base, blockedBy, status: 'blocked' as const });
        continue;
      }
      let jobs: readonly GameJob[];
      try {
        jobs = pairingJobs(left, right, input.authority, input.pool, input.seeds);
      } catch (error) {
        // Cards can each be bound and still not fit together. Other pairings keep their results.
        pairings.push({ ...base, blockedBy: [left.id, right.id], reason: message(error), status: 'blocked' as const });
        continue;
      }
      const finished: Finished[] = [];
      const stops: GameStop[] = [];
      const batchFailures: BatchFailure[] = [];
      for (let start = 0; start < jobs.length; start += MAX_BATCH_JOBS) {
        const batch = jobs.slice(start, start + MAX_BATCH_JOBS);
        const played = input.runBatch === undefined
          ? await playForCoverage(batch, chosen, byDeck, nameOf)
          : await playIsolated(batch, input.runBatch);
        finished.push(...played.finished);
        stops.push(...played.stops);
        batchFailures.push(...played.batchFailures);
      }
      pairings.push({
        ...base,
        batchFailures,
        finished: finished.length,
        /** Every scheduled game is either finished or listed as a stop, including one refused at setup. */
        scheduled: jobs.length,
        status: 'attempted' as const,
        stops,
        ...summarize(base.decks, finished),
      });
    }
  }
  const byPiece = new Map<string, Set<string>>();
  for (const { missing } of decks) {
    for (const { name, pieces } of missing) {
      for (const piece of pieces) byPiece.set(piece, (byPiece.get(piece) ?? new Set()).add(name));
    }
  }
  const coverage = input.runBatch !== undefined ? undefined
    : decks.filter(({ spec }) => spec !== null).map(({ id, spec }) => {
      const cardIds = [...new Set([...spec!.atlas, ...spec!.spellbook])];
      const { plays, uses } = byDeck.get(id) ?? newDeckEvidence();
      return {
        deck: id,
        neverPlayed: cardIds.filter((cardId) => !plays.get(cardId)).map(nameOf).sort(),
        plays: Object.fromEntries(cardIds.map((cardId) => [nameOf(cardId), plays.get(cardId) ?? 0])),
        uses: Object.fromEntries([spec!.avatar, ...cardIds].map((cardId) =>
          [nameOf(cardId), Object.fromEntries(uses.get(cardId) ?? [])])),
      };
    });
  const cardsIn = (loaded: ReadonlySet<string>, marked: ReadonlySet<string> | undefined): readonly string[] =>
    [...loaded].filter((cardId) => marked?.has(cardId)).map(nameOf).sort();
  return {
    cardData: decks.some(({ loaded }) => cardsIn(loaded, input.unreviewed).length > 0 || cardsIn(loaded, input.kept).length > 0)
      ? 'includes-unreviewed-cards' as const : 'reviewed-cards-only' as const,
    classification: standIns.size > 0 ? 'test_decks_not_the_real_decks' as const
      : 'unranked_partial_rules_unverified_authority' as const,
    ...(standIns.size > 0 ? { testDecks: { ids: [...standIns.keys()], note: TEST_DECK_NOTE } } : {}),
    ...(coverage === undefined ? {} : { coverage }),
    decks: decks.map(({ distinctCards, id, label, loaded, missing }) => ({
      allCardsBound: missing.length === 0, distinctCards, id, label, missing,
      ...(standIns.has(id) ? { standIns: standIns.get(id)! } : {}),
      ...(input.notInFile === undefined ? {} : { notInConvertedFile: cardsIn(loaded, input.notInFile) }),
      printedDifferences: Object.fromEntries([...(input.printedDifferences ?? [])]
        .filter(([cardId]) => loaded.has(cardId)).map(([cardId, fields]) => [nameOf(cardId), fields])),
      refusedButKept: cardsIn(loaded, input.kept), unreviewedCards: cardsIn(loaded, input.unreviewed),
    })),
    missingPieces: [...byPiece].map(([piece, cards]) => ({ cards: [...cards].sort(), piece }))
      .sort((a, b) => b.cards.length - a.cards.length || (a.piece < b.piece ? -1 : 1)),
    pairings,
    /** Every pairing of real decks ran, every scheduled game finished and replayed, and coverage play used every card. */
    passed: pairings.length > 0 && standIns.size === 0
      && pairings.every((row) => row.status === 'attempted' && row.finished === row.scheduled
        && row.batchFailures.length === 0)
      && (coverage ?? []).every(({ neverPlayed }) => neverPlayed.length === 0),
    schemaVersion: 1 as const,
    seedCount: input.seeds.length,
  };
}

function policy(manifest: GameManifest, deckId: string, behaviorVersion: number): JsonValue {
  const body = {
    authorityHash: manifest.authority.contentHash,
    deckId,
    engineVersion: manifest.engineVersion,
    generation: 0,
    observationVersion: 'seat-observation-v1',
    policyBehaviorVersion: behaviorVersion,
    schemaVersion: 1,
    selector: {
      atlasReserve: 3,
      featurePriority: [
        'keep-mulligan', 'play-site', 'summon-minion', 'preferred-draw', 'powered-movement',
        'beneficial-tactic', 'move-toward-enemy', 'end-turn', 'canonical-fallback',
      ],
    },
    tieBreak: 'canonical-action-order-v1',
  } as const;
  return { ...body, policyId: identityHash(body as unknown as JsonValue) } as JsonValue;
}

function deckIdentity(deck: GameDeckSpec): string {
  const rows = (ids: readonly string[]) => [...new Set(ids)].sort()
    .map((cardId) => ({ cardId, copies: ids.filter((id) => id === cardId).length }));
  return identityHash({
    deck: {
      atlas: rows(deck.atlas), avatar: deck.avatar, spellbook: rows(deck.spellbook),
      ...(deck.collection === undefined ? {} : { collection: rows(deck.collection) }),
    },
    formatId: 'format:modeled-constructed-v1',
  } as unknown as JsonValue);
}

export async function runProcess(
  command: string,
  args: readonly string[],
  input: string,
  limits: Readonly<{ milliseconds?: number; outputBytes?: number }> = {},
) {
  const maxOutputBytes = limits.outputBytes ?? MAX_PROCESS_OUTPUT_BYTES;
  const milliseconds = limits.milliseconds ?? DEFAULT_BATCH_MINUTES * 60_000;
  const child = spawn(command, [...args], { cwd: REPOSITORY_ROOT, stdio: ['pipe', 'pipe', 'pipe'] });
  const stdout: Buffer[] = [];
  const stderr: Buffer[] = [];
  let bytes = 0;
  let expired = false;
  const abandon = (): void => {
    child.stdout.destroy();
    child.stderr.destroy();
    child.kill('SIGKILL');
  };
  const deadline = setTimeout(() => {
    expired = true;
    abandon();
  }, milliseconds);
  const collect = (chunks: Buffer[]) => (chunk: Buffer): void => {
    bytes += chunk.length;
    if (bytes <= maxOutputBytes) {
      chunks.push(chunk);
      return;
    }
    abandon();
  };
  child.stdout.on('data', collect(stdout));
  child.stderr.on('data', collect(stderr));
  child.stdin.on('error', () => { /* The exit code and stderr carry the failure. */ });
  child.stdin.end(input);
  const { code, signal } = await new Promise<{ code: number | null; signal: string | null }>((done, fail) => {
    child.once('error', fail);
    child.once('close', (status, name) => done({ code: status, signal: name }));
  }).finally(() => clearTimeout(deadline));
  if (expired) throw new Error(`${command} did not finish within ${milliseconds / 60_000} minutes`);
  if (bytes > maxOutputBytes) throw new Error(`${command} wrote more than ${maxOutputBytes} bytes`);
  if (signal !== null) {
    const said = Buffer.concat(stderr).toString('utf8').trim();
    throw new Error(`${command} was ended by ${signal}${said ? `: ${said}` : ''}`);
  }
  return { code, stderr: Buffer.concat(stderr).toString('utf8'), stdout: Buffer.concat(stdout).toString('utf8') };
}

/** Reads the engine's batch output, which must answer exactly the games asked for, in order. */
export function parseBatchReports(text: string, jobs: readonly GameJob[]): readonly GameReport[] {
  // A repeated key could overwrite a failure with a success, so it is refused.
  const rows: unknown = parseJsonWithDuplicateKeyCheck(text);
  if (!Array.isArray(rows) || rows.length !== jobs.length) {
    throw new Error('the engine did not report every game in the batch');
  }
  return (rows as readonly (Readonly<{ jobIndex: number; manifestId: string; report: GameReport }> | null)[])
    .map((row, index) => {
      if (row?.jobIndex !== index || row.manifestId !== jobs[index]!.manifest.manifestId) {
        throw new Error('starter gauntlet results do not match the declared games');
      }
      return row.report;
    });
}

/** Keeps the engine's own message, which `runGameBatch` hides, so each stop names its cause. */
export function rustBatchRunner(workers: number, behaviorVersion: number, batchMinutes = DEFAULT_BATCH_MINUTES) {
  const cargo = ['--release', '--locked', '--quiet', '-p', 'sorcery-engine', '--bin', 'sorcery-engine'];
  let built: Promise<void> | undefined;
  return async (jobs: readonly GameJob[]): Promise<BatchOutcome> => {
    built ??= runProcess('cargo', ['build', ...cargo], '').then(({ code, stderr }) => {
      if (code !== 0) throw new Error(`engine build failed: ${stderr.trim()}`);
    });
    await built;
    // Each manifest is canonical on its own. The envelope can exceed the limits meant for stored records.
    const request = JSON.stringify({
      jobs: jobs.map(({ manifest }) => {
        const northDeckId = deckIdentity(manifest.decks.north);
        const southDeckId = deckIdentity(manifest.decks.south);
        return {
          manifestJson: canonicalJson(manifest as unknown as JsonValue),
          northDeckId,
          northPolicy: policy(manifest, northDeckId, behaviorVersion),
          southDeckId,
          southPolicy: policy(manifest, southDeckId, behaviorVersion),
        };
      }),
      schemaVersion: 1,
      workers,
    });
    const result = await runProcess('cargo', ['run', ...cargo, '--', 'batch-json'], request + '\n',
      { milliseconds: batchMinutes * 60_000 });
    if (result.code !== 0) {
      // The engine reports its own errors with code 2. Any other code is worth naming beside its message.
      const said = result.stderr.trim();
      const status = `the engine exited with code ${result.code}`;
      return { error: said === '' ? status : result.code === 2 ? said : `${status}: ${said}`, ok: false };
    }
    return { ok: true, reports: parseBatchReports(result.stdout, jobs) };
  };
}

function parseMissingPieces(value: JsonValue): MissingPieces {
  if (typeof value !== 'object' || value === null || Array.isArray(value)
    || Object.values(value).some((row) => !Array.isArray(row) || row.some((piece) => typeof piece !== 'string'))) {
    throw new TypeError('--pieces must be a JSON object of card name to a list of piece names');
  }
  return value as unknown as MissingPieces;
}

function integer(raw: string, flag: string, maximum: number): number {
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 1 || value > maximum) {
    throw new RangeError(`${flag} must be an integer from 1 through ${maximum}`);
  }
  return value;
}

export async function main(argv: readonly string[]): Promise<string> {
  const { values } = parseArgs({
    args: [...argv],
    allowPositionals: false,
    strict: true,
    options: {
      'card-snapshot': { type: 'string' },
      'batch-minutes': { type: 'string', default: String(DEFAULT_BATCH_MINUTES) },
      converted: { type: 'string' },
      'allow-printed-difference': { type: 'string', multiple: true },
      'keep-reviewed': { type: 'string', multiple: true },
      decks: { type: 'string', default: BETA_STARTER_IDS.join(',') },
      'official-details': { type: 'string' },
      'output-id': { type: 'string' },
      pieces: { type: 'string' },
      player: { type: 'string', default: 'baseline' },
      policy: { type: 'string', default: '2' },
      seeds: { type: 'string', default: '20' },
      'stand-ins': { type: 'boolean', default: false },
      workers: { type: 'string', default: '2' },
    },
  });
  const ids = values.decks.split(',');
  if (ids.length < 2 || new Set(ids).size !== ids.length || ids.some((id) => !Object.hasOwn(STARTER_DECK_LISTS, id))) {
    throw new RangeError(`--decks takes two or more of: ${Object.keys(STARTER_DECK_LISTS).join(', ')}`);
  }
  const outputId = values['output-id'];
  if (outputId !== undefined && !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/u.test(outputId)) {
    throw new TypeError('--output-id must be a single path segment starting with a letter or digit');
  }
  const seedCount = integer(values.seeds, '--seeds', MAX_SEEDS);
  if (values.player !== 'baseline' && values.player !== 'coverage') {
    throw new RangeError('--player must be baseline or coverage');
  }
  const runBatch = rustBatchRunner(integer(values.workers, '--workers', 64), integer(values.policy, '--policy', 3),
    integer(values['batch-minutes'], '--batch-minutes', 1_440));

  const authorityRoot = resolve(REPOSITORY_ROOT, '.local', 'authority');
  let missingPieces: MissingPieces = {};
  if (values.pieces !== undefined) {
    const read = await readBoundedWithinAuthorityRoot(authorityRoot, values.pieces, 1_048_576);
    if (read.status !== 'ok') throw new Error('--pieces must be a private JSON file of at most 1 MiB');
    missingPieces = parseMissingPieces(parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')));
  }
  const installed = await loadPrivateCardSnapshot(
    resolve(authorityRoot, 'scenarios/vanilla-constructed.json'), REPOSITORY_ROOT);
  const bound = await loadReviewedCardBindings(authorityRoot, installed,
    buildPresetCardPool(installed, await loadPrivateScenarioCatalog()));
  // The reviewed cards belong to the installed snapshot. Another one gets only those that are the same in it.
  const snapshot = values['card-snapshot'];
  if (snapshot === undefined && values['official-details'] !== undefined) {
    throw new TypeError('--official-details only applies with --card-snapshot');
  }
  let officialDetails: ReturnType<typeof parseOfficialDetails> | undefined;
  if (values['official-details'] !== undefined) {
    const read = await readBoundedWithinAuthorityRoot(authorityRoot, values['official-details'], 1_048_576);
    if (read.status !== 'ok') throw new Error('--official-details must be a private JSON file of at most 1 MiB');
    officialDetails = parseOfficialDetails(parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')));
  }
  const authority = snapshot === undefined ? installed : await loadPrivateCardRevision(snapshot, REPOSITORY_ROOT);
  const reviewed = snapshot === undefined ? bound : carryReviewedCards(bound, installed, authority, officialDetails);
  const keepReviewed = values['keep-reviewed'] ?? [];
  const allowPrintedDifference = values['allow-printed-difference'] ?? [];
  if (values.converted === undefined && keepReviewed.length + allowPrintedDifference.length > 0) {
    throw new TypeError('--keep-reviewed and --allow-printed-difference only apply with --converted');
  }
  const cards = values.converted === undefined ? { pool: reviewed }
    : await loadConvertedCards(authorityRoot, values.converted, authority, reviewed, {
      allowPrintedDifference, keepReviewed, ...(officialDetails === undefined ? {} : { officialDetails }),
    });
  const report = await runStarterGauntlet({
    ...cards,
    authority,
    decks: Object.fromEntries(ids.map((id) => [id, STARTER_DECK_LISTS[id as StarterDeckId]])),
    missingPieces,
    ...(values.player === 'baseline' ? { runBatch } : {}),
    seeds: Array.from({ length: seedCount }, (_, index) => index + 1),
    standIns: values['stand-ins'],
  });
  const text = JSON.stringify(report);
  if (outputId === undefined) return text;
  await mkdir(resolve(authorityRoot, 'reports', 'starter-gauntlet'), { recursive: true });
  const directory = await resolveWithinAuthorityRoot(authorityRoot, 'reports/starter-gauntlet');
  const path = resolve(directory, `${outputId}.json`);
  await writeFile(path, text + '\n', { flag: 'wx', mode: 0o600 });
  return canonicalJson({ outputPath: relative(REPOSITORY_ROOT, path).replaceAll('\\', '/'), status: 'created' });
}

if (process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main(process.argv.slice(2)).then((line) => process.stdout.write(line + '\n')).catch((error: unknown) => {
    process.stderr.write(`${error instanceof Error ? error.message : 'starter gauntlet failed'}\n`);
    process.exitCode = 1;
  });
}
