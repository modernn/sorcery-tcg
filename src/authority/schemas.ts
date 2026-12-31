import { z } from 'zod';

import {
  MAX_CANONICAL_DEPTH,
  MAX_CANONICAL_NODES,
  MAX_CANONICAL_STRING_BYTES,
  CanonicalJsonError,
  canonicalJson,
  parseJsonWithDuplicateKeyCheck,
  type JsonValue,
} from './canonical-json.ts';
import { identityHash } from './hash.ts';

export type Hash = ReturnType<typeof identityHash>;
export type ArtifactKind =
  | 'rule'
  | 'card'
  | 'format'
  | 'deck'
  | 'collection'
  | 'behavior'
  | 'experiment'
  | 'bundle'
  | 'source-manifest'
  | 'card-snapshot';

export type ArtifactRef = Readonly<{
  artifactKind: ArtifactKind;
  stableId: string;
  contentHash: Hash;
}>;

export type SourceRef = Readonly<{
  sourceId: string;
  byteHash: Hash;
}>;

export type IdentityDocument<T extends JsonValue> = Readonly<{
  artifactKind: ArtifactKind;
  stableId: string;
  schemaVersion: 1;
  parentRefs: readonly ArtifactRef[];
  sourceRefs: readonly SourceRef[];
  payload: T;
}>;

export type CanonicalArtifact<T extends JsonValue> = Readonly<{
  identity: IdentityDocument<T>;
  contentHash: Hash;
}>;

export type AuthorityClass = 'official' | 'community-provenance' | 'external-reference';
export type LicenseStatus = 'approved' | 'permission-required' | 'reference-only' | 'unknown';
export type DerivationMetadata = Readonly<{
  method: 'verbatim' | 'normalized' | 'manual-transcription';
  parentByteHashes: readonly Hash[];
  notes: string | null;
}>;

type SourceFields = Readonly<{
  sourceId: string;
  url: string;
  authorityClass: AuthorityClass;
  retrievedAt: string;
  effectiveDate: string | null;
  mediaType: string;
  byteHash: Hash;
  derivation: DerivationMetadata;
  licenseStatus: LicenseStatus;
}>;

export type StoredSourceRecord = SourceFields &
  Readonly<{
    storageMode: 'stored';
    storagePolicy: 'permitted';
    relativePath: string;
  }>;

export type ManifestOnlySourceRecord = SourceFields &
  Readonly<{
    storageMode: 'manifest-only';
    storagePolicy: 'manifest-only' | 'prohibited';
    durableLocator: string | null;
    acquisitionProcedureHash: Hash | null;
  }>;

export type SourceRecord = StoredSourceRecord | ManifestOnlySourceRecord;
export type SourceMetadata = SourceRecord;

export type RawCard = Readonly<{
  sourceCardId: string;
  name: string;
  cardType: 'avatar' | 'site' | 'minion' | 'aura' | 'artifact' | 'magic';
  elements: readonly ('earth' | 'fire' | 'water' | 'air')[];
  rarity: 'ordinary' | 'exceptional' | 'elite' | 'unique' | null;
  manaCost: number | null;
  attack: number | null;
  defense: number | null;
  life: number | null;
  thresholds: Readonly<{
    air: number;
    earth: number;
    fire: number;
    water: number;
  }>;
  rulesText: string;
  subtypes: readonly string[];
  printingSlugs: readonly string[];
  releasedAt: string | null;
  officialDetails?: OfficialCardDetails;
}>;

type OfficialFaceTags = Readonly<{
  category: string;
  slot: string | null;
  keywords: readonly string[];
  umbrellas: readonly string[];
}>;

/**
 * Official characteristics that newer card files give and older ones did not. They are kept so that
 * a change to them changes the card's hash. A card with a back face is incomplete without it.
 */
export type OfficialCardDetails = OfficialFaceTags & Readonly<{
  back: (OfficialFaceTags & Pick<RawCard, 'cardType' | 'elements' | 'rarity' | 'manaCost' | 'attack'
    | 'defense' | 'life' | 'thresholds' | 'rulesText' | 'subtypes'>) | null;
}>;

export type RawCardSnapshot = Readonly<{
  cards: readonly RawCard[];
}>;

