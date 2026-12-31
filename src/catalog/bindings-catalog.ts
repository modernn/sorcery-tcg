import { randomUUID } from 'node:crypto';
import { lstat, mkdir, realpath, rename, rm, writeFile } from 'node:fs/promises';
import { basename, dirname, join, resolve } from 'node:path';
import { isDeepStrictEqual } from 'node:util';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { sha256 } from '../authority/hash.ts';
import { loadPrivateCardSnapshot, type PrivateCardSnapshot } from '../authority/private-cards.ts';
import { AuthorityValidationError } from '../authority/schemas.ts';
import { readBoundedWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { loadPrivateScenarioCatalog } from '../commands/run-private-game-check.ts';
import { buildPresetCardPool, presetCardCatalog, type PresetCardBinding } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';

export const BINDINGS_CATALOG = 'catalog/current-bindings.catalog.json';
export const TRACKER_FEED = 'binding-cycles/direct-maps-20260929/spreadsheet-feed.json';
export const MAX_TRACKER_INPUT = 16 * 1024 * 1024;
const PREVIOUS = 'catalog/previous';

/** An error whose message is fixed text or counts, so a command may print it. */
export class TrackerError extends Error {}

/** Every tracker file stays in the repository's own private folder, so a link anywhere on the way is refused. */
export async function privateAuthorityRoot(repositoryRoot: string): Promise<string> {
  const root = resolve(repositoryRoot);
  const authorityRoot = join(root, '.local', 'authority');
  const rootReal = await realpath(root);
  for (const path of [join(root, '.local'), authorityRoot]) {
    if ((await lstat(path)).isSymbolicLink()) throw new TrackerError('the private authority root may not be linked');
  }
  if (await realpath(authorityRoot) !== join(rootReal, '.local', 'authority')) {
    throw new TrackerError('private authority root must be a real directory inside the repository');
  }
  return authorityRoot;
}

/** Creates one level at a time, checking each before going deeper, so nothing is made through a link. */
async function privateDirectory(authorityRoot: string, path: string): Promise<string> {
  let directory = authorityRoot;
  for (const segment of path.split('/')) {
    directory = join(directory, segment);
    await mkdir(directory, { mode: 0o700 }).catch((error: unknown) => {
      if (!(error instanceof Error && 'code' in error && error.code === 'EEXIST')) throw error;
    });
    if (!(await lstat(directory)).isDirectory()) throw new TrackerError('a private tracker directory may not be linked');
  }
  return directory;
}

type CardPool = ReadonlyMap<string, PresetCardBinding>;
export type PresetLoader = (authority: PrivateCardSnapshot, scenarioPath: string) => Promise<CardPool>;

/** The scenario facts in code were checked against this snapshot's exact text, so they bind no other. */
const PRESET_REVISION = 'official-2026-08-27-v4';

const loadPresets: PresetLoader = async (authority, scenarioPath) => authority.revisionId === PRESET_REVISION
  ? buildPresetCardPool(authority, await loadPrivateScenarioCatalog(scenarioPath))
  : new Map();

/** Every card with a binding: scenario facts where they apply, then the reviewed rows. The rest stay unsupported. */
export async function loadBoundCardPool(
  authorityRoot: string,
  authority: PrivateCardSnapshot,
  scenarioPath = join(authorityRoot, 'scenarios', 'vanilla-constructed.json'),
  presets: PresetLoader = loadPresets,
): Promise<CardPool> {
  return loadReviewedCardBindings(authorityRoot, authority, await presets(authority, scenarioPath));
}

/** The catalog is derived: scenario facts, then `bindings/reviewed.json` on top. These are its exact bytes. */
export function bindingsCatalogBytes(authority: PrivateCardSnapshot, pool: CardPool): Buffer {
  return Buffer.from(canonicalJson(presetCardCatalog(authority, pool) as unknown as JsonValue) + '\n');
}

async function readOptional(authorityRoot: string, path: string): Promise<Buffer | null> {
  try {
    const read = await readBoundedWithinAuthorityRoot(authorityRoot, path, MAX_TRACKER_INPUT);
    if (read.status !== 'ok') throw new TrackerError(`${path} must be an ordinary file within the size limit`);
    return Buffer.from(read.bytes);
  } catch (error: unknown) {
    if (error instanceof AuthorityValidationError
      && error.diagnostics.every(({ code }) => code === 'path_not_found')) return null;
    throw error;
  }
}

function parseFeed(text: string): Record<string, JsonValue> {
  const value = parseJsonWithDuplicateKeyCheck(text, {
    validateCanonical: false, maxStringBytes: MAX_TRACKER_INPUT, maxNodes: 500_000,
  });
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw new TrackerError('the tracker feed must be an object');
  }
  return value as Record<string, JsonValue>;
}

