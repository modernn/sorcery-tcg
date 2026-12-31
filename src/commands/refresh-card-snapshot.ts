import { lstat, mkdir, realpath, rm, writeFile } from 'node:fs/promises';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

import { canonicalJson, type JsonValue } from '../authority/canonical-json.ts';
import { identityHash, sha256 } from '../authority/hash.ts';
import { cardSnapshotArtifact, normalizeCards } from '../authority/normalize-cards.ts';
import {
  AuthorityValidationError,
  DEFAULT_AUTHORITY_JSON_LIMITS,
  parseAuthorityJson,
  publicDiagnostics,
  validateFormatArtifact,
  validateNormalizedCardSnapshot,
  validateSourceRecord,
  type AuthorityBundle,
  type Diagnostic,
  type Hash,
  type NormalizedCard,
  type SourceRecord,
} from '../authority/schemas.ts';
import {
  readBoundedWithinAuthorityRoot,
  validateAuthorityBundle,
} from '../authority/validate-bundle.ts';
import {
  OFFICIAL_CARD_API_URL,
  importAuthority,
  importedBundle,
  importedFormat,
  type ImportAuthorityResult,
} from './import-authority.ts';

const MAX_ADDED_SOURCES = 8;
const MAX_ADDED_SOURCE_BYTES = 256 * 1024 * 1024;
const ADDED_SOURCE_KEYS = [
  'effectiveDate', 'mediaType', 'path', 'retrievedAt', 'sourceId', 'url',
] as const;

export type RefreshCardSnapshotArguments = Readonly<{
  /** The hand-downloaded official card file. */
  cardsPath: string;
  /** When the person downloaded it, as a UTC timestamp. */
  retrievedAt: string;
  /** Exact number of cards the file must contain, counted independently. */
  expectedCardCount: number;
  /** The existing revision to refresh, at `<private root>/revisions/<id>`. It is read, never written. */
  baseRevisionPath: string;
  expectedBaseRootHash: Hash;
  /** New directory for the derived, locked importer inputs. Inside the private root, outside `revisions`. */
  inputRoot: string;
  /** The private root's `revisions`, or a directory elsewhere inside the private root. */
  outputRoot: string;
  revisionId: string;
  /** Optional JSON list of further hand-downloaded documents, such as a new rulebook. */
  addedSourcesPath?: string;
}>;

/** Names stay in memory for private callers; the command prints counts only. */
export type CardSnapshotChanges = Readonly<{
  added: readonly string[];
  changed: readonly Readonly<{
    name: string;
    fields: readonly string[];
    /** Fields that held a value before and are now blank, or lists that lost an entry, at any depth. */
    lostFields: readonly string[];
  }>[];
  /** Includes cards whose rules text differs only in line endings. */
  unchangedCount: number;
  /** Cards that print an attack but no defense. The blank is kept, never filled in. */
  attackWithoutDefense: readonly string[];
  /** Cards with a second face. The snapshot holds it, but bindings to these cards are refused. */
  twoSided: readonly string[];
}>;

export type RefreshCardSnapshotResult = ImportAuthorityResult & Readonly<{
  cardCount: number;
  changes: CardSnapshotChanges;
}>;

