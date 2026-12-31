import { canonicalJson, type JsonValue } from '../authority/canonical-json.ts';
import type { GameManifest } from '../engine/game.ts';
import { SessionChain } from '../engine/session-chain.ts';
import {
  RustSessionClient,
  RustSessionRpcError,
  type RustLegalAction,
} from '../engine/rust-engine.ts';

/** How often each thing was done with each card. */
export type CoverageTally = Map<string, Map<string, number>>;

/**
 * What one deck did. `plays` counts cards that really left their owner's hand or atlas, from engine
 * events alone. `uses` counts the actions taken with each card, and never stands in for a play.
 */
export type DeckEvidence = Readonly<{ plays: Map<string, number>; uses: CoverageTally }>;

/** `chosen` steers play across a whole campaign; `north` and `south` are evidence for the two decks. */
export type CoverageTallies = Readonly<{ chosen: CoverageTally; north: DeckEvidence; south: DeckEvidence }>;

export const newDeckEvidence = (): DeckEvidence => ({ plays: new Map(), uses: new Map() });

export type CoverageGame = Readonly<{
  acceptedActionCount: number;
  replayVerified: boolean;
}> & (
  | Readonly<{ status: 'finished'; winner: 'north' | 'south' | null }>
  | Readonly<{ status: 'action-limit' }>
  | Readonly<{ cardId: string | null; error: string; sessionLost: boolean; status: 'stopped' }>
);

const PLAY_KINDS = new Set([
  'begin-chain-magic', 'cast-artifact', 'cast-aura', 'cast-magic', 'play-site', 'summon-minion',
]);

const PLAY_EVENTS = new Set([
  'artifact-conjured', 'aura-conjured', 'magic-cast', 'minion-summoned', 'site-played',
]);
/** Decisions that name no card and do not continue anyone's effect. */
/** Abilities of the Avatar whose actions do not say so. */
const AVATAR_KINDS = new Set(['draw-site', 'draw-spell', 'replace-rubble-with-top-atlas-site']);
const TURN_KINDS = new Set(['draw', 'end-turn', 'mulligan']);

type Json = Readonly<Record<string, JsonValue>>;

function record(value: unknown): Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Json : {};
}

