import assert from 'node:assert/strict';
import { access, mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import test, { type TestContext } from 'node:test';

import { canonicalJson, type JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash, sha256 } from '../../src/authority/hash.ts';
import { adaptOfficialCardApiSnapshot } from '../../src/authority/official-card-api-adapter.ts';
import { AuthorityValidationError, normalizedCardSchema, publicDiagnostics, type AuthorityBundle, type NormalizedCard } from '../../src/authority/schemas.ts';
import { importAuthority } from '../../src/commands/import-authority.ts';
import { baselineGameDefinition } from '../../src/commands/run-private-game-check.ts';
import { assertOfficialDetailsCovered } from '../../src/authority/private-cards.ts';
import { assertPrintedCardFacts } from '../../src/ingestion/preset-card-pool.ts';
import {
  refreshCardSnapshot,
  runRefreshCardSnapshotCommand,
  type RefreshCardSnapshotArguments,
} from '../../src/commands/refresh-card-snapshot.ts';

const BASE_ID = 'synthetic-base';
const NEW_ID = 'synthetic-refresh';

function card(index: number, rulesText = 'Synthetic rules', slug = `synthetic_card_${index}`) {
  const metadata = {
    attack: 1, cost: 1, defence: 1, life: null, rarity: 'Ordinary', rulesText,
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, type: 'Minion',
  };
  return {
    elements: 'Fire',
    guardian: metadata,
    name: `Synthetic Card ${index}`,
    sets: [{
      metadata,
      name: 'Synthetic Set',
      releasedAt: '2026-01-01T00:00:00.000Z',
      variants: [{
        artist: 'Synthetic', finish: 'Standard', flavorText: '', product: 'Synthetic', slug, typeText: '',
      }],
    }],
    subTypes: '',
  };
}

function cards(count: number) {
  return Array.from({ length: count }, (_, index) => card(index));
}

function source(sourceId: string, url: string, mediaType: string, bytes: Uint8Array, parents: string[] = []) {
  const byteHash = sha256(bytes);
  return {
    sourceId, url, authorityClass: 'official', retrievedAt: '2026-08-20T00:00:00Z', effectiveDate: '2026-01-01',
    mediaType, byteHash,
    derivation: { method: parents.length === 0 ? 'verbatim' : 'manual-transcription', parentByteHashes: parents, notes: null },
    licenseStatus: 'permission-required', storageMode: 'manifest-only', storagePolicy: 'prohibited',
    durableLocator: `urn:${byteHash}`, acquisitionProcedureHash: null,
  };
}

async function fileMap(root: string): Promise<Record<string, string>> {
  const entries = (await readdir(root, { recursive: true, withFileTypes: true })).filter((entry) => entry.isFile());
  return Object.fromEntries(await Promise.all(entries.map(async (entry) => {
    const path = join(entry.parentPath, entry.name);
    return [relative(root, path), sha256(await readFile(path))] as const;
  })));
}

/** A base revision of `count` made-up cards, plus arguments that refresh it with `next`. */
async function workspace(t: TestContext, count: number, next: unknown[], base: unknown[] = cards(count), prettyFormats = false) {
  const root = await mkdtemp(join(tmpdir(), 'sorcery-refresh-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const encode = (value: unknown) => new TextEncoder().encode(canonicalJson(value as JsonValue));
  const cardsBytes = encode(base);
  const page = encode('synthetic rulebook');
  const formatsBytes = (prettyFormats ? (value: unknown) => new TextEncoder().encode(JSON.stringify(value, null, 2)) : encode)({
    formats: [{
      stableId: 'format:synthetic', sourceId: 'source:formats-synthetic',
      definition: {
        name: 'Constructed', effectiveDate: '2026-01-01', scope: null, parentFormatStableId: null,
        avatarCount: 1, spellbookMinimum: 60, atlasMinimum: 30,
        copyLimits: { ordinary: 4, exceptional: 3, elite: 2, unique: 1 },
      },
    }],
  });
  const sourcesBytes = encode({
    sources: [
      source('source:cards-synthetic', 'https://api.sorcerytcg.com/api/cards', 'application/json', cardsBytes),
      source('source:formats-synthetic', 'https://sorcerytcg.com/constructed', 'application/json', formatsBytes, [sha256(page)]),
      source('source:rulebook-synthetic', 'https://sorcerytcg.com/synthetic-rulebook', 'application/pdf', page),
    ],
  });
  const files = [
    { relativePath: 'cards.raw.json', storageMode: 'manifest-only', byteHash: sha256(cardsBytes) },
    { relativePath: 'formats.json', storageMode: 'stored', byteHash: sha256(formatsBytes) },
    { relativePath: 'sources.json', storageMode: 'stored', byteHash: sha256(sourcesBytes) },
  ];
  const inputRootHash = identityHash(files);
  const baseInput = await mkdtemp(join(root, 'base-input-'));
  await writeFile(join(baseInput, 'cards.raw.json'), cardsBytes);
  await writeFile(join(baseInput, 'formats.json'), formatsBytes);
  await writeFile(join(baseInput, 'sources.json'), sourcesBytes);
  await writeFile(join(baseInput, 'input-lock.json'), canonicalJson({ schemaVersion: 1, files, inputRootHash }));
  const privateRoot = join(root, '.local', 'authority');
  const outputRoot = join(privateRoot, 'revisions');
  const baseRevision = await importAuthority({
    inputRoot: baseInput, inputLockPath: 'input-lock.json', expectedInputRootHash: inputRootHash,
    outputRoot, revisionId: BASE_ID,
  });
  const cardsPath = join(root, 'cards.json');
  await writeFile(cardsPath, JSON.stringify(next));
  const args: RefreshCardSnapshotArguments = {
    cardsPath,
    retrievedAt: '2026-12-31T00:00:00Z',
    expectedCardCount: next.length,
    baseRevisionPath: baseRevision.revisionPath,
    expectedBaseRootHash: baseRevision.bundleRootHash,
    inputRoot: join(privateRoot, 'build-inputs', NEW_ID),
    outputRoot,
    revisionId: NEW_ID,
  };
  return { root, args, baseBefore: await fileMap(baseRevision.revisionPath) };
}

async function readBundle(path: string): Promise<AuthorityBundle> {
  return JSON.parse(await readFile(join(path, 'bundle.json'), 'utf8')) as AuthorityBundle;
}

async function rejectsWith(run: () => Promise<unknown>, code: string): Promise<void> {
  await assert.rejects(run, (error: unknown) => {
    assert.ok(error instanceof AuthorityValidationError);
    assert.deepEqual([...new Set(error.diagnostics.map((diagnostic) => diagnostic.code))], [code]);
    return true;
  });
}

/** A refused refresh leaves the old revision as it was and nothing half-built. */
async function assertNothingPublished(args: RefreshCardSnapshotArguments, before: Record<string, string>) {
  assert.deepEqual(await fileMap(args.baseRevisionPath), before);
  assert.deepEqual(await readdir(args.outputRoot), [BASE_ID]);
  await assert.rejects(access(args.inputRoot), { code: 'ENOENT' });
}

test('DATA-02 a larger card file refreshes the snapshot without a fixed card count', async (t) => {
  const next = cards(1_169);
  next[3] = card(3, 'Revised synthetic rules');
  const { args, baseBefore, root } = await workspace(t, 1_100, next.reverse());

  const result = await refreshCardSnapshot(args);

  assert.equal(result.cardCount, 1_169);
  assert.equal(result.changes.added.length, 69);
  assert.deepEqual(result.changes.changed, [{ name: 'Synthetic Card 3', fields: ['rulesText'], lostFields: [] }]);
  assert.equal(result.changes.unchangedCount, 1_099);
  assert.deepEqual(await fileMap(args.baseRevisionPath), baseBefore);

  const base = await readBundle(args.baseRevisionPath);
  const refreshed = await readBundle(result.revisionPath);
  const formats = (bundle: AuthorityBundle) => bundle.identity.payload.artifacts
    .filter(({ identity }) => identity.artifactKind === 'format');
  assert.deepEqual(formats(refreshed), formats(base));
  assert.deepEqual(
    refreshed.identity.payload.sources.map(({ sourceId }) => sourceId),
    ['source:formats-synthetic', 'source:official-cards-2026-12-31', 'source:rulebook-synthetic'],
  );

  const rebuilt = await importAuthority({
    inputRoot: args.inputRoot, inputLockPath: 'input-lock.json',
    expectedInputRootHash: result.verifiedInputRootHash,
    outputRoot: join(root, 'rebuilt'), revisionId: NEW_ID,
  });
  assert.equal(rebuilt.bundleRootHash, result.bundleRootHash);
});

test('DATA-02 a refresh records a newer rulebook from data, with no rulebook fixed in code', async (t) => {
  const { args, root } = await workspace(t, 2, cards(2));
  await writeFile(join(root, 'rulebook.pdf'), 'synthetic new rulebook');
  const added = {
    path: 'rulebook.pdf', sourceId: 'source:rulebook-new', url: 'https://sorcerytcg.com/synthetic-new-rulebook',
    retrievedAt: '2026-12-31T00:00:00Z', effectiveDate: '2026-10-12', mediaType: 'application/pdf',
  };
  const addedSourcesPath = join(root, 'added.json');
  await writeFile(addedSourcesPath, JSON.stringify([added]));

  const result = await refreshCardSnapshot({ ...args, addedSourcesPath });
  const { sources } = (await readBundle(result.revisionPath)).identity.payload;
  const rulebook = sources.find(({ sourceId }) => sourceId === 'source:rulebook-new');
  assert.equal(rulebook?.effectiveDate, '2026-10-12');
  assert.equal(rulebook?.byteHash, sha256(new TextEncoder().encode('synthetic new rulebook')));

  await writeFile(addedSourcesPath, JSON.stringify([{ ...added, storageMode: 'stored' }]));
  await rejectsWith(
    () => refreshCardSnapshot({ ...args, addedSourcesPath, inputRoot: `${args.inputRoot}-2`, revisionId: 'other' }),
    'unrecognized_key',
  );
});

test('DATA-02 a refresh that loses or renames an existing card identity is refused', async (t) => {
  const missing = await workspace(t, 3, cards(2));
  await rejectsWith(() => refreshCardSnapshot(missing.args), 'card_identity_lost');
  await assertNothingPublished(missing.args, missing.baseBefore);

  const renamed = await workspace(t, 2, [card(0), card(1, 'Synthetic rules', 'other_slug')]);
  await rejectsWith(() => refreshCardSnapshot(renamed.args), 'card_identity_lost');
  await assertNothingPublished(renamed.args, renamed.baseBefore);
});

test('DATA-02 a refresh reports values the new card file leaves blank and never fills them in', async (t) => {
  const noDefense = card(0);
  noDefense.guardian = { ...noDefense.guardian, defence: null as never };
  const noSubtype = card(1);
  const { args } = await workspace(t, 2, [noDefense, noSubtype], [card(0), { ...card(1), subTypes: 'River' }]);

  const { changes, revisionPath } = await refreshCardSnapshot(args);

  assert.deepEqual(changes.attackWithoutDefense, ['Synthetic Card 0']);
  assert.deepEqual(changes.changed, [
    { name: 'Synthetic Card 0', fields: ['defense'], lostFields: ['defense'] },
    { name: 'Synthetic Card 1', fields: ['subtypes'], lostFields: ['subtypes'] },
  ]);
  const snapshot = (await readBundle(revisionPath)).identity.payload.artifacts
    .find(({ identity }) => identity.artifactKind === 'card-snapshot')!.identity.payload as unknown as {
      cards: { name: string; attack: number | null; defense: number | null }[];
    };
  const stored = snapshot.cards.find(({ name }) => name === 'Synthetic Card 0');
  assert.equal(stored?.attack, 1);
  assert.equal(stored?.defense, null);
});

type CurrentPrinting = readonly [code: string, printedAt: string];

/** The card API shape used since late 2026. */
function currentCard(index: number, printings: readonly CurrentPrinting[], engine: Record<string, unknown> = {}) {
  const meta = {
    finish: 'Standard', product: 'Synthetic', typeline: '', flavor: null, artist: { name: 'Synthetic', slug: 'synthetic' },
  };
  return {
    id: `a${index}`,
    name: `Synthetic Card ${index}`,
    slug: `synthetic_card_${index}`,
    engine: {
      type: 'Minion', category: 'Spell', rarity: 'Ordinary', slot: 'Ordinary', rules: 'Line one\r\nLine two',
      cost: 1, attack: 1, defense: 1, life: null, air: 0, earth: 0, fire: 1, water: 0,
      elements: ['Fire'], subtypes: [], keywords: [], umbrellas: [], back: null, ...engine,
    },
    printings: printings.map(([code, printedAt], printing) => ({
      id: `c${index}-${printing}`,
      slug: `${code}-synthetic_card_${index}-b-s`,
      printedAt,
      set: { name: `Set ${code}`, code, releasedAt: '2026-08-25T00:00:00.000Z' },
      meta: { ...meta, back: null },
    })),
  };
}

const EARLY = '2023-04-01T00:00:00.000Z';
const LATE = '2026-11-13T00:00:00.000Z';

test('DATA-02 the current API shape keeps the card identities of the older shape', async (t) => {
  // Printed as a promo and in Gothic. The old file dated the promo first; the new file dates it last.
  const old = card(0, 'Line one\nLine two', '999-synthetic_card_0-b-s');
  old.sets.push({
    ...old.sets[0]!,
    releasedAt: '2026-02-01T00:00:00.000Z',
    variants: [{ ...old.sets[0]!.variants[0]!, slug: '006-synthetic_card_0-b-s' }],
  });
  const back: Record<string, unknown> = { ...currentCard(9, [['008', LATE]]).engine };
  delete back.back;
  const next = [
    currentCard(1, [['008', LATE]], {
      attack: 3, defense: null, elements: ['None'], subtypes: ['Spirit', 'Beast'], keywords: ['Ward', 'Airborne'],
      back,
    }),
    currentCard(0, [['006', EARLY], ['999', LATE], ['008', LATE]]),
  ];
  const { args } = await workspace(t, 1, next, [old]);

  const { changes, revisionPath } = await refreshCardSnapshot(args);

  assert.deepEqual(changes.added, ['Synthetic Card 1']);
  assert.deepEqual(changes.changed, [{ name: 'Synthetic Card 0', fields: ['printingSlugs'], lostFields: [] }]);
  assert.deepEqual(changes.attackWithoutDefense, ['Synthetic Card 1']);
  assert.deepEqual(changes.twoSided, ['Synthetic Card 1']);
  const snapshot = (await readBundle(revisionPath)).identity.payload.artifacts
    .find(({ identity }) => identity.artifactKind === 'card-snapshot')!.identity.payload as unknown as {
      cards: Record<string, unknown>[];
    };
  const { stableId, ...added } = snapshot.cards.find(({ name }) => name === 'Synthetic Card 1')!;
  assert.match(String(stableId), /^card:/);
  assert.deepEqual(added, {
    officialSourceId: '008-synthetic_card_1-b-s', name: 'Synthetic Card 1', cardType: 'minion', elements: [],
    rarity: 'ordinary', manaCost: 1, attack: 3, defense: null, life: null,
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, rulesText: 'Line one\nLine two',
    subtypes: ['Beast', 'Spirit'], printingSlugs: ['008-synthetic_card_1-b-s'],
    officialDetails: {
      category: 'Spell', slot: 'Ordinary', keywords: ['Airborne', 'Ward'], umbrellas: [],
      back: {
        category: 'Spell', slot: 'Ordinary', keywords: [], umbrellas: [], cardType: 'minion', elements: ['fire'],
        rarity: 'ordinary', manaCost: 1, attack: 1, defense: 1, life: null,
        thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, rulesText: 'Line one\nLine two', subtypes: [],
      },
    },
  });
  assert.throws(
    () => assertPrintedCardFacts({ stableId, ...added } as unknown as NormalizedCard, { cardType: 'minion' } as never, 'test'),
    /unsupported second face/,
  );
  assert.throws(() => baselineGameDefinition({ stableId, ...added, defense: 3 } as unknown as NormalizedCard), /second face/);

  // A back that plays exactly like the front hides nothing.
  const face = { ...added.officialDetails! };
  delete (face as { back?: unknown }).back;
  const { attack, cardType, elements, life, manaCost, rarity, rulesText, subtypes, thresholds } = added;
  const twin = { stableId, ...added, defense: 3, officialDetails: { ...face, keywords: [], back: { ...face, keywords: [],
    attack, cardType, defense: 3, elements, life, manaCost, rarity, rulesText, subtypes, thresholds } } } as unknown as NormalizedCard;
  assert.doesNotThrow(() => assertOfficialDetailsCovered(twin, 'test'));
  assert.throws(() => assertOfficialDetailsCovered({ ...twin, attack: 9 } as unknown as NormalizedCard, 'test'), /second face/);

  // A later refresh sees a change that touches only the back face.
  const changedBack = structuredClone(next);
  (changedBack[0]!.engine as unknown as { back: { rules: string } }).back.rules = 'Different';
  await writeFile(args.cardsPath, JSON.stringify(changedBack));
  const secondBase = (await readBundle(revisionPath)).contentHash;
  const second = await refreshCardSnapshot({
    ...args, baseRevisionPath: revisionPath, expectedBaseRootHash: secondBase,
    retrievedAt: '2027-01-01T00:00:00Z', revisionId: 'second', inputRoot: `${args.inputRoot}-second`,
  });
  assert.deepEqual(second.changes.changed, [{ name: 'Synthetic Card 1', fields: ['officialDetails'], lostFields: [] }]);

  // A loss inside the nested details is reported as a loss, on either face.
  for (const [index, lose] of ([
    (engine) => { engine.keywords = ['Ward']; },
    (engine) => { engine.slot = null; },
    (engine) => { (engine.back as { elements: string[] }).elements = ['None']; },
    (engine) => { engine.back = null; },
  ] as ((engine: Record<string, unknown>) => void)[]).entries()) {
    const lossy = structuredClone(next);
    lose(lossy[0]!.engine);
    await writeFile(args.cardsPath, JSON.stringify(lossy));
    const { changes: lossyChanges } = await refreshCardSnapshot({
      ...args, baseRevisionPath: revisionPath, expectedBaseRootHash: secondBase,
      revisionId: `lossy-${index}`, inputRoot: `${args.inputRoot}-lossy-${index}`,
    });
    assert.deepEqual(lossyChanges.changed,
      [{ name: 'Synthetic Card 1', fields: ['officialDetails'], lostFields: ['officialDetails'] }]);
  }

  // Going back to the older shape would drop the details, so it is refused.
  await writeFile(args.cardsPath, JSON.stringify([old, card(1, '', '008-synthetic_card_1-b-s')]));
  await rejectsWith(() => refreshCardSnapshot({
    ...args, baseRevisionPath: revisionPath, expectedBaseRootHash: secondBase,
    revisionId: 'third', inputRoot: `${args.inputRoot}-third`,
  }), 'official_details_lost');
});

test('DATA-02 a back face obeys the same uniqueness rules as a front face', () => {
  const face = {
    cardType: 'minion', elements: [], rarity: null, manaCost: 1, attack: 1, defense: 1, life: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, rulesText: '', subtypes: [],
  };
  const card = { stableId: 'card:x', officialSourceId: null, name: 'X', printingSlugs: ['x'], ...face };
  const tags = { category: 'Spell', slot: null, keywords: [], umbrellas: [] };
  const withBack = (back: object) => normalizedCardSchema.safeParse({
    ...card, officialDetails: { ...tags, back: { ...tags, ...face, ...back } },
  }).success;
  assert.equal(withBack({}), true);
  assert.equal(withBack({ elements: ['fire', 'fire'] }), false);
  assert.equal(withBack({ subtypes: ['Beast', 'Beast'] }), false);
});

type LooseIdentity = { artifactKind: string; stableId: string; sourceRefs: { sourceId: string; byteHash: string }[]; payload: Record<string, unknown> };
type LooseArtifact = { identity: LooseIdentity; contentHash: string };
type LooseBundle = LooseArtifact & { identity: { parentRefs: object[]; payload: { inputRootHash: string | null;
  sources: { sourceId: string; byteHash: string }[]; artifacts: LooseArtifact[] } } };

test('DATA-02 a refresh refuses a base whose other records it would drop', async (t) => {
  const reference = ({ sourceId, byteHash }: { sourceId: string; byteHash: string }) => ({ sourceId, byteHash });
  const kind = (bundle: LooseBundle, artifactKind: string) =>
    bundle.identity.payload.artifacts.find(({ identity }) => identity.artifactKind === artifactKind)!;
  const cases: Record<string, (bundle: LooseBundle) => void> = {
    'a rule': (bundle) => {
      const { artifacts, sources } = bundle.identity.payload;
      const identity = { artifactKind: 'rule', stableId: 'rule:synthetic', schemaVersion: 1, parentRefs: [],
        sourceRefs: [reference(sources[0]!)], payload: { note: 'synthetic' } };
      artifacts.push({ identity, contentHash: '' });
    },
    'a second format source': (bundle) => {
      kind(bundle, 'format').identity.sourceRefs.push(reference(bundle.identity.payload.sources
        .find(({ sourceId }) => sourceId === 'source:rulebook-synthetic')!));
    },
    'a second card source': (bundle) => {
      kind(bundle, 'card-snapshot').identity.sourceRefs.push(reference(bundle.identity.payload.sources
        .find(({ sourceId }) => sourceId === 'source:rulebook-synthetic')!));
    },
    'precedence in a source manifest': (bundle) => {
      bundle.identity.payload.inputRootHash = null;
      const { identity } = kind(bundle, 'source-manifest');
      identity.sourceRefs = [reference(bundle.identity.payload.sources[0]!)];
      identity.payload = { precedence: { authorityKind: 'codex', topic: 'synthetic', scope: null, supersedes: [] } };
    },
  };
  for (const [name, change] of Object.entries(cases)) {
    const { args } = await workspace(t, 1, [card(0)]);
    const path = join(args.baseRevisionPath, 'bundle.json');
    const bundle = JSON.parse(await readFile(path, 'utf8')) as LooseBundle;
    change(bundle);
    const { artifacts } = bundle.identity.payload;
    for (const artifact of artifacts) artifact.contentHash = identityHash(artifact.identity as unknown as JsonValue);
    bundle.identity.parentRefs = artifacts.map(({ identity, contentHash }) =>
      ({ artifactKind: identity.artifactKind, stableId: identity.stableId, contentHash }));
    bundle.contentHash = identityHash(bundle.identity as unknown as JsonValue);
    await writeFile(path, canonicalJson(bundle as unknown as JsonValue));
    // Keep the companion files in step, so only the refresh itself can object.
    await writeFile(join(args.baseRevisionPath, 'formats.json'), canonicalJson({ formats: [kind(bundle, 'format')] } as unknown as JsonValue));
    await writeFile(join(args.baseRevisionPath, 'cards.normalized.json'), canonicalJson(kind(bundle, 'card-snapshot') as unknown as JsonValue));
    await t.test(name, async () => {
      await rejectsWith(
        () => refreshCardSnapshot({ ...args, expectedBaseRootHash: bundle.contentHash as `sha256:${string}` }),
        'unsupported_base_artifacts',
      );
      await assert.rejects(access(args.inputRoot), { code: 'ENOENT' });
    });
  }
});

test('DATA-02 the current API shape fails closed on anything unreviewed', () => {
  const valid = currentCard(0, [['001', EARLY]]);
  const codes = (value: unknown) => {
    try {
      adaptOfficialCardApiSnapshot([value]);
    } catch (error: unknown) {
      if (error instanceof AuthorityValidationError) return error.diagnostics.map(({ path, code }) => `${path} ${code}`);
      throw error;
    }
    return [];
  };
  assert.deepEqual(codes(valid), []);
  assert.deepEqual(codes(currentCard(0, [['010', LATE]])), ['/0/printings/0/set/code unknown_set_code']);
  assert.deepEqual(
    codes({ ...valid, printings: [{ ...valid.printings[0]!, slug: '002-synthetic_card_0-b-s' }] }),
    ['/0/printings/0/slug printing_set_mismatch'],
  );
  assert.deepEqual(codes({ ...valid, extra: 1 }), ['/0/extra unrecognized_key']);
  assert.deepEqual(codes(currentCard(0, [['001', EARLY]], { extra: 1 })), ['/0/engine/extra unrecognized_key']);
  assert.equal(codes(currentCard(0, [['001', EARLY]], { elements: ['None', 'Fire'] })).length, 1);
  assert.equal(codes(currentCard(0, [['001', EARLY]], { elements: [] })).length, 1);
  assert.deepEqual(codes(currentCard(0, [['001', EARLY]], { defense: undefined })), ['/0/engine/defense invalid_type']);
  assert.throws(() => adaptOfficialCardApiSnapshot([valid, card(1)]), AuthorityValidationError);
  assert.throws(() => adaptOfficialCardApiSnapshot([card(1), valid]), AuthorityValidationError);
});

test('DATA-02 a refresh writes only inside the private root and never inside a revision', async (t) => {
  const { args, baseBefore, root } = await workspace(t, 2, cards(2));
  const privateRoot = join(root, '.local', 'authority');
  await mkdir(join(root, 'public'));
  await symlink(join(root, 'public'), join(privateRoot, 'link'));
  for (const destinations of [
    { inputRoot: join(root, 'inputs') },
    { inputRoot: join(privateRoot, 'link', 'inputs') },
    { inputRoot: join(args.baseRevisionPath, 'inputs') },
    { inputRoot: join(args.outputRoot, 'other', 'inputs') },
    { inputRoot: privateRoot },
    { outputRoot: join(root, 'public') },
    { outputRoot: join(privateRoot, 'link') },
    { outputRoot: args.baseRevisionPath },
    { outputRoot: privateRoot },
    { outputRoot: join(args.inputRoot, 'out') },
  ]) {
    await rejectsWith(() => refreshCardSnapshot({ ...args, ...destinations }), 'invalid_destination');
  }
  // Revisions and locked inputs elsewhere in the private root are protected too.
  for (const marker of ['bundle.json', 'input-lock.json']) {
    const finished = join(privateRoot, 'archive', marker);
    await mkdir(finished, { recursive: true });
    for (const destinations of [
      { inputRoot: join(privateRoot, 'archive', 'inputs') },
      { outputRoot: join(privateRoot, 'archive') },
      { outputRoot: join(privateRoot, 'archive', 'deep', 'out') },
    ]) {
      await rejectsWith(() => refreshCardSnapshot({ ...args, ...destinations }), 'invalid_destination');
    }
    await rm(join(privateRoot, 'archive'), { recursive: true });
  }
  await assertNothingPublished(args, baseBefore);
  assert.deepEqual(await readdir(join(root, 'public')), []);
  assert.deepEqual((await readdir(privateRoot)).sort(), ['link', 'revisions']);
});

test('DATA-02 a refresh keeps base formats that were not written as canonical JSON', async (t) => {
  const { args } = await workspace(t, 2, cards(2), undefined, true);
  const { revisionPath } = await refreshCardSnapshot(args);
  const definitions = async (path: string) => (await readBundle(path)).identity.payload.artifacts
    .filter(({ identity }) => identity.artifactKind === 'format').map(({ identity }) => identity.payload);
  assert.deepEqual(await definitions(revisionPath), await definitions(args.baseRevisionPath));
  const { sources } = (await readBundle(revisionPath)).identity.payload;
  const original = sources.find(({ sourceId }) => sourceId === 'source:formats-synthetic');
  const canonical = sources.find(({ sourceId }) => sourceId === 'source:formats-synthetic.canonical');
  assert.deepEqual(canonical?.derivation.parentByteHashes, [original?.byteHash]);
});

test('DATA-02 the commands never print text from the input in diagnostics', async (t) => {
  const { args } = await workspace(t, 2, []);
  const secret = 'Private rules sentence';
  const run = async (contents: string) => {
    await writeFile(args.cardsPath, contents);
    const lines: string[] = [];
    const io = { stdout: (line: string) => lines.push(line), stderr: (line: string) => lines.push(line) };
    assert.equal(await runRefreshCardSnapshotCommand([
      '--cards', args.cardsPath, '--retrieved-at', args.retrievedAt, '--expected-card-count', '1',
      '--base-revision', args.baseRevisionPath, '--expected-base-root-hash', args.expectedBaseRootHash,
      '--input-root', args.inputRoot, '--output-root', args.outputRoot, '--revision-id', args.revisionId,
    ], io), 1);
    assert.doesNotMatch(lines.join('\n'), /Private/);
    return lines.map((line) => JSON.parse(line) as { path: string; code: string });
  };
  const [unknown] = await run(JSON.stringify([{ ...currentCard(0, [['001', EARLY]]), [secret]: 1 }]));
  assert.deepEqual([unknown?.path, unknown?.code], ['/0/[redacted]', 'unrecognized_key']);
  assert.equal((await run(`[{"${secret}":1,"${secret}":2}]`))[0]?.code, 'duplicate_key');
  assert.equal((await run(`[{"${secret}": {"deep": oops}}]`))[0]?.code, 'invalid_json');
  const [known] = await run(JSON.stringify([currentCard(0, [['001', EARLY]], { cost: secret })]));
  assert.deepEqual([known?.path, known?.code], ['/0/engine/cost', 'invalid_type']);
});

test('DATA-02 public diagnostics never repeat a validator message that could quote the input', () => {
  assert.deepEqual(
    publicDiagnostics([{ path: '/identity/payload/artifacts', code: 'unsupported_precedence', message: 'topic Private words' }]),
    [{ path: '/identity/payload/artifacts', code: 'unsupported_precedence', message: 'unsupported precedence' }],
  );
});

test('DATA-02 a refresh refuses a wrong count, wrong base and existing revision', async (t) => {
  const { args, baseBefore } = await workspace(t, 2, cards(3));
  await rejectsWith(() => refreshCardSnapshot({ ...args, expectedCardCount: 4 }), 'unexpected_card_count');
  await rejectsWith(
    () => refreshCardSnapshot({ ...args, expectedBaseRootHash: `sha256:${'0'.repeat(64)}` }),
    'unexpected_content_hash',
  );
  await rejectsWith(() => refreshCardSnapshot({ ...args, revisionId: BASE_ID }), 'revision_exists');
  await assertNothingPublished(args, baseBefore);
});

test('DATA-02 the refresh command prints counts and field names but no card names', async (t) => {
  const { args } = await workspace(t, 2, [card(0, 'Revised synthetic rules'), card(1), card(2)]);
  const stdout: string[] = [];
  const stderr: string[] = [];
  const io = { stdout: (line: string) => stdout.push(line), stderr: (line: string) => stderr.push(line) };
  const argv = [
    '--cards', args.cardsPath, '--retrieved-at', args.retrievedAt, '--expected-card-count', '3',
    '--base-revision', args.baseRevisionPath, '--expected-base-root-hash', args.expectedBaseRootHash,
    '--input-root', args.inputRoot, '--output-root', args.outputRoot, '--revision-id', args.revisionId,
  ];
  assert.equal(await runRefreshCardSnapshotCommand(argv.slice(2), io), 1);
  assert.match(stderr.join('\n'), /invalid_arguments/);
  assert.equal(await runRefreshCardSnapshotCommand(argv, io), 0);
  const report = JSON.parse(stdout[0]!) as Record<string, unknown>;
  assert.equal(report.addedCount, 1);
  assert.equal(report.changedCount, 1);
  assert.deepEqual(report.changedFields, { rulesText: 1 });
  assert.doesNotMatch(stdout.join('\n'), /Synthetic Card/);
});
