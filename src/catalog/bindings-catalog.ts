import { randomUUID } from 'node:crypto';
import { mkdir, rename, rm, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { sha256 } from '../authority/hash.ts';
import { loadPrivateCardSnapshot, type PrivateCardSnapshot } from '../authority/private-cards.ts';
import { AuthorityValidationError } from '../authority/schemas.ts';
import { readBoundedWithinAuthorityRoot, resolveWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { loadPrivateScenarioCatalog } from '../commands/run-private-game-check.ts';
import { buildPresetCardPool, presetCardCatalog, type PresetCardBinding } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';

export const BINDINGS_CATALOG = 'catalog/current-bindings.catalog.json';
export const TRACKER_FEED = 'binding-cycles/direct-maps-20260929/spreadsheet-feed.json';
export const MAX_TRACKER_INPUT = 16 * 1024 * 1024;
const PREVIOUS = 'catalog/previous';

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
    if (read.status !== 'ok') throw new Error(`${path} must be an ordinary file within the size limit`);
    return Buffer.from(read.bytes);
  } catch (error: unknown) {
    if (error instanceof AuthorityValidationError
      && error.diagnostics.every(({ code }) => code === 'path_not_found')) return null;
    throw error;
  }
}

function admittedCards(feed: Record<string, JsonValue>): readonly string[] {
  if (!Array.isArray(feed.cards)) throw new Error('the tracker feed has no card list');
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
  const authorityRoot = join(root, '.local', 'authority');
  const scenarioPath = join(authorityRoot, 'scenarios', 'vanilla-constructed.json');
  const authority = await loadPrivateCardSnapshot(scenarioPath, root);
  const pool = await loadBoundCardPool(authorityRoot, authority, scenarioPath, presets);
  const bytes = bindingsCatalogBytes(authority, pool);
  const catalogHash = sha256(bytes);
  const feed = await readOptional(authorityRoot, TRACKER_FEED);
  if (feed === null) throw new Error('the tracker feed is missing');
  const feedValue = parseJsonWithDuplicateKeyCheck(feed.toString('utf8'), {
    validateCanonical: false, maxStringBytes: MAX_TRACKER_INPUT, maxNodes: 500_000,
  }) as Record<string, JsonValue>;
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

async function replaceFile(authorityRoot: string, path: string, bytes: Uint8Array): Promise<void> {
  const directory = await resolveWithinAuthorityRoot(authorityRoot, dirname(path));
  const target = join(directory, path.slice(dirname(path).length + 1));
  const temporary = `${target}.${randomUUID()}.tmp`;
  try {
    await writeFile(temporary, bytes, { flag: 'wx', mode: 0o600 });
    await rename(temporary, target);
  } finally {
    await rm(temporary, { force: true });
  }
}

/** Keeps the replaced file under its own hash, so a rebuild never loses one. */
async function keepPrevious(authorityRoot: string, kind: string, bytes: Uint8Array): Promise<string> {
  const path = `${PREVIOUS}/${sha256(bytes).slice('sha256:'.length)}.${kind}.json`;
  await mkdir(join(authorityRoot, PREVIOUS), { recursive: true, mode: 0o700 });
  const kept = await readOptional(authorityRoot, path);
  if (kept === null) await replaceFile(authorityRoot, path, bytes);
  else if (!kept.equals(Buffer.from(bytes))) throw new Error('a kept copy differs from the hash in its name');
  return path;
}

/**
 * Rebuilds the catalog from the reviewed data and points the tracker feed at it. Only the feed's
 * catalog hash changes. A feed that disagrees about which cards are admitted needs a decision
 * first, so nothing is written.
 */
export async function rebuildBindingsCatalog(
  repositoryRoot = process.cwd(),
  presets: PresetLoader = loadPresets,
): Promise<BindingsCatalogState & Readonly<{ previous: readonly string[] }>> {
  const { authorityRoot, authority, boundIds, bytes, existing, feed, feedValue, state } =
    await derive(repositoryRoot, presets);
  if (feedValue.authorityHash !== authority.authorityHash || feedValue.revisionId !== authority.revisionId) {
    throw new Error('the tracker feed describes another card snapshot');
  }
  if (canonicalJson([...admittedCards(feedValue)]) !== canonicalJson([...boundIds])) {
    throw new Error('the tracker feed admits other cards than the reviewed data; update the feed first');
  }
  const previous: string[] = [];
  if (!state.feedPinsCatalog) {
    const pinned = feedValue.baselineCatalogHash;
    const text = feed.toString('utf8');
    if (typeof pinned !== 'string' || !/^sha256:[a-f0-9]{64}$/u.test(pinned)) {
      throw new Error('the tracker feed has no catalog hash');
    }
    const field = new RegExp(`("baselineCatalogHash"\\s*:\\s*")${pinned}(")`, 'gu');
    if ([...text.matchAll(field)].length !== 1) throw new Error('the tracker feed must name its catalog hash once');
    previous.push(await keepPrevious(authorityRoot, 'feed', feed));
    if (existing !== null && !state.catalogCurrent) previous.push(await keepPrevious(authorityRoot, 'catalog', existing));
    await replaceFile(authorityRoot, TRACKER_FEED,
      Buffer.from(text.replace(field, (_match, before: string, after: string) => before + state.catalogHash + after)));
  } else if (existing !== null && !state.catalogCurrent) {
    previous.push(await keepPrevious(authorityRoot, 'catalog', existing));
  }
  if (!state.catalogCurrent) await replaceFile(authorityRoot, BINDINGS_CATALOG, bytes);
  return { ...state, catalogCurrent: true, feedPinsCatalog: true, previous };
}
