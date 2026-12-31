import { z } from 'zod';

import { parseJsonWithDuplicateKeyCheck } from '../authority/canonical-json.ts';
import type { PrivateCardSnapshot } from '../authority/private-cards.ts';
import { readBoundedWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { validateCardDefinition, type GameCardDefinition } from '../engine/game.ts';
import type { PresetCardBinding } from './preset-card-pool.ts';

/** The file the card converter writes. */
const convertedCardsSchema = z.object({
  schemaVersion: z.literal(1),
  status: z.literal('unreviewed'),
  cards: z.array(z.object({
    cardId: z.string().min(1).max(256),
    name: z.string().min(1).max(256),
    facts: z.record(z.string(), z.unknown()),
  })).max(10_000),
  refused: z.array(z.object({
    // Older files name a refused card without its ID.
    cardId: z.string().min(1).max(256).optional(),
    name: z.string().min(1).max(256),
  })).max(10_000),
});

export type PoolWithUnreviewed = Readonly<{
  pool: ReadonlyMap<string, PresetCardBinding>;
  /** Cards whose engine data nobody has compared with their text. */
  unreviewed: ReadonlySet<string>;
  /** Refused cards that were asked for by name, and so still use their older reviewed entry. */
  kept: ReadonlySet<string>;
  /** Cards the file doesn't mention. They still use their reviewed entry. */
  notInFile: ReadonlySet<string>;
}>;

/**
 * Lays converted cards over the reviewed ones. A converted card replaces a reviewed one and is then unreviewed.
 * A refused card loses its reviewed entry, which may be older than the data that was refused, unless `keep` names it.
 */
export function mergeConvertedCards(
  input: unknown,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  keep: readonly string[] = [],
): PoolWithUnreviewed {
  const names = new Map(authority.cards.map((card) => [card.stableId, card.name]));
  const converted = convertedCardsSchema.parse(input);
  const pool = new Map(existing);
  const unreviewed = new Set<string>();
  for (const { cardId, facts, name } of converted.cards) {
    if (names.get(cardId) !== name) throw new Error(`converted card is not in the card snapshot under that name: ${name}`);
    if (unreviewed.has(cardId)) throw new Error(`duplicate converted card: ${name}`);
    const definition = facts as unknown as GameCardDefinition;
    validateCardDefinition(definition, `converted.${cardId}`);
    pool.set(cardId, { definition, presetIds: ['converted-unreviewed'] });
    unreviewed.add(cardId);
  }
  const kept = new Set<string>();
  const asked = new Set(keep);
  for (const { cardId, name } of converted.refused) {
    if (cardId !== undefined && names.has(cardId) && names.get(cardId) !== name) {
      throw new Error(`refused card is not in the card snapshot under that name: ${name}`);
    }
    for (const id of cardId === undefined ? authority.cards.filter((card) => card.name === name).map((card) => card.stableId) : [cardId]) {
      if (unreviewed.has(id)) throw new Error(`card is both converted and refused: ${name}`);
      if (!pool.has(id)) continue;
      if (keep.includes(name)) {
        kept.add(id);
        asked.delete(name);
      } else pool.delete(id);
    }
  }
  if (asked.size > 0) throw new Error(`not a refused card with a reviewed entry: ${[...asked].join(', ')}`);
  const notInFile = new Set([...pool.keys()].filter((id) => !unreviewed.has(id) && !kept.has(id)));
  return { kept, notInFile, pool, unreviewed };
}

export async function loadConvertedCards(
  authorityRoot: string,
  path: string,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  keep: readonly string[] = [],
): Promise<PoolWithUnreviewed> {
  const read = await readBoundedWithinAuthorityRoot(authorityRoot, path, 16_777_216);
  if (read.status !== 'ok') throw new Error('converted cards must be a private JSON file of at most 16 MiB');
  return mergeConvertedCards(parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')), authority, existing, keep);
}