function fail(path: string, code: string, message: string): never {
  throw new AuthorityValidationError([{ path, code, message }]);
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

async function readInput(path: string, maxBytes: number, diagnosticPath: string): Promise<Uint8Array> {
  const absolute = resolve(path);
  let read: Awaited<ReturnType<typeof readBoundedWithinAuthorityRoot>>;
  try {
    read = await readBoundedWithinAuthorityRoot(dirname(absolute), basename(absolute), maxBytes);
  } catch (error: unknown) {
    if (!(error instanceof AuthorityValidationError)) throw error;
    fail(diagnosticPath, error.diagnostics[0]!.code, error.diagnostics[0]!.message);
  }
  if (read.status === 'not-file') fail(diagnosticPath, 'path_not_file', 'input path must be a regular file');
  if (read.status === 'too-large') fail(diagnosticPath, 'max_bytes', 'input exceeds the fixed byte limit');
  if (read.status === 'unreadable') fail(diagnosticPath, 'path_unreadable', 'input file cannot be read');
  return read.bytes;
}

function verbatimSource(
  fields: Readonly<{
    sourceId: string;
    url: string;
    retrievedAt: string;
    effectiveDate: string | null;
    mediaType: string;
  }>,
  bytes: Uint8Array,
): SourceRecord {
  const byteHash = sha256(bytes);
  return validateSourceRecord({
    ...fields,
    authorityClass: 'official',
    byteHash,
    derivation: { method: 'verbatim', parentByteHashes: [], notes: 'Downloaded by hand by the project owner.' },
    licenseStatus: 'permission-required',
    storageMode: 'manifest-only',
    storagePolicy: 'prohibited',
    durableLocator: `urn:${byteHash}`,
    acquisitionProcedureHash: null,
  });
}

async function readAddedSources(path: string): Promise<readonly SourceRecord[]> {
  const document = parseAuthorityJson(
    await readInput(path, DEFAULT_AUTHORITY_JSON_LIMITS.maxBytes, '/addedSources'),
    DEFAULT_AUTHORITY_JSON_LIMITS,
  );
  if (!Array.isArray(document) || document.length > MAX_ADDED_SOURCES) {
    fail('/addedSources', 'invalid_added_sources', 'added sources must be a short JSON array');
  }
  const sources: SourceRecord[] = [];
  for (const [index, value] of (document as readonly JsonValue[]).entries()) {
    const at = `/addedSources/${index}`;
    if (value === null || typeof value !== 'object' || Array.isArray(value)
      || canonicalJson(Object.keys(value).sort(compareText)) !== canonicalJson([...ADDED_SOURCE_KEYS])) {
      fail(at, 'unrecognized_key', 'added source must contain exactly the documented keys');
    }
    const { path: sourcePath, ...fields } = value as Readonly<Record<string, JsonValue>>;
    if (typeof sourcePath !== 'string') fail(at + '/path', 'invalid_type', 'path must be a string');
    const bytes = await readInput(resolve(dirname(resolve(path)), sourcePath), MAX_ADDED_SOURCE_BYTES, at + '/path');
    try {
      sources.push(verbatimSource(fields as Parameters<typeof verbatimSource>[0], bytes));
    } catch (error: unknown) {
      if (!(error instanceof AuthorityValidationError)) throw error;
      throw new AuthorityValidationError(
        error.diagnostics.map((diagnostic) => ({ ...diagnostic, path: at + diagnostic.path })),
      );
    }
  }
  return sources;
}

/**
 * A refresh rebuilds a revision from its cards, formats and sources. Anything else the base records, such as
 * rules, precedence or extra references, would vanish silently, so the base must be exactly what an import
 * of those three writes. Returns the source of the cards being replaced.
 */
function requireReproducibleBase(bundle: AuthorityBundle, revisionId: string): SourceRecord {
  const { artifacts, inputRootHash, sources } = bundle.identity.payload;
  const recordedSource = ({ identity }: AuthorityBundle['identity']['payload']['artifacts'][number]) =>
    sources.find(({ sourceId }) => sourceId === identity.sourceRefs[0]?.sourceId);
  const cards = artifacts.find(({ identity }) => identity.artifactKind === 'card-snapshot');
  const cardSource = cards && recordedSource(cards);
  const formats = artifacts.filter(({ identity }) => identity.artifactKind === 'format').map((artifact) => {
    const source = recordedSource(artifact);
    return source && importedFormat(artifact.identity.stableId, source, artifact.identity.payload);
  }).filter((format) => format !== undefined);
  if (cards === undefined || cardSource === undefined || inputRootHash === null
    || importedBundle({
      revisionId, inputRootHash, sources, cards: cardSnapshotArtifact(cardSource, cards.identity.payload), formats,
    }).bundle.contentHash !== bundle.contentHash) {
    fail('/baseRevision/artifacts', 'unsupported_base_artifacts', 'base revision holds records a card refresh cannot carry forward');
  }
  return cardSource;
}

/** Carries the base formats forward, adding a source record when their bytes have to be re-serialised. */
function baseFormatInput(bundle: AuthorityBundle): Readonly<{ bytes: Uint8Array; addedSource: SourceRecord | null }> {
  const { artifacts, sources } = bundle.identity.payload;
  const formats = artifacts
    .filter((artifact) => artifact.identity.artifactKind === 'format')
    .map((artifact) => validateFormatArtifact(artifact));
  const sourceIds = new Set(formats.map(({ identity }) => identity.sourceRefs[0]?.sourceId));
  const source = sources.find(({ sourceId }) => sourceIds.has(sourceId));
  if (sourceIds.size !== 1 || source === undefined) {
    fail('/baseRevision/formats', 'invalid_base_formats', 'base formats must share one recorded source');
  }
  const serialize = (sourceId: string) => new TextEncoder().encode(canonicalJson({
    formats: formats.map(({ identity }) => ({ stableId: identity.stableId, sourceId, definition: identity.payload })),
  } as unknown as JsonValue));
  const same = serialize(source.sourceId);
  if (sha256(same) === source.byteHash) return { bytes: same, addedSource: null };

  const sourceId = `${source.sourceId}.canonical`;
  const bytes = serialize(sourceId);
  const byteHash = sha256(bytes);
  return {
    bytes,
    addedSource: validateSourceRecord({
      sourceId,
      url: source.url,
      authorityClass: source.authorityClass,
      retrievedAt: source.retrievedAt,
      effectiveDate: source.effectiveDate,
      mediaType: 'application/json',
      byteHash,
      derivation: {
        method: 'normalized', parentByteHashes: [source.byteHash], notes: 'Same definitions in canonical JSON.',
      },
      licenseStatus: source.licenseStatus,
      storageMode: 'manifest-only',
      storagePolicy: 'prohibited',
      durableLocator: `urn:${byteHash}`,
      acquisitionProcedureHash: null,
    }),
  };
}

function isWithin(parent: string, candidate: string): boolean {
  const difference = relative(parent, candidate);
  return difference === '' || (difference !== '..' && !difference.startsWith(`..${sep}`) && !isAbsolute(difference));
}

/** Resolves links in the part of the path that exists, so a link can't lead out of the boundary. */
async function realDestination(path: string): Promise<string> {
  const absolute = resolve(path);
  try {
    return await realpath(absolute);
  } catch (error: unknown) {
    if (!(error instanceof Error && 'code' in error && error.code === 'ENOENT') || dirname(absolute) === absolute) {
      fail('/outputRoot', 'path_unreadable', 'destination cannot be resolved');
    }
    return join(await realDestination(dirname(absolute)), basename(absolute));
  }
}

/** Revisions and locked inputs may live anywhere under the private root. Each has an exact file set. */
async function refuseInsideFinishedDirectory(path: string, destination: string, privateRoot: string): Promise<void> {
  for (let directory = destination; directory !== privateRoot; directory = dirname(directory)) {
    for (const marker of ['bundle.json', 'input-lock.json']) {
      try {
        await lstat(join(directory, marker));
      } catch (error: unknown) {
        if (error instanceof Error && 'code' in error && error.code === 'ENOENT') continue;
        fail(path, 'path_unreadable', 'destination cannot be inspected');
      }
      fail(path, 'invalid_destination', 'destination is inside an existing revision or locked input');
    }
  }
}

/** Every byte written must stay under `.local/authority`, clear of existing revisions. */
async function privateDestinations(
  args: RefreshCardSnapshotArguments,
): Promise<Readonly<{ baseRoot: string; inputRoot: string; outputRoot: string }>> {
  let baseRoot: string;
  try {
    baseRoot = await realpath(args.baseRevisionPath);
  } catch {
    fail('/baseRevision', 'path_unreadable', 'base revision cannot be resolved');
  }
  const revisions = dirname(baseRoot);
  const privateRoot = dirname(revisions);
  if (basename(revisions) !== 'revisions' || basename(privateRoot) !== 'authority'
    || basename(dirname(privateRoot)) !== '.local') {
    fail('/baseRevision', 'outside_private_root', 'base revision must be under .local/authority/revisions');
  }
  const inputRoot = await realDestination(args.inputRoot);
  const outputRoot = await realDestination(args.outputRoot);
  if (!isWithin(privateRoot, inputRoot) || isWithin(revisions, inputRoot) || isWithin(inputRoot, revisions)) {
    fail('/inputRoot', 'invalid_destination', 'input root must be under .local/authority and outside its revisions');
  }
  if (!isWithin(privateRoot, outputRoot) || (outputRoot !== revisions && isWithin(revisions, outputRoot))
    || outputRoot === privateRoot) {
    fail('/outputRoot', 'invalid_destination', 'output root must be the private revisions directory or separate from it');
  }
  for (const [path, destination] of [['/inputRoot', inputRoot], ['/outputRoot', outputRoot]] as const) {
    await refuseInsideFinishedDirectory(path, destination, privateRoot);
  }
  if (isWithin(inputRoot, outputRoot) || isWithin(outputRoot, inputRoot)) {
    fail('/outputRoot', 'invalid_destination', 'input and output roots may not overlap');
  }
  return { baseRoot, inputRoot, outputRoot };
}

function comparable(value: JsonValue): string {
  return canonicalJson(typeof value === 'string' ? value.replaceAll('\r\n', '\n') : value);
}

function lostValue(previous: JsonValue, current: JsonValue): boolean {
  if (previous === null || previous === '') return false;
  if (current === null || current === '') return true;
  if (Array.isArray(previous)) {
    return Array.isArray(current) && previous.some((entry) => !current.includes(entry));
  }
  if (typeof previous === 'object' && typeof current === 'object' && !Array.isArray(current)) {
    const next = current as Readonly<Record<string, JsonValue>>;
    return Object.entries(previous).some(([key, value]) => lostValue(value, next[key] ?? null));
  }
  return false;
}

/**
 * A card's stable ID comes from its earliest printing, and decks and bindings refer to it.
 * A refresh may add or revise cards but must keep every existing ID.
 */
export function compareCardSnapshots(
  before: readonly NormalizedCard[],
  after: readonly NormalizedCard[],
): CardSnapshotChanges {
  const afterById = new Map(after.map((card) => [card.stableId, card]));
  const beforeById = new Map(before.map((card) => [card.stableId, card]));
  const lost = before.filter(({ stableId }) => !afterById.has(stableId)).length;
  if (lost > 0) {
    fail('/cards', 'card_identity_lost', `${lost} existing card identities are missing from the new card file`);
  }
  // Older card files lack these details, so going back to one would drop them.
  const detailsLost = before.filter(({ stableId, officialDetails }) =>
    officialDetails !== undefined && afterById.get(stableId)?.officialDetails === undefined).length;
  if (detailsLost > 0) {
    fail('/cards', 'official_details_lost', `${detailsLost} cards would lose their official details`);
  }
  const added: string[] = [];
  const changed: CardSnapshotChanges['changed'][number][] = [];
  for (const card of after) {
    const previous = beforeById.get(card.stableId);
    if (previous === undefined) {
      added.push(card.name);
      continue;
    }
    const fields = (Object.keys(card) as (keyof NormalizedCard)[])
      // Details the older file never gave are new information about the card, not a change to it.
      .filter((field) => field in previous &&
        comparable(card[field] as JsonValue) !== comparable(previous[field] as JsonValue))
      .sort(compareText);
    if (fields.length > 0) {
      const lostFields = fields.filter((field) =>
        lostValue(previous[field] as JsonValue, card[field] as JsonValue));
      changed.push({ name: card.name, fields, lostFields });
    }
  }
  return {
    added: added.sort(compareText),
    changed: changed.sort((left, right) => compareText(left.name, right.name)),
    unchangedCount: after.length - added.length - changed.length,
    attackWithoutDefense: after
      .filter(({ attack, defense }) => attack !== null && defense === null)
      .map(({ name }) => name)
      .sort(compareText),
    twoSided: after.filter(({ officialDetails }) => officialDetails?.back).map(({ name }) => name).sort(compareText),
  };
}

/** Builds a new immutable revision from a new card file and an existing revision. */
export async function refreshCardSnapshot(
  args: RefreshCardSnapshotArguments,
): Promise<RefreshCardSnapshotResult> {
  const { baseRoot, inputRoot, outputRoot } = await privateDestinations(args);
  const cardsBytes = await readInput(args.cardsPath, DEFAULT_AUTHORITY_JSON_LIMITS.maxBytes, '/cards');
  const addedSources = args.addedSourcesPath === undefined ? [] : await readAddedSources(args.addedSourcesPath);

  const { bundle } = await validateAuthorityBundle(baseRoot, 'bundle.json', {
    stableId: `bundle:${basename(baseRoot)}`,
    contentHash: args.expectedBaseRootHash,
  });
  const baseSources = bundle.identity.payload.sources;
  const baseCards = bundle.identity.payload.artifacts
    .filter((artifact) => artifact.identity.artifactKind === 'card-snapshot');
  if (baseCards.length !== 1) fail('/baseRevision/cards', 'invalid_base_cards', 'base revision must hold one card snapshot');
  const baseCardSource = requireReproducibleBase(bundle, basename(baseRoot));

  const cardSource = verbatimSource({
    sourceId: `source:official-cards-${args.retrievedAt.slice(0, 10)}`,
    url: OFFICIAL_CARD_API_URL,
    retrievedAt: args.retrievedAt,
    effectiveDate: null,
    mediaType: 'application/json',
  }, cardsBytes);
  const cards = normalizeCards(cardsBytes, cardSource).identity.payload.cards;
  if (cards.length !== args.expectedCardCount) {
    fail('/cards', 'unexpected_card_count', `card file holds ${cards.length} cards, not the expected ${args.expectedCardCount}`);
  }
  const changes = compareCardSnapshots(
    validateNormalizedCardSnapshot(baseCards[0]!.identity.payload).cards,
    cards,
  );

  const formats = baseFormatInput(bundle);
  const inputs = [
    { relativePath: 'cards.raw.json', storageMode: 'manifest-only', bytes: cardsBytes },
    { relativePath: 'formats.json', storageMode: 'stored', bytes: formats.bytes },
    {
      relativePath: 'sources.json',
      storageMode: 'stored',
      bytes: new TextEncoder().encode(canonicalJson({
        sources: [
          ...baseSources.filter(({ sourceId }) => sourceId !== baseCardSource.sourceId),
          cardSource,
          ...(formats.addedSource === null ? [] : [formats.addedSource]),
          ...addedSources,
        ].sort((left, right) => compareText(left.sourceId, right.sourceId)),
      } as unknown as JsonValue)),
    },
  ];
  const files = inputs.map(({ relativePath, storageMode, bytes }) => ({
    relativePath, storageMode, byteHash: sha256(bytes),
  }));
  const inputRootHash = identityHash(files);

  await mkdir(dirname(inputRoot), { recursive: true });
  try {
    await mkdir(inputRoot);
  } catch {
    fail('/inputRoot', 'input_root_unavailable', 'input root must be a new directory');
  }
  try {
    for (const { relativePath, bytes } of inputs) {
      await writeFile(resolve(inputRoot, relativePath), bytes, { flag: 'wx' });
    }
    await writeFile(
      resolve(inputRoot, 'input-lock.json'),
      canonicalJson({ schemaVersion: 1, files, inputRootHash }),
      { flag: 'wx' },
    );
    const imported = await importAuthority({
      inputRoot,
      inputLockPath: 'input-lock.json',
      expectedInputRootHash: inputRootHash,
      outputRoot,
      revisionId: args.revisionId,
    });
    return Object.freeze({ ...imported, cardCount: cards.length, changes });
  } catch (error: unknown) {
    await rm(inputRoot, { recursive: true, force: true });
    throw error;
  }
}

const REFRESH_OPTIONS = {
  cards: { type: 'string' },
  'retrieved-at': { type: 'string' },
  'expected-card-count': { type: 'string' },
  'base-revision': { type: 'string' },
  'expected-base-root-hash': { type: 'string' },
  'input-root': { type: 'string' },
  'output-root': { type: 'string' },
  'revision-id': { type: 'string' },
  'added-sources': { type: 'string' },
} as const;

function parseArguments(argv: readonly string[]): RefreshCardSnapshotArguments {
  try {
    const { values, tokens } = parseArgs({
      args: [...argv], options: REFRESH_OPTIONS, strict: true, allowPositionals: false, tokens: true,
    });
    const { 'added-sources': addedSourcesPath, ...required } = values;
    const expectedCount = required['expected-card-count'] ?? '';
    if (
      tokens.length !== Object.keys(values).length
      || Object.values(values).some((value) => value === '')
      || Object.keys(required).length !== Object.keys(REFRESH_OPTIONS).length - 1
      || !/^[1-9]\d{0,5}$/.test(expectedCount)
    ) throw new Error('invalid arguments');
    return {
      cardsPath: required.cards!,
      retrievedAt: required['retrieved-at']!,
      expectedCardCount: Number(expectedCount),
      baseRevisionPath: required['base-revision']!,
      expectedBaseRootHash: required['expected-base-root-hash'] as Hash,
      inputRoot: required['input-root']!,
      outputRoot: required['output-root']!,
      revisionId: required['revision-id']!,
      ...(addedSourcesPath === undefined ? {} : { addedSourcesPath }),
    };
  } catch {
    return fail('/arguments', 'invalid_arguments', 'provide each documented refresh argument exactly once');
  }
}

export async function runRefreshCardSnapshotCommand(
  argv: readonly string[],
  io: Readonly<{ stdout: (line: string) => void; stderr: (line: string) => void }> = {
    stdout: (line) => process.stdout.write(line + '\n'),
    stderr: (line) => process.stderr.write(line + '\n'),
  },
): Promise<number> {
  try {
    const { bundleId, bundleRootHash, cardCount, changes, verifiedInputRootHash } =
      await refreshCardSnapshot(parseArguments(argv));
    const tally = (fields: readonly string[]): Record<string, number> => {
      const counts: Record<string, number> = {};
      for (const field of fields) counts[field] = (counts[field] ?? 0) + 1;
      return counts;
    };
    io.stdout(canonicalJson({
      addedCount: changes.added.length,
      attackWithoutDefenseCount: changes.attackWithoutDefense.length,
      bundleId,
      bundleRootHash,
      cardCount,
      changedCount: changes.changed.length,
      changedFields: tally(changes.changed.flatMap(({ fields }) => fields)),
      inputRootHash: verifiedInputRootHash,
      lostFields: tally(changes.changed.flatMap(({ lostFields }) => lostFields)),
      twoSidedCount: changes.twoSided.length,
      unchangedCount: changes.unchangedCount,
    }));
    return 0;
  } catch (error: unknown) {
    const diagnostics: readonly Diagnostic[] = error instanceof AuthorityValidationError
      ? error.diagnostics
      : [{ path: '', code: 'internal_error', message: 'card snapshot refresh failed' }];
    for (const diagnostic of publicDiagnostics(diagnostics)) io.stderr(canonicalJson(diagnostic));
    return 1;
  }
}

if (process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  process.exitCode = await runRefreshCardSnapshotCommand(process.argv.slice(2));
}