function admittedCards(feed: Record<string, JsonValue>): readonly string[] {
  if (!Array.isArray(feed.cards)) throw new TrackerError('the tracker feed has no card list');
  return (feed.cards as readonly Record<string, JsonValue>[])
    .filter(({ status }) => status === 'admitted').map(({ cardId }) => String(cardId)).sort();
}

export type BindingsCatalogState = Readonly<{
  boundCardCount: number;
  catalogHash: string;
  /** The file holds exactly what the reviewed data gives now. */
  catalogCurrent: boolean;
  /** The tracker feed names this exact catalog. */
  feedPinsCatalog: boolean;
}>;

type Derived = Readonly<{
  authorityRoot: string;
  bytes: Buffer;
  existing: Buffer | null;
  feed: Buffer;
  feedValue: Record<string, JsonValue>;
  boundIds: readonly string[];
  authority: PrivateCardSnapshot;
  state: BindingsCatalogState;
}>;

async function derive(repositoryRoot: string, presets: PresetLoader): Promise<Derived> {
  const root = resolve(repositoryRoot);
  const authorityRoot = await privateAuthorityRoot(root);
  const scenarioPath = join(authorityRoot, 'scenarios', 'vanilla-constructed.json');
  const authority = await loadPrivateCardSnapshot(scenarioPath, root);
  const pool = await loadBoundCardPool(authorityRoot, authority, scenarioPath, presets);
  const bytes = bindingsCatalogBytes(authority, pool);
  const catalogHash = sha256(bytes);
  const feed = await readOptional(authorityRoot, TRACKER_FEED);
  if (feed === null) throw new TrackerError('the tracker feed is missing');
  const feedValue = parseFeed(feed.toString('utf8'));
  const existing = await readOptional(authorityRoot, BINDINGS_CATALOG);
  return {
    authorityRoot, bytes, existing, feed, feedValue, authority, boundIds: [...pool.keys()].sort(),
    state: {
      boundCardCount: pool.size,
      catalogHash,
      catalogCurrent: existing?.equals(bytes) ?? false,
      feedPinsCatalog: feedValue.baselineCatalogHash === catalogHash,
    },
  };
}

/** Compares the stored catalog with the reviewed data. Writes nothing. */
export async function checkBindingsCatalog(
  repositoryRoot = process.cwd(),
  presets: PresetLoader = loadPresets,
): Promise<BindingsCatalogState> {
  return (await derive(repositoryRoot, presets)).state;
}

/** Writes beside the target first, so the final rename is all that is left to do. */
async function stageFile(authorityRoot: string, path: string, bytes: Uint8Array) {
  const target = join(await privateDirectory(authorityRoot, dirname(path)), basename(path));
  const temporary = `${target}.${randomUUID()}.tmp`;
  const discard = () => rm(temporary, { force: true });
  try {
    await writeFile(temporary, bytes, { flag: 'wx', mode: 0o600 });
  } catch (error: unknown) {
    await discard();
    throw error;
  }
  return { discard, publish: () => rename(temporary, target) };
}