export type NormalizedCard = Readonly<{
  stableId: string;
  officialSourceId: string | null;
  name: string;
  cardType: RawCard['cardType'];
  elements: RawCard['elements'];
  rarity: RawCard['rarity'];
  manaCost: number | null;
  attack: number | null;
  defense: number | null;
  life: RawCard['life'];
  thresholds: RawCard['thresholds'];
  rulesText: string;
  subtypes: readonly string[];
  printingSlugs: readonly string[];
  /** Absent when the source file did not give them. */
  officialDetails?: OfficialCardDetails;
}>;

export type NormalizedCardSnapshot = Readonly<{
  cards: readonly NormalizedCard[];
}>;

export type FormatDefinition = Readonly<{
  name: string;
  effectiveDate: string;
  scope: string | null;
  parentFormatStableId: string | null;
  avatarCount: number;
  spellbookMinimum: number;
  atlasMinimum: number;
  copyLimits: Readonly<{
    ordinary: number;
    exceptional: number;
    elite: number;
    unique: number;
  }>;
}>;

export type FormatArtifact = CanonicalArtifact<FormatDefinition>;

export type AuthorityBundlePayload = Readonly<{
  effectiveDate: string;
  precedencePolicyVersion: 1;
  inputRootHash: Hash | null;
  sources: readonly SourceRecord[];
  artifacts: readonly CanonicalArtifact<JsonValue>[];
}>;

export type AuthorityBundle = CanonicalArtifact<AuthorityBundlePayload>;

export type Diagnostic = Readonly<{
  path: string;
  code: string;
  message: string;
}>;

export class AuthorityValidationError extends Error {
  readonly diagnostics: readonly Diagnostic[];

  constructor(diagnostics: readonly Diagnostic[]) {
    super('Authority validation failed');
    this.name = 'AuthorityValidationError';
    this.diagnostics = diagnostics;
  }
}

export type AuthorityJsonLimits = Readonly<{
  maxBytes: number;
  maxDepth: number;
  maxRecords: number;
  maxDiagnostics: number;
}>;

export const DEFAULT_AUTHORITY_JSON_LIMITS: AuthorityJsonLimits = Object.freeze({
  maxBytes: 10_000_000,
  maxDepth: MAX_CANONICAL_DEPTH,
  maxRecords: MAX_CANONICAL_NODES,
  maxDiagnostics: 100,
});

