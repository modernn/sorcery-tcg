import { z } from 'zod';

import type { JsonValue } from './canonical-json.ts';
import { identityHash } from './hash.ts';
import {
  AuthorityValidationError,
  DEFAULT_AUTHORITY_JSON_LIMITS,
  parseAuthorityJson,
  publicDiagnostics,
  raiseZodValidationError,
  type Hash,
  type NormalizedCard,
} from './schemas.ts';
import { readBoundedWithinAuthorityRoot } from './validate-bundle.ts';

const MAX_CORRECTIONS_BYTES = 1_048_576;

const hash = z.string().regex(/^sha256:[a-f0-9]{64}$/u);
const correctionSchema = z.strictObject({
  cardId: z.string().min(1).max(256),
  name: z.string().min(1).max(300),
  /** Hash of the untouched official record, so a later official fix retires the correction. */
  sourceCardHash: hash,
  /** Only fills a blank. */
  defense: z.number().int().nonnegative().safe().optional(),
  /** Only adds. */
  addSubtypes: z.array(z.string().regex(/^[A-Za-z]+(?: [A-Za-z]+)*$/u).max(64)).min(1).max(16).optional(),
  reason: z.string().min(1).max(500),
  sources: z.array(z.strictObject({
    kind: z.enum(['printed-card', 'earlier-snapshot']),
    locator: z.string().min(1).max(512),
    /** Null for a card that was only looked at: card images are never kept. */
    contentHash: hash.nullable(),
  }).refine(({ kind, contentHash }) => kind === 'printed-card' || contentHash !== null,
    'an earlier snapshot must be named by its hash')).min(1).max(8),
}).refine(({ defense, addSubtypes }) => defense !== undefined || addSubtypes !== undefined,
  'a correction must supply defense or addSubtypes');
const correctionsSchema = z.strictObject({
  schemaVersion: z.literal(1),
  revisionId: z.string().min(1).max(128),
  authorityHash: hash,
  corrections: z.array(correctionSchema).min(1).max(2_000),
});

export type CorrectedCards = Readonly<{
  /** Differs from the official hash whenever corrections apply, so results cannot pass as official. */
  authorityHash: Hash;
  cards: readonly NormalizedCard[];
  /** Null when the official data is used as it is. */
  corrections: Readonly<{ contentHash: Hash; count: number; officialAuthorityHash: Hash }> | null;
}>;

function fail(path: string, code: string): never {
  throw new AuthorityValidationError([{ path, code, message: code.replaceAll('_', ' ') }]);
}

/** These errors can reach a terminal uncaught, so they never carry text from the private file. */
function withPublicErrors<T>(run: () => T): T {
  try {
    return run();
  } catch (error: unknown) {
    if (error instanceof AuthorityValidationError) {
      throw new AuthorityValidationError(publicDiagnostics(error.diagnostics));
    }
    throw error;
  }
}

/**
 * Applies reviewed corrections to an official snapshot in memory. The stored snapshot never changes.
 * A correction may fill a blank defense or add a missing subtype. It can't replace an official value.
 */
export function applyCardCorrections(
  input: unknown,
  official: Readonly<{ authorityHash: Hash; revisionId: string; cards: readonly NormalizedCard[] }>,
): CorrectedCards {
  return withPublicErrors(() => correctCards(input, official));
}

function correctCards(
  input: unknown,
  official: Readonly<{ authorityHash: Hash; revisionId: string; cards: readonly NormalizedCard[] }>,
): CorrectedCards {
  const parsed = correctionsSchema.safeParse(input);
  if (!parsed.success) raiseZodValidationError(parsed.error);
  const file = parsed.data;
  if (file.revisionId !== official.revisionId || file.authorityHash !== official.authorityHash) {
    fail('', 'corrections_for_other_snapshot');
  }
  const corrected = new Map(official.cards.map((card) => [card.stableId, card]));
  const seen = new Set<string>();
  for (const [index, correction] of file.corrections.entries()) {
    const at = `/corrections/${index}`;
    const { cardId, defense, addSubtypes = [] } = correction;
    const card = corrected.get(cardId);
    if (seen.has(cardId)) fail(at, 'duplicate_correction');
    seen.add(cardId);
    if (!card || card.name !== correction.name
      || identityHash(card as unknown as JsonValue) !== correction.sourceCardHash) {
      fail(at, 'corrected_card_changed_or_absent');
    }
    if (defense !== undefined && (card.defense !== null || card.attack === null)) {
      fail(at + '/defense', 'defense_not_blank_beside_attack');
    }
    const subtypes = [...card.subtypes, ...addSubtypes];
    if (new Set(subtypes).size !== subtypes.length) {
      fail(at + '/addSubtypes', 'subtype_already_present');
    }
    corrected.set(cardId, {
      ...card,
      defense: defense ?? card.defense,
      subtypes: subtypes.sort((left, right) => left < right ? -1 : left > right ? 1 : 0),
    });
  }
  const contentHash = identityHash(file as unknown as JsonValue);
  return {
    authorityHash: identityHash({
      schema: 'corrected-card-snapshot/1',
      officialAuthorityHash: official.authorityHash,
      correctionsHash: contentHash,
    }),
    cards: official.cards.map(({ stableId }) => corrected.get(stableId)!),
    corrections: { contentHash, count: file.corrections.length, officialAuthorityHash: official.authorityHash },
  };
}

/** Reads `corrections/<revisionId>.json` under the private authority root, if there is one. */
export async function loadCorrectedCards(
  authorityRoot: string,
  official: Readonly<{ authorityHash: Hash; revisionId: string; cards: readonly NormalizedCard[] }>,
): Promise<CorrectedCards> {
  let read: Awaited<ReturnType<typeof readBoundedWithinAuthorityRoot>>;
  try {
    read = await readBoundedWithinAuthorityRoot(
      authorityRoot, `corrections/${official.revisionId}.json`, MAX_CORRECTIONS_BYTES);
  } catch (error: unknown) {
    if (error instanceof AuthorityValidationError
      && error.diagnostics.every(({ code }) => code === 'path_not_found')) {
      return { authorityHash: official.authorityHash, cards: official.cards, corrections: null };
    }
    throw error;
  }
  if (read.status !== 'ok') fail('', 'corrections_unreadable');
  const { bytes } = read;
  return withPublicErrors(() => correctCards(parseAuthorityJson(bytes, DEFAULT_AUTHORITY_JSON_LIMITS), official));
}