/** Keeps the replaced file under its own hash, so a rebuild never loses one. */
async function keepPrevious(authorityRoot: string, kind: string, bytes: Uint8Array): Promise<string> {
  const path = `${PREVIOUS}/${sha256(bytes).slice('sha256:'.length)}.${kind}.json`;
  const kept = await readOptional(authorityRoot, path);
  if (kept === null) await (await stageFile(authorityRoot, path, bytes)).publish();
  else if (!kept.equals(Buffer.from(bytes))) throw new TrackerError('a kept copy differs from the hash in its name');
  return path;
}

/** The feed with only its top-level catalog hash changed, checked by reading the result back. */
function repinnedFeed(feed: Buffer, feedValue: Record<string, JsonValue>, catalogHash: string): Buffer {
  const pinned = feedValue.baselineCatalogHash;
  if (typeof pinned !== 'string' || !/^sha256:[a-f0-9]{64}$/u.test(pinned)) {
    throw new TrackerError('the tracker feed has no catalog hash');
  }
  const text = feed.toString('utf8').replace(new RegExp(`("baselineCatalogHash"\\s*:\\s*")${pinned}(")`, 'gu'),
    (_match, before: string, after: string) => before + catalogHash + after);
  if (!isDeepStrictEqual(parseFeed(text), { ...feedValue, baselineCatalogHash: catalogHash })) {
    throw new TrackerError('the tracker feed does not name its catalog hash exactly once');
  }
  return Buffer.from(text);
}

/**
 * Rebuilds the catalog from the reviewed data and points the tracker feed at it. Only the feed's
 * catalog hash changes. A feed that disagrees about which cards are admitted needs a decision
 * first, so nothing is written.
 *
 * Both files are staged before either is replaced, and a failed second replacement puts the feed back.
 * If the process dies between the two, sync refuses the pair and running the rebuild again completes it.
 */
export async function rebuildBindingsCatalog(
  repositoryRoot = process.cwd(),
  presets: PresetLoader = loadPresets,
): Promise<BindingsCatalogState & Readonly<{ previous: readonly string[] }>> {
  const { authorityRoot, authority, boundIds, bytes, existing, feed, feedValue, state } =
    await derive(repositoryRoot, presets);
  if (feedValue.authorityHash !== authority.authorityHash || feedValue.revisionId !== authority.revisionId) {
    throw new TrackerError('the tracker feed describes another card snapshot');
  }
  if (canonicalJson([...admittedCards(feedValue)]) !== canonicalJson([...boundIds])) {
    throw new TrackerError('the tracker feed admits other cards than the reviewed data; update the feed first');
  }
  const newFeed = state.feedPinsCatalog ? null : repinnedFeed(feed, feedValue, state.catalogHash);
  const previous: string[] = [];
  if (newFeed !== null) previous.push(await keepPrevious(authorityRoot, 'feed', feed));
  if (existing !== null && !state.catalogCurrent) previous.push(await keepPrevious(authorityRoot, 'catalog', existing));

  const staged: Awaited<ReturnType<typeof stageFile>>[] = [];
  const stage = async (path: string, content: Uint8Array) => {
    const file = await stageFile(authorityRoot, path, content);
    staged.push(file);
    return file;
  };
  try {
    const feedFile = newFeed === null ? null : await stage(TRACKER_FEED, newFeed);
    const undoFeed = newFeed === null ? null : await stage(TRACKER_FEED, feed);
    const catalogFile = state.catalogCurrent ? null : await stage(BINDINGS_CATALOG, bytes);
    await feedFile?.publish();
    try {
      await catalogFile?.publish();
    } catch (error: unknown) {
      await undoFeed?.publish();
      throw error;
    }
  } finally {
    for (const file of staged) await file.discard();
  }
  return { ...state, catalogCurrent: true, feedPinsCatalog: true, previous };
}
