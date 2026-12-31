import type { JsonValue } from './canonical-json.ts';
import { identityHash, sha256 } from './hash.ts';
import { adaptOfficialCardApiSnapshot } from './official-card-api-adapter.ts';
import {
  AuthorityValidationError,
  DEFAULT_AUTHORITY_JSON_LIMITS,
  createCanonicalArtifact,
  parseAuthorityJson,
  validateNormalizedCardSnapshot,
  validateRawCardSnapshot,
  validateSourceRecord,
  type CanonicalArtifact,
  type NormalizedCard,
  type NormalizedCardSnapshot,
  type RawCard,
  type SourceMetadata,
} from './schemas.ts';

const ELEMENT_ORDER = ['earth', 'fire', 'water', 'air'] as const;

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function stableHash(prefix: 'card' | 'card-snapshot', fields: Readonly<Record<string, string>>): string {
  return prefix + ':' + identityHash(fields).slice('sha256:'.length);
}

function normalizeCard(card: RawCard, source: SourceMetadata): NormalizedCard {
  const namespace = source.authorityClass === 'official' ? 'sorcerytcg' : source.sourceId;
  return {
    stableId: stableHash('card', {
      namespace,
      sourceCardId: card.sourceCardId,
    }),
    officialSourceId: source.authorityClass === 'official' ? card.sourceCardId : null,
    name: card.name,
    cardType: card.cardType,
    elements: [...card.elements].sort(
      (left, right) => ELEMENT_ORDER.indexOf(left) - ELEMENT_ORDER.indexOf(right),
    ),
    rarity: card.rarity,
    manaCost: card.manaCost,
    attack: card.attack,
    defense: card.defense,
    life: card.life,
    thresholds: {
      air: card.thresholds.air,
      earth: card.thresholds.earth,
      fire: card.thresholds.fire,
      water: card.thresholds.water,
    },
    rulesText: card.rulesText,
    subtypes: [...card.subtypes].sort(compareText),
    printingSlugs: [...card.printingSlugs].sort(compareText),
    ...(card.officialDetails === undefined ? {} : { officialDetails: card.officialDetails }),
  };
}

/** The snapshot record as an import writes it, bound to the one card file it came from. */
export function cardSnapshotArtifact<Payload extends JsonValue>(
  { sourceId, byteHash }: Pick<SourceMetadata, 'sourceId' | 'byteHash'>,
  payload: Payload,
): CanonicalArtifact<Payload> {
  return createCanonicalArtifact({
    artifactKind: 'card-snapshot',
    stableId: stableHash('card-snapshot', { sourceId }),
    schemaVersion: 1,
    parentRefs: [],
    sourceRefs: [{ sourceId, byteHash }],
    payload,
  });
}

export function normalizeCards(
  rawBytes: Uint8Array,
  sourceMetadata: SourceMetadata,
): CanonicalArtifact<NormalizedCardSnapshot> {
  const source = validateSourceRecord(sourceMetadata);
  const byteHash = sha256(rawBytes);
  if (source.byteHash !== byteHash) {
    throw new AuthorityValidationError([
      {
        path: '/byteHash',
        code: 'byte_hash_mismatch',
        message: 'source byteHash does not match the supplied raw bytes',
      },
    ]);
  }

  const parsed = parseAuthorityJson(rawBytes, DEFAULT_AUTHORITY_JSON_LIMITS);
  const rawSnapshot = source.authorityClass === 'official'
    ? adaptOfficialCardApiSnapshot(parsed)
    : validateRawCardSnapshot(parsed);
  const cards = rawSnapshot.cards.map((card) => normalizeCard(card, source));
  cards.sort((left, right) => compareText(left.stableId, right.stableId));

  const snapshot = validateNormalizedCardSnapshot({ cards });

  return cardSnapshotArtifact(source, snapshot);
}
