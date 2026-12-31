import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fsPromises, {
  access, cp, mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile,
} from 'node:fs/promises';
import { syncBuiltinESMExports } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import test, { type TestContext } from 'node:test';

import { canonicalJson, type JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash, sha256 } from '../../src/authority/hash.ts';
import { normalizeCards } from '../../src/authority/normalize-cards.ts';
import { createCanonicalArtifact } from '../../src/authority/schemas.ts';
import { loadPrivateCardSnapshot } from '../../src/authority/private-cards.ts';
import {
  BINDINGS_CATALOG, TRACKER_FEED, checkBindingsCatalog, loadBoundCardPool, rebuildBindingsCatalog,
} from '../../src/catalog/bindings-catalog.ts';
import { syncPrivateCardTracker } from '../../src/catalog/card-tracker.ts';

const thresholds = { air: 0, earth: 0, fire: 1, water: 0 };
const noPresets = async () => new Map();
const runTracker = (root: string, ...args: string[]) =>
  spawnSync(process.execPath, [resolve('src/commands/card-tracker.ts'), ...args], { cwd: root, encoding: 'utf8' });

/** Two made-up cards, one of them reviewed, with a catalog that was never built. */
async function fixture(t: TestContext) {
  const root = await mkdtemp(join(tmpdir(), 'bindings-catalog-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const authorityRoot = join(root, '.local/authority');
  const revisionId = 'synthetic-catalog';
  const bytes = Buffer.from(JSON.stringify({ cards: ['a', 'b'].map((id) => ({
    sourceCardId: id, name: `Synthetic ${id}`, cardType: 'minion', elements: ['fire'], rarity: 'ordinary', manaCost: 1,
    attack: 1, defense: 1, life: null, thresholds, rulesText: '', subtypes: ['Mortal'],
    printingSlugs: [`synthetic-${id}`], releasedAt: null,
  })) }));
  const source = { sourceId: 'source:synthetic-catalog', byteHash: sha256(bytes) };
  const snapshot = normalizeCards(bytes, {
    ...source, url: 'https://example.invalid/cards', authorityClass: 'community-provenance',
    retrievedAt: '2026-01-01T00:00:00Z', effectiveDate: '2026-01-01', mediaType: 'application/json',
    derivation: { method: 'verbatim', parentByteHashes: [], notes: 'synthetic' }, licenseStatus: 'reference-only',
    storageMode: 'manifest-only', storagePolicy: 'prohibited', durableLocator: `urn:${source.byteHash}`,
    acquisitionProcedureHash: null,
  });
  const format = createCanonicalArtifact({ artifactKind: 'format', stableId: 'format:synthetic', schemaVersion: 1,
    parentRefs: [], sourceRefs: [source], payload: {
      name: 'Constructed', effectiveDate: '2026-01-01', scope: null, parentFormatStableId: null, avatarCount: 1,
      spellbookMinimum: 0, atlasMinimum: 0, copyLimits: { ordinary: 4, exceptional: 3, elite: 2, unique: 1 },
    } });
  const write = async (path: string, value: unknown) => {
    await mkdir(dirname(join(authorityRoot, path)), { recursive: true });
    await writeFile(join(authorityRoot, path), typeof value === 'string' ? value : canonicalJson(value as JsonValue));
  };
  const card = snapshot.identity.payload.cards[0]!;
  const other = snapshot.identity.payload.cards[1]!;
  const reviewed = (extra: object) => write('bindings/reviewed.json', {
    schemaVersion: 1, authorityHash: snapshot.contentHash, revisionId, cards: [{
      cardId: card.stableId, sourceCardHash: identityHash(card as unknown as JsonValue),
      facts: { cardType: 'minion', attack: 1, defense: 1, manaCost: 1, thresholds, subtypes: ['Mortal'], ordinary: true, ...extra },
      review: { entireRulesText: true, proofs: ['synthetic'] },
    }],
  });
  const oldHash = `sha256:${'1'.repeat(64)}`;
  // Hand-formatted on purpose: a rebuild must leave the rest of the feed as it was.
  const feed = (admitted: string) => `{ "revisionId": "${revisionId}",\n  "authorityHash": "${snapshot.contentHash}",
  "baselineCatalogHash" : "${oldHash}",
  "cards": [${[card, other].map(({ stableId }) =>
    `{"cardId":"${stableId}","status":"${stableId === admitted ? 'admitted' : 'remaining'}"}`).join(', ')}], "groups": [] }\n`;
  await write('scenarios/vanilla-constructed.json', { revisionId });
  await write(`revisions/${revisionId}/cards.normalized.json`, snapshot);
  await write(`revisions/${revisionId}/formats.json`, { formats: [format] });
  await write(TRACKER_FEED, feed(card.stableId));
  await reviewed({});
  return { root, authorityRoot, card, other, reviewed, feed, write, oldHash,
    read: (path: string) => readFile(join(authorityRoot, path), 'utf8') };
}

test('the binding catalog is rebuilt from reviewed data, keeps old copies and repoints only the feed hash', async (t) => {
  const { root, authorityRoot, card, reviewed, feed, read, oldHash } = await fixture(t);
  assert.equal((await checkBindingsCatalog(root, noPresets)).catalogCurrent, false);
  await assert.rejects(access(join(authorityRoot, 'catalog')), { code: 'ENOENT' });

  const first = await rebuildBindingsCatalog(root, noPresets);
  const firstCatalog = await read(BINDINGS_CATALOG);
  assert.equal(sha256(Buffer.from(firstCatalog)), first.catalogHash);
  assert.equal(await read(TRACKER_FEED), feed(card.stableId).replace(oldHash, first.catalogHash));
  assert.equal(await read(first.previous[0]!), feed(card.stableId));
  const { previous, ...state } = first;
  assert.equal(previous.length, 1);
  assert.deepEqual(await checkBindingsCatalog(root, noPresets), state);
  assert.deepEqual((await rebuildBindingsCatalog(root, noPresets)).previous, []);

  // A corrected fact makes the stored copy stale until it is rebuilt.
  await reviewed({ airborne: true });
  const stale = await checkBindingsCatalog(root, noPresets);
  assert.deepEqual([stale.catalogCurrent, stale.feedPinsCatalog], [false, false]);
  assert.equal(await read(BINDINGS_CATALOG), firstCatalog);
  const second = await rebuildBindingsCatalog(root, noPresets);
  const kept = second.previous.find((path) => path.endsWith('.catalog.json'))!;
  assert.equal(await read(kept), firstCatalog);
  const cards = (JSON.parse(await read(BINDINGS_CATALOG)) as { cards: { cardId: string; facts: { airborne?: boolean } }[] }).cards;
  assert.equal(cards.find(({ cardId }) => cardId === card.stableId)?.facts.airborne, true);
  assert.deepEqual((await readdir(join(authorityRoot, 'catalog'))).sort(), ['current-bindings.catalog.json', 'previous']);
});

test('an edited catalog fails the check, and a feed that admits other cards stops the rebuild', async (t) => {
  const { root, authorityRoot, other, feed, read, write } = await fixture(t);
  await rebuildBindingsCatalog(root, noPresets);
  const good = await read(BINDINGS_CATALOG);
  await write(BINDINGS_CATALOG, good.replace('Synthetic a', 'Edited'));
  assert.equal((await checkBindingsCatalog(root, noPresets)).catalogCurrent, false);

  await write(TRACKER_FEED, feed(other.stableId));
  const before = await readdir(join(authorityRoot, 'catalog'), { recursive: true });
  await assert.rejects(rebuildBindingsCatalog(root, noPresets), /admits other cards/);
  assert.deepEqual(await readdir(join(authorityRoot, 'catalog'), { recursive: true }), before);
  assert.equal(await read(TRACKER_FEED), feed(other.stableId));
});

test('tracker sync refuses a catalog that differs from the reviewed data, even when the feed names it', async (t) => {
  const { root, reviewed, read, write } = await fixture(t);
  await write('codex/official-codex.snapshot.json', { entries: [], primaryEntryCount: 0, subentryCount: 0, totalEntryCount: 0 });
  await rebuildBindingsCatalog(root, noPresets);
  const catalog = await read(BINDINGS_CATALOG);
  await reviewed({ airborne: true });
  await assert.rejects(syncPrivateCardTracker(root, noPresets), /out of date with the reviewed data/);
  assert.equal(await read(BINDINGS_CATALOG), catalog);
  // Once rebuilt, sync gets past the comparison to the Codex count that this small fixture can't meet.
  await rebuildBindingsCatalog(root, noPresets);
  await assert.rejects(syncPrivateCardTracker(root, noPresets), /281-entry/);
});

test('on a snapshot the scenarios were not checked against, only reviewed rows bind cards', async (t) => {
  const { root, authorityRoot, card } = await fixture(t);
  const authority = await loadPrivateCardSnapshot(join(authorityRoot, 'scenarios/vanilla-constructed.json'), root);
  assert.deepEqual([...(await loadBoundCardPool(authorityRoot, authority)).keys()], [card.stableId]);
  await rm(join(authorityRoot, 'bindings/reviewed.json'));
  assert.equal((await loadBoundCardPool(authorityRoot, authority)).size, 0);
});

test('sync records a source-only review without binding its card, and never drops it quietly', async (t) => {
  const { root, authorityRoot, card, other, write, oldHash } = await fixture(t);
  const { authorityHash, revisionId } = await loadPrivateCardSnapshot(join(authorityRoot, 'scenarios/vanilla-constructed.json'), root);
  const cardHash = (value: unknown) => identityHash(value as JsonValue);
  await write('codex/official-codex.snapshot.json', {
    primaryEntryCount: 281, subentryCount: 0, totalEntryCount: 281,
    entries: Array.from({ length: 281 }, (_, index) => ({
      id: `entry-${index}`, title: `Entry ${index}`, url: `https://example.invalid/${index}`, content: [], text: '', subentries: [],
    })),
  });
  const writeFeed = (nativeProofReferences: string[]) => write(TRACKER_FEED, {
    authorityHash, revisionId, baselineCatalogHash: oldHash, groups: [], cards: [card, other].map((value) => ({
      cardId: value.stableId, name: value.name, cardType: value.cardType, source: { sourceCardHash: cardHash(value) },
      status: value === card ? 'admitted' : 'remaining', reviewStatus: 'pending', validationStatus: 'not-revalidated',
      validationReady: false, dependencyGroups: [], explicitBlockers: [], selectedDeckFrequency: null, requirements: [],
      nativeProofReferences, directCodexReferences: [],
    })),
  });
  await writeFeed(['proof one', 'proof two']);
  for (const path of ['Cargo.lock', 'crates/sorcery-engine/Cargo.toml', 'crates/sorcery-engine/src/lib.rs', 'crates/sorcery-engine/tests/a.rs']) {
    await mkdir(dirname(join(root, path)), { recursive: true });
    await writeFile(join(root, path), '');
  }
  await rebuildBindingsCatalog(root, noPresets);
  const sync = () => syncPrivateCardTracker(root, noPresets);
  const SOURCE_ONLY = 'bindings/source-only-reviews.json';
  const sourceOnly = (row: object, extra: object = {}) => write(SOURCE_ONLY, {
    schemaVersion: 1, authorityHash, revisionId,
    cards: [{ cardId: other.stableId, sourceCardHash: cardHash(other), proofs: ['synthetic text review'], ...row }], ...extra,
  });
  assert.equal((await sync()).sourceReviewedCount, 1);

  for (const [row, extra] of [
    [{ sourceCardHash: cardHash(card) }],
    [{ cardId: card.stableId, sourceCardHash: cardHash(card) }],
    [{ cardId: 'card:unknown' }],
    [{ proofs: [] }],
    [{ facts: {} }],
    [{}, { revisionId: 'another' }],
  ] as [object, object?][]) {
    await sourceOnly(row, extra);
    await assert.rejects(sync());
  }

  await sourceOnly({});
  const database = join(authorityRoot, 'catalog/card-tracker.sqlite3');
  const references = () => {
    const db = new DatabaseSync(database);
    try {
      return db.prepare('SELECT card_id||source_hash||reference AS row FROM proof_references ORDER BY 1').all().map(({ row }) => row);
    } finally {
      db.close();
    }
  };
  // Evidence recorded against an earlier text of the card is history, not something the feed replaces.
  const history = new DatabaseSync(database);
  history.prepare("INSERT INTO proof_references VALUES (?,?,'old proof','referenced-unverified')").run(card.stableId, oldHash);
  history.close();
  const recorded = references();
  assert.equal(recorded.length, 5);
  const result = await sync();
  assert.deepEqual(references(), recorded);
  assert.deepEqual([result.sourceReviewedCount, result.boundCount], [2, 1]);
  const run = runTracker(root, 'sync');
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(JSON.parse(run.stdout), {
    cards: 2, codexEntries: 281, groups: 0, requirements: 0, sourceReviewCandidates: 1, sourceReviewed: 2, currentlyBound: 1,
  });
  await rm(join(authorityRoot, SOURCE_ONLY));
  const before = await readFile(database);
  await assert.rejects(sync(), /would drop accepted results.*"sourceReviews":1/);
  assert.ok((await readFile(database)).equals(before));

  // The same holds for native proof references that a newer feed leaves out.
  await sourceOnly({});
  await writeFeed(['proof two']);
  await rebuildBindingsCatalog(root, noPresets);
  await assert.rejects(sync(), /would drop accepted results.*"nativeProofLists":2/);
  assert.ok((await readFile(database)).equals(before));
});

test('a rebuild that fails between its two files puts the feed back, and a stopped one is finished by the next', async (t) => {
  const { root, authorityRoot, reviewed, read, write } = await fixture(t);
  await rebuildBindingsCatalog(root, noPresets);
  const before = [await read(TRACKER_FEED), await read(BINDINGS_CATALOG)];
  await reviewed({ airborne: true });

  const realRename = fsPromises.rename;
  t.mock.method(fsPromises, 'rename', async (from: string, to: string) => {
    if (to.endsWith(BINDINGS_CATALOG)) throw new Error('injected');
    await realRename(from, to);
  });
  syncBuiltinESMExports();
  try {
    await assert.rejects(rebuildBindingsCatalog(root, noPresets), /injected/);
  } finally {
    t.mock.restoreAll();
    syncBuiltinESMExports();
  }
  assert.deepEqual([await read(TRACKER_FEED), await read(BINDINGS_CATALOG)], before);
  const leftovers = (await readdir(authorityRoot, { recursive: true })).filter((path) => path.endsWith('.tmp'));
  assert.deepEqual(leftovers, []);

  // As if the process had died after the feed was replaced.
  await rebuildBindingsCatalog(root, noPresets);
  const after = await read(BINDINGS_CATALOG);
  await write(BINDINGS_CATALOG, before[1]!);
  assert.deepEqual((({ catalogCurrent, feedPinsCatalog }) => [catalogCurrent, feedPinsCatalog])(
    await checkBindingsCatalog(root, noPresets)), [false, true]);
  await rebuildBindingsCatalog(root, noPresets);
  assert.equal(await read(BINDINGS_CATALOG), after);

  await rm(join(authorityRoot, 'catalog'), { recursive: true });
  assert.equal((await rebuildBindingsCatalog(root, noPresets)).catalogCurrent, true);
  assert.equal(await read(BINDINGS_CATALOG), after);
});

test('a rebuild never reads or writes through a linked private folder', async (t) => {
  for (const linked of ['.local', '.local/authority', '.local/authority/catalog', '.local/authority/binding-cycles']) {
    const { root, authorityRoot } = await fixture(t);
    await mkdir(join(authorityRoot, 'catalog'), { recursive: true });
    const outside = await mkdtemp(join(tmpdir(), 'bindings-outside-'));
    t.after(() => rm(outside, { recursive: true, force: true }));
    await cp(join(root, linked), join(outside, 'moved'), { recursive: true });
    await rm(join(root, linked), { recursive: true });
    await symlink(join(outside, 'moved'), join(root, linked));
    const before = await readdir(outside, { recursive: true });
    await assert.rejects(rebuildBindingsCatalog(root, noPresets));
    assert.deepEqual(await readdir(outside, { recursive: true }), before, linked);
  }
});

test('a feed that hides its catalog hash behind an escaped key is refused, not edited in the wrong place', async (t) => {
  const { root, card, feed, read, write, oldHash } = await fixture(t);
  const hidden = feed(card.stableId).replace('"baselineCatalogHash"', '"baseline\\u0043atalogHash"')
    .replace('"groups": []', `"groups": [{"baselineCatalogHash":"${oldHash}"}]`);
  await write(TRACKER_FEED, hidden);
  await assert.rejects(rebuildBindingsCatalog(root, noPresets), /exactly once/);
  assert.equal(await read(TRACKER_FEED), hidden);
});

test('the tracker commands never print text from private input', async (t) => {
  const { root, card, reviewed, write } = await fixture(t);
  await write('codex/official-codex.snapshot.json', {});
  assert.deepEqual(JSON.parse(runTracker(root, 'catalog').stdout),
    { boundCards: 1, catalogCurrent: true, feedPinsCatalog: true, keptCopies: 1 });
  assert.deepEqual(JSON.parse(runTracker(root, 'catalog', '--check').stdout),
    { boundCards: 1, catalogCurrent: true, feedPinsCatalog: true, keptCopies: 0 });
  await reviewed({ secretFactName: true });
  for (const args of [['catalog'], ['catalog', '--check'], ['sync']]) {
    const run = runTracker(root, ...args);
    assert.equal(run.status, 1);
    const output = run.stdout + run.stderr;
    assert.doesNotMatch(output, /secretFactName|Synthetic|\n\s+at /);
    assert.ok(!output.includes(card.stableId));
    assert.notEqual(run.stderr, '');
  }
});
