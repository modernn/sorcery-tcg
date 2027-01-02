import { readFile } from 'node:fs/promises';
import { basename, resolve } from 'node:path';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from './canonical-json.ts';
import { loadCorrectedCards, type CorrectedCards } from './card-corrections.ts';
import { identityHash } from './hash.ts';
import {
  canonicalArtifactSchema,
  formatArtifactSchema,
  normalizedCardSnapshotSchema,
  type FormatDefinition,
  type Hash,
  type NormalizedCard,
} from './schemas.ts';

const DEFAULT_SCENARIO = resolve(
  process.cwd(),
  '.local',
  'authority',
  'scenarios',
  'vanilla-constructed.json',
);

function isJsonRecord(value: JsonValue): value is Record<string, JsonValue> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function revisionIdFromScenario(value: JsonValue): string {
  if (!isJsonRecord(value) || typeof value.revisionId !== 'string' || value.revisionId.trim() === '') {
    throw new Error('private game scenario must include revisionId');
  }
  return value.revisionId;
}

/** What a reviewer confirms the facts account for, repeated exactly from the official record. */
export type ReviewedOfficialDetails = Readonly<{ keywords: readonly string[]; umbrellas: readonly string[] }>;

/** Whether the back of a card has every game fact of the front. */
function sameBothSides(card: NormalizedCard): boolean {
  const { back, ...details } = card.officialDetails!;
  const front = { ...card, ...details } as unknown as Record<string, JsonValue>;
  return Object.entries(back!).every(([field, value]) =>
    canonicalJson(value as JsonValue) === canonicalJson(front[field] ?? null));
}

/**
 * Engine facts hold no keyword list, umbrella or second face, so binding a card that has them would drop
 * them silently. Keywords and umbrellas need a review that names each one. A second face is refused unless it
 * plays exactly like the front.
 */
export function assertOfficialDetailsCovered(
  card: NormalizedCard,
  context: string,
  reviewed?: ReviewedOfficialDetails,
): void {
  if (card.officialDetails?.back && !sameBothSides(card)) throw new Error(`${context} needs an unsupported second face: ${card.stableId}`);
  for (const field of ['keywords', 'umbrellas'] as const) {
    const printed = card.officialDetails?.[field] ?? [];
    if (canonicalJson([...printed]) !== canonicalJson([...(reviewed?.[field] ?? [])])) {
      throw new Error(`${context} does not cover the official ${field}: ${card.stableId}`);
    }
  }
}

export type PrivateCardSnapshot = Readonly<{
  authorityHash: Hash;
  cards: readonly NormalizedCard[];
  /** Set when reviewed corrections were applied on top of the official snapshot. */
  corrections?: NonNullable<CorrectedCards['corrections']>;
  format: FormatDefinition;
  revisionId: string;
}>;

export async function loadPrivateCardSnapshot(
  scenarioPath = DEFAULT_SCENARIO,
  repositoryRoot = process.cwd(),
): Promise<PrivateCardSnapshot> {
  const config = parseJsonWithDuplicateKeyCheck(await readFile(scenarioPath, 'utf8'));
  return await loadPrivateCardRevision(revisionIdFromScenario(config), repositoryRoot);
}

/** One installed revision by its name, whichever one the scenarios use. */
export async function loadPrivateCardRevision(
  revisionId: string,
  repositoryRoot = process.cwd(),
): Promise<PrivateCardSnapshot> {
  const revisionRoot = resolve(repositoryRoot, '.local', 'authority', 'revisions', revisionId);
  if (basename(revisionRoot) !== revisionId) {
    throw new Error('private revision ID must be one path segment');
  }

  const artifact = canonicalArtifactSchema.parse(parseJsonWithDuplicateKeyCheck(
    await readFile(resolve(revisionRoot, 'cards.normalized.json'), 'utf8'),
  ));
  if (artifact.identity.artifactKind !== 'card-snapshot'
    || identityHash(artifact.identity as unknown as JsonValue) !== artifact.contentHash) {
    throw new Error('private normalized card artifact identity is invalid');
  }
  const snapshot = normalizedCardSnapshotSchema.parse(artifact.identity.payload);

  const formatsValue = parseJsonWithDuplicateKeyCheck(
    await readFile(resolve(revisionRoot, 'formats.json'), 'utf8'),
  );
  if (!isJsonRecord(formatsValue) || !Array.isArray(formatsValue.formats)) {
    throw new Error('private format artifact collection is invalid');
  }
  const formats = formatsValue.formats.map((value) => formatArtifactSchema.parse(value));
  formats.forEach((value) => {
    if (identityHash(value.identity as unknown as JsonValue) !== value.contentHash) {
      throw new Error('private format artifact identity is invalid');
    }
  });
  const selected = formats
    .filter(({ identity }) => identity.payload.name === 'Constructed')
    .sort((left, right) =>
      right.identity.payload.effectiveDate.localeCompare(left.identity.payload.effectiveDate),
    )[0];
  if (!selected) throw new Error('private authority has no Constructed format');

  const { authorityHash, cards, corrections } = await loadCorrectedCards(
    resolve(repositoryRoot, '.local', 'authority'),
    { authorityHash: artifact.contentHash, revisionId, cards: snapshot.cards },
  );
  return {
    authorityHash,
    cards,
    ...(corrections === null ? {} : { corrections }),
    format: selected.identity.payload,
    revisionId,
  };
}