/** The card an action belongs to: the one it plays, or the one whose unit or ability it uses. */
export function actionCard(descriptor: Json, cardByInstance: ReadonlyMap<string, string>): string | null {
  if (typeof descriptor.cardId === 'string') return descriptor.cardId;
  for (const key of ['sourceInstanceId', 'sourceSiteInstanceId', 'artifactInstanceId', 'minionInstanceId',
    'shooterInstanceId', 'auraInstanceId', 'unitInstanceId']) {
    const instance = descriptor[key];
    if (typeof instance === 'string') return cardByInstance.get(instance) ?? null;
  }
  // Picking up and dropping artifacts names the unit doing it as a nested reference.
  const { instanceId } = record(descriptor.unit);
  return typeof instanceId === 'string' ? cardByInstance.get(instanceId) ?? null : null;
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

function add(tally: CoverageTally, cardId: string, kind: string): void {
  const kinds = tally.get(cardId) ?? new Map<string, number>();
  tally.set(cardId, kinds.set(kind, (kinds.get(kind) ?? 0) + 1));
}

/**
 * Staged and deferred actions are accepted before the card is played, so only events are evidence.
 * Returns the last card played, which any follow-up choice continues even if its action named no card.
 */
export function recordPlays(
  receipt: Readonly<{ events: readonly Readonly<{ payload: JsonValue; type: string }>[] }>,
  tallies: Omit<CoverageTallies, 'chosen'>,
): string | null {
  let last: string | null = null;
  for (const event of receipt.events) {
    const payload = record(event.payload);
    // A source marks a token, or a minion raised by another card, rather than a card being played.
    if (PLAY_EVENTS.has(event.type) && payload.sourceInstanceId === undefined
      && typeof payload.cardId === 'string' && (payload.seat === 'north' || payload.seat === 'south')) {
      const { plays } = tallies[payload.seat];
      plays.set(payload.cardId, (plays.get(payload.cardId) ?? 0) + 1);
      last = payload.cardId;
    }
  }
  return last;
}

/** Whose card an accepted action uses, and which deck gets the credit. */
export function attributeAction(
  action: Pick<RustLegalAction, 'descriptor' | 'seat'>,
  view: Json,
  cardByInstance: ReadonlyMap<string, string>,
  lastCard: string | null,
): Readonly<{ cardId: string | null; deckSeat: 'north' | 'south'; named: string | null }> {
  const named = actionCard(action.descriptor, cardByInstance);
  // An unnamed choice belongs to the attacker during combat, otherwise to the card used just before it.
  const attacker = record(record(view.pendingCombat).attacker).instanceId;
  const continued = typeof attacker === 'string' ? cardByInstance.get(attacker) ?? null : lastCard;
  // On a controlled turn the controller acts, but the cards belong to the seat being played.
  const deckSeat = view.decisionSeat === 'north' || view.decisionSeat === 'south' ? view.decisionSeat : action.seat;
  const kind = String(action.descriptor.kind);
  const avatar = record(record(record(view.players)[deckSeat]).avatar).cardId;
  const unnamed = AVATAR_KINDS.has(kind) && typeof avatar === 'string' ? avatar
    : TURN_KINDS.has(kind) ? null : continued;
  return { cardId: named ?? unnamed, deckSeat, named };
}

/** The winner of a finished game, or null for a draw. Any other shape is refused, not guessed at. */
export function finishedWinner(value: unknown): 'north' | 'south' | null {
  const { loser, result, status, winner } = record(value);
  if (status === 'finished') {
    if (result === undefined && ((winner === 'north' && loser === 'south') || (winner === 'south' && loser === 'north'))) {
      return winner;
    }
    if (result === 'draw' && winner === undefined && loser === undefined) return null;
  }
  throw new Error('the engine reported a game without a valid result');
}

/** Plays one game through engine-issued actions only. The tallies carry over to the next game. */
export async function playCoverageGame(
  client: RustSessionClient,
  manifest: GameManifest,
  tallies: CoverageTallies,
  maxActions: number,
): Promise<CoverageGame> {
  // A session left on another game would hand its result to this one, so every reply is linked to the last.
  const chain = new SessionChain(manifest, await client.newSession(canonicalJson(manifest as unknown as JsonValue)));
  const random = generator(manifest.seed);
  const cardByInstance = new Map<string, string>();
  let accepted = 0;
  /** The card in use, kept for a stop anywhere from its action to the next decision. */
  let card: string | null = null;
  try {
    for (; ; accepted += 1) {
      const view = chain.view(await client.publicView('north'), 'north');
      learnInstances(view, cardByInstance);
      const over = record(view.terminal).status === 'finished';
      if (over || accepted >= maxActions) {
        card = null;
        const winner = over ? finishedWinner(view.terminal) : null;
        const replayVerified = await client.verifyReplay();
        return over ? { acceptedActionCount: accepted, replayVerified, status: 'finished', winner }
          : { acceptedActionCount: accepted, replayVerified, status: 'action-limit' };
      }
      // One player can control the other's turn, so ask who holds the actions instead of trusting the view.
      const north = await client.legalActions('north');
      const actions = north.length > 0 ? north : await client.legalActions('south');
      const action = chooseCoverageAction(actions, tallies.chosen, cardByInstance, random);
      chain.action(action);
      const { cardId, deckSeat, named } = attributeAction(action, view, cardByInstance, card);
      card = cardId;
      const step = await client.step({
        actionId: action.actionId, seat: action.seat, stateVersion: action.stateVersion,
      });
      card = recordPlays(chain.advance(action, step), tallies) ?? cardId;
      const kind = String(action.descriptor.kind);
      add(tallies.chosen, named ?? '', kind);
      if (named !== null) add(tallies[deckSeat].uses, named, kind);
    }
  } catch (error) {
    return {
      acceptedActionCount: accepted,
      cardId: card,
      error: error instanceof Error ? error.message : String(error),
      replayVerified: false,
      // Anything but a refusal in the protocol leaves the session in an unknown state.
      sessionLost: !(error instanceof RustSessionRpcError),
      status: 'stopped',
    };
  }
}