const HASH_PATTERN = /^sha256:[0-9a-f]{64}$/;
const STABLE_ID_PATTERN = /^[a-z][a-z0-9-]*(?::[a-z0-9][a-z0-9._-]*)+$/;
const SOURCE_ID_PATTERN = /^source:[a-z0-9][a-z0-9._-]*$/;
const SLUG_PATTERN = /^[a-z0-9]+(?:[-_][a-z0-9]+)*$/;
const SUBTYPE_PATTERN = /^[A-Za-z][A-Za-z0-9]*(?: [A-Za-z][A-Za-z0-9]*)*$/;
const MEDIA_TYPE_PATTERN = /^[a-z0-9!#$&^_.+-]+\/[a-z0-9!#$&^_.+-]+$/i;
const OFFICIAL_HOSTS = new Set([
  'sorcerytcg.com',
  'www.sorcerytcg.com',
  'api.sorcerytcg.com',
  'play.sorcerytcg.com',
  'curiosa.io',
  'www.curiosa.io',
]);

const hashSchema = z.string().regex(HASH_PATTERN);
const stableIdSchema = z.string().min(1).max(200).regex(STABLE_ID_PATTERN);
const sourceIdSchema = z.string().min(1).max(200).regex(SOURCE_ID_PATTERN);
const httpsUrlSchema = z.url().refine((value) => {
  const parsed = new URL(value);
  return parsed.protocol === 'https:' && parsed.username === '' && parsed.password === '';
}, 'URL must use HTTPS without credentials');
const durableLocatorSchema = z.union([
  httpsUrlSchema,
  z.string().regex(/^urn:sha256:[0-9a-f]{64}$/),
]);
const relativePathSchema = z.string().min(1).max(500).refine((value) => {
  if (value.startsWith('/') || value.startsWith('\\') || /^[a-z]:/i.test(value) || value.includes('\\')) return false;
  const segments = value.split('/');
  return segments.every((segment) => segment !== '' && segment !== '.' && segment !== '..');
}, 'path must be a confined slash-separated relative path');

export const artifactRefSchema = z.strictObject({
  artifactKind: z.enum([
    'rule',
    'card',
    'format',
    'deck',
    'collection',
    'behavior',
    'experiment',
    'bundle',
    'source-manifest',
    'card-snapshot',
  ]),
  stableId: stableIdSchema,
  contentHash: hashSchema,
});

export const sourceRefSchema = z.strictObject({
  sourceId: sourceIdSchema,
  byteHash: hashSchema,
});

const derivationSchema = z
  .strictObject({
    method: z.enum(['verbatim', 'normalized', 'manual-transcription']),
    parentByteHashes: z.array(hashSchema).max(100),
    notes: z.string().max(2_000).nullable(),
  })
  .superRefine((derivation, context) => {
    if (derivation.method === 'verbatim' && derivation.parentByteHashes.length > 0) {
      context.addIssue({
        code: 'custom',
        path: ['parentByteHashes'],
        message: 'verbatim source bytes must not claim derivation parents',
        params: { diagnosticCode: 'verbatim_source_has_parents' },
      });
    }
    if (derivation.method !== 'verbatim' && derivation.parentByteHashes.length === 0) {
      context.addIssue({
        code: 'custom',
        path: ['parentByteHashes'],
        message: 'derived source bytes require at least one parent',
        params: { diagnosticCode: 'unrooted_derivation' },
      });
    }
  });

const sourceFields = {
  sourceId: sourceIdSchema,
  url: httpsUrlSchema,
  authorityClass: z.enum(['official', 'community-provenance', 'external-reference']),
  retrievedAt: z.iso.datetime({ offset: true }),
  effectiveDate: z.iso.date().nullable(),
  mediaType: z.string().min(1).max(200).regex(MEDIA_TYPE_PATTERN),
  byteHash: hashSchema,
  derivation: derivationSchema,
  licenseStatus: z.enum(['approved', 'permission-required', 'reference-only', 'unknown']),
};

const storedSourceRecordSchema = z.strictObject({
  ...sourceFields,
  storageMode: z.literal('stored'),
  storagePolicy: z.literal('permitted'),
  relativePath: relativePathSchema,
});

const manifestOnlySourceRecordSchema = z.strictObject({
  ...sourceFields,
  storageMode: z.literal('manifest-only'),
  storagePolicy: z.enum(['manifest-only', 'prohibited']),
  durableLocator: durableLocatorSchema.nullable(),
  acquisitionProcedureHash: hashSchema.nullable(),
});

export const sourceRecordSchema = z
  .discriminatedUnion('storageMode', [storedSourceRecordSchema, manifestOnlySourceRecordSchema])
  .superRefine((source, context) => {
    if (source.authorityClass === 'official' && !OFFICIAL_HOSTS.has(new URL(source.url).hostname)) {
      context.addIssue({
        code: 'custom',
        path: ['url'],
        message: 'official sources must use an allowlisted publisher host',
      });
    }
    if (
      source.storageMode === 'manifest-only' &&
      source.durableLocator === null &&
      source.acquisitionProcedureHash === null
    ) {
      context.addIssue({
        code: 'custom',
        path: ['durableLocator'],
        message: 'manifest-only sources require a durable locator or acquisition procedure hash',
      });
    }
    if (
      source.storageMode === 'manifest-only' &&
      source.durableLocator?.startsWith('urn:sha256:') === true &&
      HASH_PATTERN.test(source.byteHash) &&
      source.durableLocator !== `urn:${source.byteHash}`
    ) {
      context.addIssue({
        code: 'custom',
        path: ['durableLocator'],
        message: 'SHA-256 locator digest must equal the declared source byte hash',
        params: { diagnosticCode: 'locator_byte_hash_mismatch' },
      });
    }
  });

export const jsonValueSchema: z.ZodType<JsonValue> = z.lazy(() =>
  z.union([
    z.null(),
    z.boolean(),
    z.number(),
    z.string(),
    z.array(jsonValueSchema),
    z.record(z.string(), jsonValueSchema),
  ]),
);

function addIdentityIssues(
  identity: {
    parentRefs: readonly { stableId: string }[];
    sourceRefs: readonly { sourceId: string }[];
  },
  context: z.RefinementCtx,
): void {
  if (identity.parentRefs.length === 0 && identity.sourceRefs.length === 0) {
    context.addIssue({
      code: 'custom',
      path: ['sourceRefs'],
      message: 'identity requires at least one parent or source reference',
    });
  }

  const parentIds = new Set<string>();
  identity.parentRefs.forEach((reference, index) => {
    if (parentIds.has(reference.stableId)) {
      context.addIssue({
        code: 'custom',
        path: ['parentRefs', index, 'stableId'],
        message: 'duplicate parent reference',
        params: { diagnosticCode: 'duplicate_parent_ref' },
      });
    }
    parentIds.add(reference.stableId);
  });

  const sourceIds = new Set<string>();
  identity.sourceRefs.forEach((reference, index) => {
    if (sourceIds.has(reference.sourceId)) {
      context.addIssue({
        code: 'custom',
        path: ['sourceRefs', index, 'sourceId'],
        message: 'duplicate source reference',
        params: { diagnosticCode: 'duplicate_source_ref' },
      });
    }
    sourceIds.add(reference.sourceId);
  });
}

const identityFields = {
  artifactKind: artifactRefSchema.shape.artifactKind,
  stableId: stableIdSchema,
  schemaVersion: z.literal(1),
  parentRefs: z.array(artifactRefSchema).max(1_000),
  sourceRefs: z.array(sourceRefSchema).max(1_000),
};

export const identityDocumentSchema = z
  .strictObject({
    ...identityFields,
    payload: jsonValueSchema,
  })
  .superRefine(addIdentityIssues);

export const canonicalArtifactSchema = z.strictObject({
  identity: identityDocumentSchema,
  contentHash: hashSchema,
});

const nonnegativeInteger = z.number().int().nonnegative().safe();
const nullableNonnegativeInteger = nonnegativeInteger.nullable();
const cardFaceFields = {
  cardType: z.enum(['avatar', 'site', 'minion', 'aura', 'artifact', 'magic']),
  elements: z.array(z.enum(['earth', 'fire', 'water', 'air'])).max(4),
  rarity: z.enum(['ordinary', 'exceptional', 'elite', 'unique']).nullable(),
  manaCost: nullableNonnegativeInteger,
  attack: nullableNonnegativeInteger,
  defense: nullableNonnegativeInteger,
  life: nullableNonnegativeInteger,
  thresholds: z.strictObject({
    air: nonnegativeInteger,
    earth: nonnegativeInteger,
    fire: nonnegativeInteger,
    water: nonnegativeInteger,
  }),
  rulesText: z.string().max(20_000),
  subtypes: z.array(z.string().min(1).max(200).regex(SUBTYPE_PATTERN)).max(100),
};
const cardFields = {
  name: z.string().min(1).max(300),
  ...cardFaceFields,
  printingSlugs: z.array(z.string().min(1).max(200).regex(SLUG_PATTERN)).min(1).max(100),
};
const officialTag = z.string().min(1).max(64).regex(SUBTYPE_PATTERN);
const uniqueTags = z.array(officialTag).max(100)
  .refine((tags) => new Set(tags).size === tags.length, 'tags must be unique');
const officialFaceFields = {
  category: officialTag,
  slot: officialTag.nullable(),
  keywords: uniqueTags,
  umbrellas: uniqueTags,
};

function addPrintingSlugIssues(
  card: { printingSlugs: readonly string[] },
  context: z.RefinementCtx,
): void {
  const found = new Set<string>();
  card.printingSlugs.forEach((slug, index) => {
    if (found.has(slug)) {
      context.addIssue({
        code: 'custom',
        path: ['printingSlugs', index],
        message: 'duplicate printing slug',
        params: { diagnosticCode: 'duplicate_printing_slug' },
      });
    }
    found.add(slug);
  });
}

function addElementIssues(
  card: { elements: readonly string[] },
  context: z.RefinementCtx,
): void {
  const found = new Set<string>();
  card.elements.forEach((element, index) => {
    if (found.has(element)) {
      context.addIssue({
        code: 'custom',
        path: ['elements', index],
        message: 'duplicate element',
        params: { diagnosticCode: 'duplicate_element' },
      });
    }
    found.add(element);
  });
}

function addSubtypeIssues(
  card: { subtypes?: readonly string[] | undefined },
  context: z.RefinementCtx,
): void {
  const found = new Set<string>();
  card.subtypes?.forEach((subtype, index) => {
    if (found.has(subtype)) {
      context.addIssue({
        code: 'custom',
        path: ['subtypes', index],
        message: 'duplicate subtype',
        params: { diagnosticCode: 'duplicate_subtype' },
      });
    }
    found.add(subtype);
  });
}

function addCardIssues(
  card: {
    elements: readonly string[];
    printingSlugs: readonly string[];
    subtypes?: readonly string[] | undefined;
  },
  context: z.RefinementCtx,
): void {
  addElementIssues(card, context);
  addSubtypeIssues(card, context);
  addPrintingSlugIssues(card, context);
}

function addSnapshotPrintingSlugIssues(
  snapshot: { cards: readonly { printingSlugs: readonly string[] }[] },
  context: z.RefinementCtx,
): void {
  const found = new Set<string>();
  snapshot.cards.forEach((card, cardIndex) => {
    card.printingSlugs.forEach((slug, slugIndex) => {
      if (found.has(slug)) {
        context.addIssue({
          code: 'custom',
          path: ['cards', cardIndex, 'printingSlugs', slugIndex],
          message: 'duplicate printing slug across cards',
          params: { diagnosticCode: 'duplicate_printing_slug' },
        });
      }
      found.add(slug);
    });
  });
}

const officialDetailsSchema = z.strictObject({
  ...officialFaceFields,
  back: z.strictObject({ ...officialFaceFields, ...cardFaceFields })
    .superRefine((face, context) => {
      addElementIssues(face, context);
      addSubtypeIssues(face, context);
    })
    .nullable(),
});

export const rawCardSchema = z
  .strictObject({
    sourceCardId: z.string().min(1).max(200),
    ...cardFields,
    releasedAt: z.iso.date().nullable(),
    officialDetails: officialDetailsSchema.exactOptional(),
  })
  .superRefine(addCardIssues);

export const rawCardSnapshotSchema = z
  .strictObject({
    cards: z.array(rawCardSchema).max(MAX_CANONICAL_NODES),
  })
  .superRefine(addSnapshotPrintingSlugIssues);

const normalizedCardObjectSchema = z.strictObject({
  stableId: stableIdSchema,
  officialSourceId: z.string().min(1).max(200).nullable(),
  ...cardFields,
  officialDetails: officialDetailsSchema.exactOptional(),
});

export const normalizedCardSchema = normalizedCardObjectSchema.superRefine(addCardIssues);

const legacyNormalizedCardSchema = normalizedCardObjectSchema
  .omit({ subtypes: true })
  .superRefine(addCardIssues);

function addNormalizedCardSnapshotIssues(
  snapshot: Readonly<{ cards: readonly Readonly<{ stableId: string; printingSlugs: readonly string[] }>[] }>,
  context: z.RefinementCtx,
): void {
  const found = new Set<string>();
  snapshot.cards.forEach((card, index) => {
    if (found.has(card.stableId)) {
      context.addIssue({
        code: 'custom',
        path: ['cards', index, 'stableId'],
        message: 'duplicate card stable ID',
        params: { diagnosticCode: 'duplicate_stable_id' },
      });
    }
    found.add(card.stableId);
  });
  addSnapshotPrintingSlugIssues(snapshot, context);
}

export const normalizedCardSnapshotSchema = z
  .strictObject({
    cards: z.array(normalizedCardSchema).max(MAX_CANONICAL_NODES),
  })
  .superRefine(addNormalizedCardSnapshotIssues);

const legacyNormalizedCardSnapshotSchema = z
  .strictObject({
    cards: z.array(legacyNormalizedCardSchema).max(MAX_CANONICAL_NODES),
  })
  .superRefine(addNormalizedCardSnapshotIssues);

export const formatDefinitionSchema = z.strictObject({
  name: z.string().min(1).max(300),
  effectiveDate: z.iso.date(),
  scope: z.string().min(1).max(300).nullable(),
  parentFormatStableId: stableIdSchema.nullable(),
  avatarCount: z.number().int().nonnegative().safe(),
  spellbookMinimum: z.number().int().nonnegative().safe(),
  atlasMinimum: z.number().int().nonnegative().safe(),
  copyLimits: z.strictObject({
    ordinary: z.number().int().nonnegative().safe(),
    exceptional: z.number().int().nonnegative().safe(),
    elite: z.number().int().nonnegative().safe(),
    unique: z.number().int().nonnegative().safe(),
  }),
});

const formatIdentitySchema = z
  .strictObject({
    ...identityFields,
    artifactKind: z.literal('format'),
    payload: formatDefinitionSchema,
  })
  .superRefine(addIdentityIssues);

export const formatArtifactSchema = z.strictObject({
  identity: formatIdentitySchema,
  contentHash: hashSchema,
});

export const authorityBundlePayloadSchema = z
  .strictObject({
    effectiveDate: z.iso.date(),
    precedencePolicyVersion: z.literal(1),
    inputRootHash: hashSchema.nullable(),
    sources: z.array(sourceRecordSchema).max(MAX_CANONICAL_NODES),
    artifacts: z.array(canonicalArtifactSchema).max(MAX_CANONICAL_NODES),
  })
  .superRefine((bundle, context) => {
    const sourceIds = new Set<string>();
    const sourceHashes = new Set<string>();
    bundle.sources.forEach((source, index) => {
      if (sourceIds.has(source.sourceId)) {
        context.addIssue({
          code: 'custom',
          path: ['sources', index, 'sourceId'],
          message: 'duplicate source ID',
          params: { diagnosticCode: 'duplicate_source_id' },
        });
      }
      sourceIds.add(source.sourceId);
      if (sourceHashes.has(source.byteHash)) {
        context.addIssue({
          code: 'custom',
          path: ['sources', index, 'byteHash'],
          message: 'duplicate source byte hash',
          params: { diagnosticCode: 'duplicate_source_byte_hash' },
        });
      }
      sourceHashes.add(source.byteHash);
    });

    const stableIds = new Set<string>();
    bundle.artifacts.forEach((artifact, index) => {
      if (stableIds.has(artifact.identity.stableId)) {
        context.addIssue({
          code: 'custom',
          path: ['artifacts', index, 'identity', 'stableId'],
          message: 'duplicate artifact stable ID',
          params: { diagnosticCode: 'duplicate_stable_id' },
        });
      }
      stableIds.add(artifact.identity.stableId);
    });
  });

const authorityBundleIdentitySchema = z
  .strictObject({
    ...identityFields,
    artifactKind: z.literal('bundle'),
    payload: authorityBundlePayloadSchema,
  })
  .superRefine(addIdentityIssues);

export const authorityBundleSchema = z.strictObject({
  identity: authorityBundleIdentitySchema,
  contentHash: hashSchema,
});

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

export function sortDiagnostics(diagnostics: readonly Diagnostic[]): readonly Diagnostic[] {
  return [...diagnostics].sort(
    (left, right) =>
      compareText(left.path, right.path) ||
      compareText(left.code, right.code) ||
      compareText(left.message, right.message),
  );
}

/** Field names that may appear in printed diagnostics. Anything else in a path came from the input. */
const PUBLIC_PATH_FIELDS = new Set(`
  acquisitionProcedureHash addSubtypes addedSources arguments artifactKind artifacts artist atlasMinimum attack
  attestation authorityClass avatarCount back baseRevision bundle byteHash candidate cards category
  cardId code contentHash copyLimits corrections cost defence defense definition derivation durableLocator effectiveDate
  elements elite engine exceptional expected expectedBaseRootHash expectedInputRootHash files finish
  flavor flavorText formats guardian id identity input inputLock inputLockPath inputRoot inputRootHash
  keywords kind licenseStatus life locator mediaType meta metadata method name notes ordinary outputRoot
  parentByteHashes parentFormatStableId parentRefs path payload precedence precedencePolicyVersion
  printedAt printingSlugs printings product rarity relativePath releasedAt reason retrievedAt revisionId rules
  rulesText schemaVersion scope set sets slot slug sourceCardHash sourceId sourceRefs sources spellbookMinimum stableId
  storageMode storagePolicy subTypes subtypes supersedes thresholds topic type typeText typeline
  umbrellas unique url variants air earth fire water
`.trim().split(/\s+/));

/**
 * Diagnostics safe to print: no text from the input, only positions, known field names and codes.
 * Messages are rendered from the code, because a validator may have quoted the input in its own.
 */
export function publicDiagnostics(diagnostics: readonly Diagnostic[]): readonly Diagnostic[] {
  return sortDiagnostics(diagnostics.map((diagnostic) => {
    const segments = diagnostic.path.split('/').slice(1);
    const shown = segments.map((segment) =>
      /^\d+$/.test(segment) || PUBLIC_PATH_FIELDS.has(segment) ? segment : '[redacted]');
    return {
      path: shown.map((segment) => '/' + segment).join(''),
      code: diagnostic.code,
      message: diagnostic.code.replaceAll('_', ' '),
    };
  }));
}

function jsonPointer(path: readonly PropertyKey[]): string {
  return path.reduce<string>(
    (result, segment) =>
      result + '/' + String(segment).replaceAll('~', '~0').replaceAll('/', '~1'),
    '',
  );
}

function diagnosticsFromZod(error: z.ZodError): readonly Diagnostic[] {
  const diagnostics: Diagnostic[] = [];
  for (const issue of error.issues) {
    if (issue.code === 'unrecognized_keys') {
      const keys = (issue as { keys?: readonly string[] }).keys ?? [];
      for (const key of keys) {
        diagnostics.push({
          path: jsonPointer([...issue.path, key]),
          code: 'unrecognized_key',
          message: 'Unrecognized key',
        });
      }
      continue;
    }

    const diagnosticCode =
      issue.code === 'custom'
        ? ((issue as { params?: { diagnosticCode?: string } }).params?.diagnosticCode ?? issue.code)
        : issue.code;
    diagnostics.push({
      path: jsonPointer(issue.path),
      code: diagnosticCode,
      message: issue.message,
    });
  }
  return diagnostics;
}

function raise(diagnostics: readonly Diagnostic[], maxDiagnostics = DEFAULT_AUTHORITY_JSON_LIMITS.maxDiagnostics): never {
  throw new AuthorityValidationError(sortDiagnostics(diagnostics).slice(0, maxDiagnostics));
}

export function raiseZodValidationError(
  error: z.ZodError,
  maxDiagnostics = DEFAULT_AUTHORITY_JSON_LIMITS.maxDiagnostics,
): never {
  return raise(diagnosticsFromZod(error), maxDiagnostics);
}

function diagnosticFromCanonical(error: CanonicalJsonError): Diagnostic {
  return {
    path: error.path,
    code: error.code,
    message: error.message,
  };
}

function preflight(input: unknown, maxDiagnostics = DEFAULT_AUTHORITY_JSON_LIMITS.maxDiagnostics): void {
  try {
    canonicalJson(input as JsonValue);
  } catch (error: unknown) {
    if (error instanceof CanonicalJsonError) raise([diagnosticFromCanonical(error)], maxDiagnostics);
    throw error;
  }
}

function validateWithSchema<T>(
  input: unknown,
  schema: z.ZodType<T>,
  maxDiagnostics = DEFAULT_AUTHORITY_JSON_LIMITS.maxDiagnostics,
): T {
  preflight(input, maxDiagnostics);
  const result = schema.safeParse(input);
  if (!result.success) raiseZodValidationError(result.error, maxDiagnostics);
  return result.data;
}

function deepFreeze<T>(value: T): T {
  if (value === null || typeof value !== 'object') return value;
  for (const child of Object.values(value)) deepFreeze(child);
  return Object.freeze(value);
}

function validateArtifactWithSchema<T extends { identity: unknown; contentHash: string }>(
  input: unknown,
  schema: z.ZodType<T>,
): T {
  const artifact = deepFreeze(validateWithSchema(input, schema));
  const expected = identityHash(artifact.identity as JsonValue);
  if (artifact.contentHash !== expected) {
    raise([
      {
        path: '/contentHash',
        code: 'content_hash_mismatch',
        message: 'contentHash does not match the canonical identity document',
      },
    ]);
  }
  return artifact;
}

export function validateSourceRecord(input: unknown): SourceRecord {
  return validateWithSchema(input, sourceRecordSchema) as SourceRecord;
}

export function isNormativeSource(source: SourceRecord): boolean {
  return source.authorityClass === 'official';
}

export function validateRawCard(input: unknown): RawCard {
  return validateWithSchema(input, rawCardSchema) as RawCard;
}

export function validateRawCardSnapshot(input: unknown): RawCardSnapshot {
  return validateWithSchema(input, rawCardSnapshotSchema) as RawCardSnapshot;
}

export function validateNormalizedCard(input: unknown): NormalizedCard {
  return validateWithSchema(input, normalizedCardSchema) as NormalizedCard;
}

export function validateNormalizedCardSnapshot(input: unknown): NormalizedCardSnapshot {
  return validateWithSchema(input, normalizedCardSnapshotSchema) as NormalizedCardSnapshot;
}

export function validateCompatibleNormalizedCardSnapshot(input: unknown): JsonValue {
  try {
    return validateWithSchema(input, normalizedCardSnapshotSchema) as JsonValue;
  } catch (error: unknown) {
    if (!(error instanceof AuthorityValidationError)) throw error;
    return validateWithSchema(input, legacyNormalizedCardSnapshotSchema) as JsonValue;
  }
}

export function validateIdentityDocument(input: unknown): IdentityDocument<JsonValue> {
  return validateWithSchema(input, identityDocumentSchema) as IdentityDocument<JsonValue>;
}

export function createCanonicalArtifact<T extends JsonValue>(
  identity: IdentityDocument<T>,
): CanonicalArtifact<T> {
  const validated = deepFreeze(
    validateWithSchema(identity, identityDocumentSchema) as unknown as IdentityDocument<T>,
  );
  return deepFreeze({
    identity: validated,
    contentHash: identityHash(validated as JsonValue),
  });
}

export function validateCanonicalArtifact(input: unknown): CanonicalArtifact<JsonValue> {
  return validateArtifactWithSchema(input, canonicalArtifactSchema) as CanonicalArtifact<JsonValue>;
}

export function validateFormatArtifact(input: unknown): FormatArtifact {
  return validateArtifactWithSchema(input, formatArtifactSchema) as FormatArtifact;
}

export function validateAuthorityBundle(input: unknown): AuthorityBundle {
  return validateArtifactWithSchema(input, authorityBundleSchema) as AuthorityBundle;
}

function validateLimits(limits: AuthorityJsonLimits): void {
  const maxima: AuthorityJsonLimits = {
    maxBytes: DEFAULT_AUTHORITY_JSON_LIMITS.maxBytes,
    maxDepth: MAX_CANONICAL_DEPTH,
    maxRecords: MAX_CANONICAL_NODES,
    maxDiagnostics: DEFAULT_AUTHORITY_JSON_LIMITS.maxDiagnostics,
  };
  for (const key of ['maxBytes', 'maxDepth', 'maxRecords', 'maxDiagnostics'] as const) {
    const value = limits[key];
    if (!Number.isSafeInteger(value) || value < 1 || value > maxima[key]) {
      raise([
        {
          path: '/limits/' + key,
          code: 'invalid_limit',
          message: key + ' must be a positive integer no greater than the fixed maximum',
        },
      ]);
    }
  }
}

function measure(value: JsonValue, limits: AuthorityJsonLimits): void {
  let records = 0;

  function visit(current: JsonValue, depth: number, path: string): void {
    if (depth > limits.maxDepth) {
      raise([{ path, code: 'max_depth', message: 'JSON exceeds the configured depth limit' }], limits.maxDiagnostics);
    }
    if (current === null || typeof current !== 'object') return;

    const entries: readonly [string, JsonValue][] = Array.isArray(current)
      ? current.map((item, index) => [String(index), item] as const)
      : Object.entries(current);
    records += entries.length;
    if (records > limits.maxRecords) {
      raise([{ path, code: 'max_records', message: 'JSON exceeds the configured record limit' }], limits.maxDiagnostics);
    }
    for (const [segment, child] of entries) {
      const childPath = path + '/' + segment.replaceAll('~', '~0').replaceAll('/', '~1');
      visit(child, depth + 1, childPath);
    }
  }

  visit(value, 0, '');
}

export function parseAuthorityJson(bytes: Uint8Array, limits: AuthorityJsonLimits): JsonValue {
  validateLimits(limits);
  if (bytes.byteLength > limits.maxBytes) {
    raise([{ path: '', code: 'max_bytes', message: 'JSON exceeds the configured byte limit' }], limits.maxDiagnostics);
  }

  let text: string;
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    raise([{ path: '', code: 'invalid_utf8', message: 'authority JSON must be valid UTF-8' }], limits.maxDiagnostics);
  }

  let parsed: JsonValue;
  try {
    parsed = parseJsonWithDuplicateKeyCheck(text);
  } catch (error: unknown) {
    if (error instanceof CanonicalJsonError) raise([diagnosticFromCanonical(error)], limits.maxDiagnostics);
    throw error;
  }
  measure(parsed, limits);

  const stringBytes = Buffer.byteLength(canonicalJson(parsed), 'utf8');
  if (stringBytes > MAX_CANONICAL_STRING_BYTES) {
    raise(
      [{ path: '', code: 'max_string_bytes', message: 'JSON strings exceed the fixed byte limit' }],
      limits.maxDiagnostics,
    );
  }
  return parsed;
}
