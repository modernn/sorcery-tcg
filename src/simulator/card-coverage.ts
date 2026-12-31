import { canonicalJson, type JsonValue } from '../authority/canonical-json.ts';
import type { GameManifest } from '../engine/game.ts';
import {
  RustSessionClient,
  RustSessionRpcError,
  type RustLegalAction,
} from '../engine/rust-engine.ts';

/** How often each kind of action was taken with each card, across every game of a campaign. */
export type CoverageTally = Map<string, Map<string, number>>;

export type CoverageGame = Readonly<{
  acceptedActionCount: number;
  replayVerified: boolean;
}> & (
  | Readonly<{ status: 'finished'; winner: 'north' | 'south' | null }>
  | Readonly<{ status: 'action-limit' }>
  | Readonly<{ actionKind: string; cardId: string | null; error: string; status: 'stopped' }>
);

const PLAY_KINDS = new Set([
  'begin-chain-magic', 'cast-artifact', 'cast-aura', 'cast-magic', 'play-site', 'summon-minion',
]);

type Json = Readonly<Record<string, JsonValue>>;

function record(value: unknown): Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Json : {};
}

/** The card an action belongs to: the one it plays, or the one whose unit or ability it uses. */
export function actionCard(descriptor: Json, cardByInstance: ReadonlyMap<string, string>): string | null {
  if (typeof descriptor.cardId === 'string') return descriptor.cardId;
  for (const key of ['sourceInstanceId', 'sourceSiteInstanceId', 'artifactInstanceId', 'minionInstanceId',
    'shooterInstanceId', 'unitInstanceId']) {
    const instance = descriptor[key];
    if (typeof instance === 'string') return cardByInstance.get(instance) ?? null;
  }
  return null;
}

/** Small seeded generator so that a campaign replays exactly. */
function generator(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let value = Math.imul(state ^ (state >>> 15), state | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return ((value ^ (value >>> 14)) >>> 0) / 4_294_967_296;
  };
}

const count = (tally: CoverageTally, cardId: string, kind: string): number => tally.get(cardId)?.get(kind) ?? 0;

/** Takes the least-used thing available, so rare cards and abilities come up as soon as they are legal. */
export function chooseCoverageAction(
  actions: readonly RustLegalAction[],
  tally: CoverageTally,
  cardByInstance: ReadonlyMap<string, string>,
  random: () => number,
): RustLegalAction {
  let best: RustLegalAction[] = [];
  let bestScore = Infinity;
  for (const action of actions) {
    const kind = String(action.descriptor.kind);
    const used = count(tally, actionCard(action.descriptor, cardByInstance) ?? '', kind);
    // An unplayed card always comes first; other uses follow in order of how often they happened.
    const score = PLAY_KINDS.has(kind) && used === 0 ? -1 : used;
    if (score < bestScore) {
      best = [];
      bestScore = score;
    }
    if (score === bestScore) best.push(action);
  }
  const chosen = best[Math.floor(random() * best.length)];
  if (chosen === undefined) throw new Error('coverage player needs at least one legal action');
  return chosen;
}

function learnInstances(value: JsonValue, cardByInstance: Map<string, string>): void {
  if (Array.isArray(value)) {
    for (const item of value) learnInstances(item, cardByInstance);
  } else if (typeof value === 'object' && value !== null) {
    const row = value as Json;
    if (typeof row.instanceId === 'string' && typeof row.cardId === 'string') {
      cardByInstance.set(row.instanceId, row.cardId);
    }
    for (const item of Object.values(row)) learnInstances(item, cardByInstance);
  }
}

/** Plays one game through engine-issued actions only. The tally carries over to the next game. */
export async function playCoverageGame(
  client: RustSessionClient,
  manifest: GameManifest,
  tally: CoverageTally,
  maxActions: number,
): Promise<CoverageGame> {
  await client.newSession(canonicalJson(manifest as unknown as JsonValue));
  const random = generator(manifest.seed);
  const cardByInstance = new Map<string, string>();
  for (let accepted = 0; ; accepted += 1) {
    const view = record((await client.publicView('north')).view);
    learnInstances(view, cardByInstance);
    const terminal = record(view.terminal);
    if (terminal.status === 'finished') {
      const winner = terminal.winner === 'north' || terminal.winner === 'south' ? terminal.winner : null;
      return { acceptedActionCount: accepted, replayVerified: await client.verifyReplay(), status: 'finished', winner };
    }
    if (accepted >= maxActions) {
      return { acceptedActionCount: accepted, replayVerified: await client.verifyReplay(), status: 'action-limit' };
    }
    const seat = view.decisionSeat === 'south' ? 'south' : 'north';
    const action = chooseCoverageAction(await client.legalActions(seat), tally, cardByInstance, random);
    const cardId = actionCard(action.descriptor, cardByInstance);
    const actionKind = String(action.descriptor.kind);
    try {
      const step = await client.step({ actionId: action.actionId, seat, stateVersion: action.stateVersion });
      if (!step.accepted) throw new Error('the engine rejected an action it had issued');
    } catch (error) {
      if (!(error instanceof RustSessionRpcError)) throw error;
      return {
        acceptedActionCount: accepted, actionKind, cardId, error: error.message, replayVerified: false, status: 'stopped',
      };
    }
    const kinds = tally.get(cardId ?? '') ?? new Map<string, number>();
    tally.set(cardId ?? '', kinds.set(actionKind, (kinds.get(actionKind) ?? 0) + 1));
  }
}

/** How many times each card was played from hand, zero included. */
export function timesPlayed(tally: CoverageTally, cardId: string): number {
  return [...tally.get(cardId) ?? []].reduce((sum, [kind, uses]) => PLAY_KINDS.has(kind) ? sum + uses : sum, 0);
}
