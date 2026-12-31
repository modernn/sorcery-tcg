import { z } from 'zod';

import { parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { assertOfficialDetailsCovered, type PrivateCardSnapshot } from '../authority/private-cards.ts';
import type { NormalizedCard } from '../authority/schemas.ts';
import { readBoundedWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { validateCardDefinition, type GameCardDefinition } from '../engine/game.ts';
import { assertPrintedCardFacts, type PresetCardBinding } from './preset-card-pool.ts';

const identity = { cardId: z.string().min(1).max(256), name: z.string().min(1).max(256) };
/** The file the card converter writes. */
const convertedCardsSchema = z.object({
  schemaVersion: z.literal(1),
  status: z.literal('unreviewed'),
  cards: z.array(z.object({ ...identity, facts: z.record(z.string(), z.unknown()) })).max(10_000),
  refused: z.array(z.object(identity)).max(10_000),
});

/** What the person running the games asked for by exact card name. */
export type ConvertedCardChoices = Readonly<{
  /** Refused cards to play from their older reviewed entry. */
  keepReviewed?: readonly string[];
  /** Converted cards whose printed numbers may differ from the snapshot, as after a newer printing. */
  allowPrintedDifference?: readonly string[];
}>;

export type PoolWithUnreviewed = Readonly<{
  pool: ReadonlyMap<string, PresetCardBinding>;
  /** Cards whose engine data nobody has compared with their text. */
  unreviewed: ReadonlySet<string>;
  /** Refused cards that were asked for by name, and so still use their older reviewed entry. */
  kept: ReadonlySet<string>;
  /** Converted cards that were asked for by name although their printed facts differ from the snapshot. */
  printedDifferences: ReadonlySet<string>;
  /** Cards the file doesn't mention. They still use their reviewed entry. */
  notInFile: ReadonlySet<string>;
}>;

/** The snapshot can leave out a subtype or element, so a converted card may add one but never drop or change one. */
function assertPrintedFacts(source: NormalizedCard, definition: GameCardDefinition): void {
  assertPrintedCardFacts(source, definition, 'converted card');
  const differs = (field: string): never => {
    throw new Error(`converted card differs from source ${field}: ${source.stableId}`);
  };
  const facts = definition as unknown as Readonly<Record<string, JsonValue>>;
  if (definition.cardType === 'minion' || definition.cardType === 'site') {
    if ((facts.ordinary === true) !== (source.rarity === 'ordinary')) differs('ordinary');
  }
  if (definition.cardType !== 'minion' && definition.cardType !== 'artifact') return;
  for (const field of ['subtypes', 'elements'] as const) {
    const given: readonly string[] | undefined = definition[field];
    if (given !== undefined && source[field].some((value) => !given.includes(value))) differs(field);
  }
  if (definition.cardType !== 'minion') return;
  for (const [flag, name] of [['mortal', 'Mortal'], ['undead', 'Undead'], ['demon', 'Demon']] as const) {
    if (source.subtypes.includes(name) && !(definition.subtypes?.includes(name) ?? facts[flag] === true)) differs(flag);
  }
}

/**
 * Lays converted cards over the reviewed ones. A converted card replaces a reviewed one and is then unreviewed.
 * A refused card loses its reviewed entry, which may be older than the data that was refused, unless it is
 * asked for by name.
 */
export function mergeConvertedCards(
  input: unknown,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  { allowPrintedDifference = [], keepReviewed = [] }: ConvertedCardChoices = {},
): PoolWithUnreviewed {
  const sources = new Map(authority.cards.map((card) => [card.stableId, card]));
  const converted = convertedCardsSchema.parse(input);
  const pool = new Map(existing);
  const seen = new Set<string>();
  // Every row must name one card of the snapshot exactly. A refusal that matched nothing would let its card play.
  const find = ({ cardId, name }: Readonly<{ cardId: string; name: string }>, kind: string): NormalizedCard => {
    const source = sources.get(cardId);
    if (source?.name !== name) throw new Error(`${kind} card is not in the card snapshot under that name: ${name}`);
    if (seen.has(cardId)) throw new Error(`card is listed twice in the converted file: ${name}`);
    seen.add(cardId);
    return source;
  };

  const unreviewed = new Set<string>();
  const printedDifferences = new Set<string>();
  const unusedDifference = new Set(allowPrintedDifference);
  for (const row of converted.cards) {
    const source = find(row, 'converted');
    const definition = row.facts as unknown as GameCardDefinition;
    validateCardDefinition(definition, `converted.${row.cardId}`);
    try {
      assertPrintedFacts(source, definition);
    } catch (error) {
      if (!allowPrintedDifference.includes(row.name)) throw error;
      // Only printed numbers may differ. A keyword or second face the data can't show is still an error.
      assertOfficialDetailsCovered(source, 'converted card');
      if (definition.cardType !== source.cardType) throw error;
      printedDifferences.add(row.cardId);
      unusedDifference.delete(row.name);
    }
    pool.set(row.cardId, { definition, presetIds: ['converted-unreviewed'] });
    unreviewed.add(row.cardId);
  }
  if (unusedDifference.size > 0) {
    throw new Error(`not a converted card that differs from the snapshot: ${[...unusedDifference].join(', ')}`);
  }

  const kept = new Set<string>();
  const unusedKeep = new Set(keepReviewed);
  for (const row of converted.refused) {
    find(row, 'refused');
    if (!pool.has(row.cardId)) continue;
    if (keepReviewed.includes(row.name)) {
      kept.add(row.cardId);
      unusedKeep.delete(row.name);
    } else pool.delete(row.cardId);
  }
  if (unusedKeep.size > 0) throw new Error(`not a refused card with a reviewed entry: ${[...unusedKeep].join(', ')}`);
  const notInFile = new Set([...pool.keys()].filter((id) => !seen.has(id)));
  return { kept, notInFile, pool, printedDifferences, unreviewed };
}

export async function loadConvertedCards(
  authorityRoot: string,
  path: string,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  choices: ConvertedCardChoices = {},
): Promise<PoolWithUnreviewed> {
  const read = await readBoundedWithinAuthorityRoot(authorityRoot, path, 16_777_216);
  if (read.status !== 'ok') throw new Error('converted cards must be a private JSON file of at most 16 MiB');
  return mergeConvertedCards(parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')),
    authority, existing, choices);
}
