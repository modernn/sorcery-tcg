import assert from 'node:assert/strict';
import test from 'node:test';

import type { PrivateCardSnapshot } from '../../src/authority/private-cards.ts';
import {
  classifyStop,
  parseBatchReports,
  playForCoverage,
  playIsolated,
  resolveStarterDeck,
  runStarterGauntlet,
  runProcess,
  rustBatchRunner,
  type BatchOutcome,
  type GameJob,
  type GameReport,
} from '../../src/commands/run-starter-gauntlet.ts';
import { STARTER_DECK_LISTS } from '../../src/commands/starter-deck-presets.ts';
import { carryReviewedCards, mergeConvertedCards, parseOfficialDetails } from '../../src/ingestion/converted-cards.ts';
import { createGameManifest, type GameCardDefinition } from '../../src/engine/game.ts';
import { RustSessionClient, type RustLegalAction } from '../../src/engine/rust-engine.ts';
import {
  actionCard,
  attributeAction,
  chooseCoverageAction,
  newDeckEvidence,
  recordPlays,
  type CoverageTally,
} from '../../src/simulator/card-coverage.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const facts: Record<string, GameCardDefinition> = {
  avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
  site: { cardType: 'site', elements: ['earth'] },
  small: { cardType: 'minion', attack: 1, defense: 1, manaCost: 0, thresholds },
  large: { cardType: 'minion', attack: 2, defense: 2, manaCost: 0, thresholds },
  token: { cardType: 'minion', attack: 1, defense: 1, manaCost: 0, thresholds, token: true },
  caller: { cardType: 'magic', manaCost: 0, thresholds, summonTokenToAlliedMinionThenDrawSpell: 'token' },
};
const authority: PrivateCardSnapshot = {
  authorityHash: `sha256:${'0'.repeat(64)}`,
  revisionId: 'synthetic-starters',
  format: { atlasMinimum: 30, spellbookMinimum: 60, avatarCount: 1,
    copyLimits: { ordinary: 4, exceptional: 3, elite: 2, unique: 1 },
    name: 'Constructed', effectiveDate: '2026-01-01', parentFormatStableId: null, scope: null },
  cards: [...Object.entries(facts), ['unbound', facts.small!] as const].map(([stableId, definition]) => ({
    stableId, name: `Synthetic ${stableId}`, rulesText: '',
    attack: null, defense: null, manaCost: null, life: null, elements: [], thresholds, ...definition, rarity: 'exceptional' as const,
    subtypes: [], printingSlugs: [], officialSourceId: null,
  })),
};
const pool = new Map(Object.entries(facts).map(([id, definition]) => [id, { definition, presetIds: ['synthetic'] }]));
const deck = (spells: Record<string, number>, label = 'Synthetic') => ({
  atlas: { 'Synthetic site': 16 }, avatar: 'Synthetic avatar', label, spellbook: spells,
});
const report: GameReport = {
  acceptedActionCount: 10, replayVerified: true, terminal: { loser: 'south', status: 'finished', winner: 'north' }, turnCount: 5,
};

test('every published starter list has the printed deck size', () => {
  const total = (zone: Readonly<Record<string, number>>) => Object.values(zone).reduce((sum, n) => sum + n, 0);
  for (const [id, list] of Object.entries(STARTER_DECK_LISTS)) {
    assert.deepEqual([total(list.atlas), total(list.spellbook)], id.startsWith('beta-') ? [16, 36] : [30, 60], id);
  }
});

test('a deck with any unbound card or token is named and never playable', () => {
  const list = deck({ 'Synthetic small': 34, 'Synthetic unbound': 1, 'Synthetic absent': 1 });
  const resolved = resolveStarterDeck('one', list, authority, pool, { 'Synthetic unbound': ['effect/example'] });
  assert.equal(resolved.spec, null);
  assert.deepEqual(resolved.missing, [
    { copies: 1, name: 'Synthetic unbound', pieces: ['effect/example'], reason: 'no-binding' },
    { copies: 1, name: 'Synthetic absent', pieces: [], reason: 'not-in-card-snapshot' },
  ]);
  const noToken = new Map([...pool].filter(([id]) => id !== 'token'));
  const caller = resolveStarterDeck('two', deck({ 'Synthetic caller': 36 }), authority, noToken);
  assert.equal(caller.spec, null);
  assert.deepEqual(caller.missing.map(({ name, reason }) => [name, reason]),
    [['Synthetic token', 'token-without-binding']]);
});

test('a newer snapshot takes only the cards that are the same in it, with their keywords read', () => {
  const listed = { back: null, category: 'Spell', keywords: ['Synthetic one', 'Synthetic two'], slot: null, umbrellas: [] };
  const newer = (change: object): PrivateCardSnapshot => ({ ...authority, revisionId: 'synthetic-newer',
    cards: authority.cards.map((card) => (card.stableId === 'small' ? { ...card, ...change } : card)) });
  const read = (...keywords: string[]) => parseOfficialDetails({ cards: [{ name: 'Synthetic small', keywords, umbrellas: [] }] });
  const carried = (change: object, details?: ReturnType<typeof read>) => carryReviewedCards(pool, authority, newer(change), details);
  // A carried card also says its rarity, which other cards now ask for.
  const rarities = new Map(authority.cards.map(({ rarity, stableId }) => [stableId, rarity]));
  for (const [id, { definition }] of carried({ printingSlugs: ['synthetic'] })) {
    const rarity = ['minion', 'magic', 'aura', 'artifact', 'site'].includes(definition.cardType) ? rarities.get(id) : undefined;
    const before = pool.get(id)!.definition;
    assert.deepEqual(definition, { ...before, ...(rarity ? { rarity, ...(rarity === 'ordinary' ? { ordinary: true } : {}) } : {}) });
  }
  assert.deepEqual([...pool.keys()].filter((id) => !carried({ rulesText: 'Synthetic' }).has(id)), ['small']);
  const officialDetails = listed;
  assert.equal(carried({ officialDetails }).has('small'), false);
  assert.equal(carried({ officialDetails }, read('Synthetic one')).has('small'), false);
  assert.equal(carried({ officialDetails }, read('Synthetic two', 'Synthetic one')).has('small'), true);

  const converted = { schemaVersion: 1, status: 'unreviewed', refused: [], cards: [{ cardId: 'small', name: 'Synthetic small', facts: facts.small }] };
  const merge = (details?: ReturnType<typeof read>) => mergeConvertedCards(converted, newer({ officialDetails }), pool,
    details === undefined ? {} : { officialDetails: details });
  assert.throws(() => merge(), /official keywords/);
  assert.throws(() => merge(read('Synthetic one')), /official keywords/);
  assert.ok(merge(read('Synthetic two', 'Synthetic one')).unreviewed.has('small'));
  assert.throws(() => parseOfficialDetails({ cards: [...Array(2)].map(() => ({ name: 'Synthetic', keywords: [], umbrellas: [] })) }), /twice/);
});

test('an Automaton is converted as a minion that is an artifact, and nothing else is', () => {
  const merge = (change: object, extra: object) => mergeConvertedCards({ schemaVersion: 1, status: 'unreviewed', refused: [],
    cards: [{ cardId: 'small', name: 'Synthetic small', facts: { ...facts.small, subtypes: ['Automaton'], ...extra } }] },
  { ...authority, cards: authority.cards.map((card) => (card.stableId === 'small' ? { ...card, subtypes: ['Automaton'], ...change } : card)) }, pool);
  assert.ok(merge({ cardType: 'artifact' }, { alsoArtifact: true, cannotBeForciblyMoved: true }).unreviewed.has('small'));
  assert.throws(() => merge({ cardType: 'artifact' }, {}), /cardType/);
  assert.throws(() => merge({}, { alsoArtifact: true, cannotBeForciblyMoved: true }), /cardType/);
  assert.throws(() => merge({ cardType: 'artifact', attack: 3 }, { alsoArtifact: true, cannotBeForciblyMoved: true }), /attack/);
});

test('a minion form comes into the pool with its site, and only as printed', () => {
  const site = { cardType: 'site', elements: ['water'], subtypes: [], activatedProgram: { cost: [], requires: { affinity: 'water', atLeast: 6 },
    program: { effects: [{ op: 'transform-self', form: 'site:form' }, { op: 'place-rubble', at: 'source', flooded: true }] } } };
  const form = { attack: 5, cardType: 'minion', defense: 5, elements: ['water'], form: true, manaCost: null, provides: 'water', subtypes: ['Monster'], thresholds };
  const printed = { ...authority, cards: authority.cards.map((card) => (card.stableId === 'site' ? { ...card, attack: 5, defense: 5, elements: ['water' as const] } : card)) };
  const merge = (forms: object) => mergeConvertedCards({ schemaVersion: 1, status: 'unreviewed', refused: [],
    cards: [{ cardId: 'site', name: 'Synthetic site', facts: site, forms }] }, printed, pool);
  const merged = merge({ 'site:form': form });
  assert.deepEqual([...merged.unreviewed], ['site', 'site:form']);
  assert.equal(merged.notInFile.has('site:form'), false);
  assert.throws(() => merge({ 'site:form': { ...form, attack: 6 } }), /source power/);
  assert.throws(() => merge({ small: form }), /this card alone/);
  assert.throws(() => merge({ 'other:form': form }), /this card alone/);
});

test('converted cards make a deck playable and are named as unreviewed', async () => {
  const converted = (facts: object, name = 'Synthetic unbound') =>
    ({ schemaVersion: 1, status: 'unreviewed', sources: {}, refused: [], cards: [{ cardId: 'unbound', name, facts }] });
  const merged = mergeConvertedCards(converted(facts.small!), authority, pool);
  const result = await runStarterGauntlet({
    authority, ...merged, runBatch: async (jobs) => ({ ok: true, reports: jobs.map(() => report) }), seeds: [1],
    decks: { small: deck({ 'Synthetic small': 36 }), drafted: deck({ 'Synthetic unbound': 36 }) },
  });
  assert.equal(result.cardData, 'includes-unreviewed-cards');
  assert.deepEqual(result.decks.map(({ unreviewedCards }) => unreviewedCards), [[], ['Synthetic unbound']]);
  assert.ok(result.decks[0]!.notInConvertedFile!.includes('Synthetic small'));
  assert.ok(!result.decks[1]!.notInConvertedFile!.includes('Synthetic unbound'));

  // A blocked deck names the unreviewed cards that do load.
  const partly = await runStarterGauntlet({
    authority, ...merged, seeds: [1], decks: { partly: deck({ 'Synthetic unbound': 35, 'Synthetic absent': 1 }) },
  });
  assert.deepEqual([partly.cardData, partly.decks[0]!.allCardsBound, partly.decks[0]!.unreviewedCards],
    ['includes-unreviewed-cards', false, ['Synthetic unbound']]);
  assert.throws(() => mergeConvertedCards(converted({ ...facts.small!, invented: true }), authority, pool));
  assert.throws(() => mergeConvertedCards(converted(facts.small!, 'Synthetic other'), authority, pool), /under that name/);
  assert.throws(() => mergeConvertedCards({ ...converted(facts.small!), status: 'reviewed' }, authority, pool));
});

test('a refused card never falls back to its older entry unless it is asked for by name', async () => {
  const file = (refused: object[], cards: object[] = []) => ({ schemaVersion: 1, status: 'unreviewed', sources: {}, cards, refused });
  const small = { cardId: 'small', name: 'Synthetic small', reasons: ['an open point'] };
  const play = async (merged: ReturnType<typeof mergeConvertedCards>) => await runStarterGauntlet({
    authority, ...merged, runBatch: async (jobs) => ({ ok: true, reports: jobs.map(() => report) }), seeds: [1],
    decks: { small: deck({ 'Synthetic small': 36 }) },
  });
  const [blocked] = (await play(mergeConvertedCards(file([small]), authority, pool))).decks;
  assert.equal(blocked!.allCardsBound, false);
  const result = await play(mergeConvertedCards(file([small]), authority, pool, { keepReviewed: ['Synthetic small'] }));
  assert.equal(result.cardData, 'includes-unreviewed-cards');
  assert.deepEqual([result.decks[0]!.allCardsBound, result.decks[0]!.refusedButKept], [true, ['Synthetic small']]);
  assert.ok(pool.has('small'));
  assert.throws(() => mergeConvertedCards(file([small]), authority, pool, { keepReviewed: ['Synthetic smal'] }), /not a refused card/);
  // A refusal that matches no card would let that card play, so it is an error.
  for (const change of [{ cardId: 'unbound' }, { cardId: 'obsolete' }, { name: 'synthetic small' }]) {
    assert.throws(() => mergeConvertedCards(file([{ ...small, ...change }]), authority, pool), /under that name/);
  }
  assert.throws(() => mergeConvertedCards(file([{ name: small.name }]), authority, pool), /cardId/);
  assert.throws(() => mergeConvertedCards(file([small], [{ cardId: 'small', name: 'Synthetic small', facts: facts.small! }]), authority, pool), /twice/);
});

test('converted cards must match the printed facts, except numbers allowed by name', async () => {
  const change = (fields: object, id = 'small'): PrivateCardSnapshot =>
    ({ ...authority, cards: authority.cards.map((card) => card.stableId === id ? { ...card, ...fields } : card) });
  const printed = change({ elements: ['fire'], manaCost: 4, rarity: 'ordinary', subtypes: ['Beast'] });
  const right = { ...facts.small!, elements: ['fire'], manaCost: 4, ordinary: true, subtypes: ['Beast'] };
  const merge = (data: object, allowPrintedDifference: string[] = [], source = printed, id = 'small') => mergeConvertedCards({
    schemaVersion: 1, status: 'unreviewed', refused: [], cards: [{ cardId: id, name: `Synthetic ${id}`, facts: data }],
  }, source, pool, { allowPrintedDifference });
  const named = ['Synthetic small'];
  assert.equal(merge(right).printedDifferences.size, 0);
  assert.deepEqual(merge({ ...right, subtypes: ['Beast', 'Undead'], undead: true }).printedDifferences.get('small'), ['subtypes + Undead']);

  for (const [fields, message] of [
    [{ manaCost: 0 }, /source manaCost: Synthetic small/], [{ attack: 9 }, /source attack/], [{ defense: 9 }, /source defense/],
  ] as const) {
    assert.throws(() => merge({ ...right, ...fields }), message);
    assert.deepEqual(merge({ ...right, ...fields }, named).printedDifferences.get('small'), Object.keys(fields));
  }
  // Nothing but those numbers has an exception.
  for (const [fields, message] of [
    [{ ordinary: undefined }, /source ordinary/], [{ thresholds: { ...thresholds, fire: 1 } }, /source thresholds/],
    [{ subtypes: ['Soldier'] }, /source subtypes/], [{ subtypes: undefined }, /source subtypes/],
    [{ elements: ['water'] }, /source elements/], [{ elements: undefined }, /source elements/],
    [{ undead: true }, /undead/], [{ mortal: true }, /mortal/],
  ] as const) {
    const wrong = Object.fromEntries(Object.entries({ ...right, attack: 9, ...fields }).filter(([, value]) => value !== undefined));
    assert.throws(() => merge(wrong, named), message);
  }
  assert.throws(() => merge({ ...facts.small!, undead: true }, [], authority), /source undead/);
  assert.throws(() => merge(right, named), /whose numbers differ/);
  assert.throws(() => merge(facts.site!, named), /source cardType/);
  const keyword = change({ officialDetails: { keywords: ['Airborne'], umbrellas: [] } });
  assert.throws(() => merge(facts.small!, [], keyword), /official keywords/);
  const relic = { bearerControllerChoosesExtraRandomOutcome: true, cardType: 'artifact', manaCost: 1, thresholds, subtypes: ['Relic', 'Weapon'], elements: ['fire'] };
  const artifact = change({ ...relic, attack: null, defense: null, rarity: null, subtypes: ['Relic'], elements: [] }, 'unbound');
  assert.deepEqual(merge(relic, [], artifact, 'unbound').printedDifferences.get('unbound'), ['subtypes + Weapon', 'elements + fire']);
  assert.deepEqual(merge({ ...relic, rarity: 'elite' }, [], artifact, 'unbound').printedDifferences.get('unbound'),
    ['subtypes + Weapon', 'elements + fire', 'rarity + elite']);
  const rare = change({ ...relic, attack: null, defense: null, rarity: 'elite' }, 'unbound');
  assert.equal(merge({ ...relic, rarity: 'elite' }, [], rare, 'unbound').printedDifferences.size, 0);
  for (const wrong of [relic, { ...relic, rarity: 'unique' }]) {
    assert.throws(() => merge(wrong, ['Synthetic unbound'], rare, 'unbound'), /source rarity/);
  }

  const blocked = await runStarterGauntlet({
    authority: printed, ...merge({ ...right, attack: 9 }, named), seeds: [1],
    decks: { blocked: deck({ 'Synthetic small': 35, 'Synthetic absent': 1 }) },
  });
  assert.deepEqual([blocked.decks[0]!.allCardsBound, blocked.decks[0]!.printedDifferences], [false, { 'Synthetic small': ['attack'] }]);
});

test('stand-ins play a blocked deck only as a labelled test deck that never passes', async () => {
  const run = async (standIns: boolean, changed = pool, player = {}) => await runStarterGauntlet({
    authority, pool: changed, seeds: [1], standIns, decks: {
      whole: deck({ 'Synthetic small': 36 }),
      gap: deck({ 'Synthetic small': 2, 'Synthetic large': 32, 'Synthetic unbound': 2 }),
    }, runBatch: async (jobs) => ({ ok: true, reports: jobs.map(() => report) }), ...player,
  });
  const plain = await run(false);
  assert.deepEqual([plain.pairings[0]!.status, plain.testDecks], ['blocked', undefined]);

  const test = await run(true);
  assert.deepEqual([test.classification, test.passed, test.testDecks!.ids], ['test_decks_not_the_real_decks', false, ['gap-test']]);
  assert.deepEqual([test.pairings[0]!.decks, test.pairings[0]!.status], [['whole', 'gap-test'], 'attempted']);
  const [whole, gap] = test.decks;
  assert.deepEqual([whole!.id, 'standIns' in whole!], ['whole', false]);
  assert.match(gap!.label, /not the real deck/);
  assert.deepEqual([gap!.allCardsBound, gap!.missing.map(({ name }) => name)], [false, ['Synthetic unbound']]);
  assert.deepEqual(gap!.standIns, [{ card: 'Synthetic unbound', copies: 2, playedAs: { 'Synthetic small': 2 } }],
    'a card at its copy limit is only a last resort');

  // A complete deck is never changed, and a missing Avatar has no stand-in.
  const complete = await run(true, new Map([...pool, ['unbound', { definition: facts.small!, presetIds: ['synthetic'] }]]));
  assert.deepEqual([complete.testDecks, complete.passed], [undefined, true]);
  const noAvatar = await run(true, new Map([...pool].filter(([id]) => id !== 'avatar')));
  assert.deepEqual([noAvatar.testDecks, noAvatar.pairings[0]!.status], [undefined, 'blocked']);
});

test('a stopped game is isolated with its cause and the other games still count', async () => {
  const jobs = Array.from({ length: 9 }, (_, seed) => ({ north: 'a', seed, south: 'b' }) as GameJob);
  const played = await playIsolated(jobs, async (batch): Promise<BatchOutcome> => {
    const index = batch.findIndex(({ seed }) => seed === 4 || seed === 7);
    if (index < 0) return { ok: true, reports: batch.map(() => report) };
    return { ok: false, error: batch[index]!.seed === 7 ? `batch job ${index} did not terminate`
      : `batch job ${index} failed: exercised rule mechanic is not yet supported: example order\n` };
  });
  assert.deepEqual(played.finished.map(({ job }) => job.seed), [0, 1, 2, 3, 5, 6, 8]);
  assert.deepEqual(played.stops.map(({ kind, reason, seed }) => [kind, reason, seed]), [
    ['unsupported-mechanic', 'example order', 4],
    ['action-limit', 'no result within the action limit', 7],
  ]);
  assert.equal(classifyStop('manifest fact is not yet supported by Rust: x.y').kind, 'unsupported-card-fact');
  assert.equal(classifyStop('native batch worker panicked').kind, 'engine-error');
});

test('an unverified replay is a stop, not a finished game', async () => {
  const jobs = [1, 2].map((seed) => ({ north: 'a', seed, south: 'b' }) as GameJob);
  const played = await playIsolated(jobs, async () =>
    ({ ok: true, reports: [report, { ...report, replayVerified: false }] }));
  assert.deepEqual(played.finished.map(({ job }) => job.seed), [1]);
  assert.deepEqual(played.stops.map(({ reason, seed }) => [reason, seed]), [['the game did not replay identically', 2]]);
});

test('a batch failure that does not come back is still reported', async () => {
  const jobs = Array.from({ length: 4 }, (_, seed) => ({ north: 'a', seed, south: 'b' }) as GameJob);
  const played = await playIsolated(jobs, async (batch): Promise<BatchOutcome> =>
    batch.length === 4 ? { ok: false, error: 'killed' } : { ok: true, reports: batch.map(() => report) });
  assert.deepEqual([played.finished.length, played.stops], [4, []]);
  assert.deepEqual(played.batchFailures, [{
    games: jobs.map(({ north, seed, south }) => ({ north, seed, south })), kind: 'engine-error', reason: 'killed',
  }]);
  // The same cause found in one game explains every larger batch that held it, whatever its position was.
  const explained = await playIsolated(jobs, async (batch): Promise<BatchOutcome> => {
    const index = batch.findIndex(({ seed }) => seed === 3);
    return index < 0 ? { ok: true, reports: batch.map(() => report) }
      : { ok: false, error: `batch job ${index} failed: broken` };
  });
  assert.deepEqual([explained.stops.length, explained.batchFailures], [1, []]);
  // The same error in another game does not excuse the one the engine first named.
  const other = await playIsolated(jobs, async (batch): Promise<BatchOutcome> => {
    if (batch.length === 4) return { ok: false, error: 'batch job 0 failed: broken' };
    const index = batch.findIndex(({ seed }) => seed === 3);
    return index < 0 ? { ok: true, reports: batch.map(() => report) }
      : { ok: false, error: `batch job ${index} failed: broken` };
  });
  assert.deepEqual(other.stops.map(({ seed }) => seed), [3]);
  assert.deepEqual(other.batchFailures.map(({ games }) => games), [[{ north: 'a', seed: 0, south: 'b' }]]);
  // A vaguer retry failure does not replace the game the engine first named.
  const vague = await playIsolated(jobs, async (batch): Promise<BatchOutcome> => {
    if (batch.length === 1 || batch[0]!.seed === 2) return { ok: true, reports: batch.map(() => report) };
    const cause = 'exercised rule mechanic is not yet supported: example';
    return { ok: false, error: batch.length === 4 ? `batch job 0 failed: ${cause}` : cause };
  });
  assert.deepEqual(vague.batchFailures.map(({ games }) => games.map(({ seed }) => seed)), [[0, 1], [0]]);
});

test('malformed reports are stops, never finished games', async () => {
  const job = { north: 'a', seed: 1, south: 'b' } as GameJob;
  for (const bad of [
    null, { ...report, terminal: { result: 'stopped', status: 'finished' } }, { ...report, terminal: null },
    { ...report, terminal: { ...report.terminal, result: 'stopped' } }, { ...report, terminal: { ...report.terminal, loser: 'north' } },
    { ...report, terminal: { result: 'draw', status: 'finished', winner: 'east' } }, { ...report, turnCount: -1 },
    { ...report, replayVerified: 'true' }, { ...report, terminal: { result: 'draw', status: 'finished', winner: 'north' } },
  ]) {
    const played = await playIsolated([job, { ...job, seed: 2 }], async () =>
      ({ ok: true, reports: [bad as GameReport, report] }));
    assert.deepEqual([played.finished.map(({ job: { seed } }) => seed), played.stops.map(({ seed }) => seed)], [[2], [1]],
      JSON.stringify(bad));
  }
});

test('decks whose cards do not fit together are blocked without losing other pairings', async () => {
  const misfit = new Map(pool);
  misfit.set('caller', { definition: { ...facts.caller!, summonTokenToAlliedMinionThenDrawSpell: 'small' } as GameCardDefinition,
    presetIds: ['synthetic'] });
  const result = await runStarterGauntlet({
    authority,
    decks: {
      small: deck({ 'Synthetic small': 36 }), large: deck({ 'Synthetic large': 36 }), misfit: deck({ 'Synthetic caller': 36 }),
    },
    pool: misfit,
    runBatch: async (jobs) => ({ ok: true, reports: jobs.map(() => report) }),
    seeds: [1],
  });
  assert.deepEqual(result.pairings.map(({ status }) => status), ['attempted', 'blocked', 'blocked']);
  const [, blocked] = result.pairings;
  assert.ok(blocked?.status === 'blocked' && 'reason' in blocked && blocked.reason);
  assert.equal(result.passed, false);
});

test('batch output must answer the games asked for, without repeated keys', () => {
  const jobs = [{ manifest: { manifestId: 'm' } } as unknown as GameJob];
  const row = { jobIndex: 0, manifestId: 'm', report };
  assert.deepEqual(parseBatchReports(JSON.stringify([row]), jobs), [report]);
  assert.throws(() => parseBatchReports(JSON.stringify([row]).replace('"replayVerified":true',
    '"replayVerified":false,"replayVerified":true'), jobs), /duplicate_key/);
  for (const bad of [[], {}, [null], [{ ...row, manifestId: 'other' }], [{ ...row, jobIndex: 1 }]]) {
    assert.throws(() => parseBatchReports(JSON.stringify(bad), jobs), JSON.stringify(bad));
  }
});

test('a process failure lists its games and keeps the batches before it', async () => {
  let batches = 0;
  const result = await runStarterGauntlet({
    authority,
    decks: { small: deck({ 'Synthetic small': 36 }), large: deck({ 'Synthetic large': 36 }) },
    pool,
    runBatch: async (jobs) => {
      batches += 1;
      if (batches === 2) throw new Error('spawn cargo EAGAIN');
      return { ok: true, reports: jobs.map(() => report) };
    },
    seeds: Array.from({ length: 130 }, (_, index) => index + 1),
  });
  const [played] = result.pairings;
  assert.ok(played?.status === 'attempted');
  assert.deepEqual([played.scheduled, played.finished, played.stops.length, batches], [260, 256, 4, 2]);
  assert.deepEqual(played.stops[0], {
    kind: 'engine-error', north: 'small', reason: 'spawn cargo EAGAIN', seed: 129, south: 'large',
  });
  assert.equal(result.passed, false);
});

test('a run needs seeds, and runaway process output is cut off', async () => {
  await assert.rejects(runStarterGauntlet({ authority, decks: {}, pool, seeds: [] }), /at least one seed/);
  await assert.rejects(
    runProcess(process.execPath, ['-e', "setInterval(()=>process.stdout.write('x'.repeat(65536)),1)"], '',
      { outputBytes: 1_000_000 }), /more than 1000000 bytes/);
  await assert.rejects(runProcess(process.execPath, ['-e', 'setInterval(()=>{},1000)'], '', { milliseconds: 300 }),
    /did not finish within/);
  await assert.rejects(runProcess(process.execPath, ['-e', "process.kill(process.pid,'SIGKILL')"], ''),
    /ended by SIGKILL/);
});

test('playable pairings run natively from both seats while a blocked deck is only reported', async () => {
  const result = await runStarterGauntlet({
    authority,
    decks: {
      small: deck({ 'Synthetic small': 36 }),
      large: deck({ 'Synthetic large': 36 }),
      blocked: deck({ 'Synthetic unbound': 36 }),
    },
    missingPieces: { 'Synthetic unbound': ['effect/example'] },
    pool,
    runBatch: rustBatchRunner(2, 2),
    seeds: [1, 2],
  });
  assert.deepEqual(result.pairings.map(({ decks, status }) => [...decks, status]), [
    ['small', 'large', 'attempted'], ['small', 'blocked', 'blocked'], ['large', 'blocked', 'blocked'],
  ]);
  const [played] = result.pairings;
  assert.ok(played?.status === 'attempted');
  assert.equal(played.scheduled, 4);
  assert.equal(played.finished + played.stops.length, 4);
  assert.deepEqual(played.stops, []);
  const wins = Object.values(played.wins).reduce((sum, { first, second }) => sum + first + second, 0);
  assert.equal(wins + played.draws, 4);
  assert.equal(result.passed, false, 'a blocked pairing is not a pass');
  assert.deepEqual(result.missingPieces, [{ cards: ['Synthetic unbound'], piece: 'effect/example' }]);
});

test('the coverage player prefers an unplayed card, then the least-used action', () => {
  const action = (kind: string, cardId?: string): RustLegalAction => ({
    actionId: `${kind}:${cardId}`, descriptor: { kind, ...(cardId ? { cardId } : {}) }, label: '', seat: 'north', stateVersion: 0,
  });
  const actions = [action('end-turn'), action('cast-magic', 'old'), action('cast-magic', 'new')];
  const tally: CoverageTally = new Map([['old', new Map([['cast-magic', 1]])]]);
  assert.equal(chooseCoverageAction(actions, tally, new Map(), () => 0).actionId, 'cast-magic:new');
  tally.set('new', new Map([['cast-magic', 3]]));
  tally.set('', new Map([['end-turn', 2]]));
  assert.equal(chooseCoverageAction(actions, tally, new Map(), () => 0).actionId, 'cast-magic:old');
});

test('coverage play is repeatable and names any card it never played', async () => {
  const run = () => runStarterGauntlet({
    authority,
    decks: { small: deck({ 'Synthetic small': 36 }), large: deck({ 'Synthetic large': 35, 'Synthetic caller': 1 }) },
    pool,
    seeds: [1],
  });
  const result = await run();
  assert.deepEqual(await run(), result);
  const [played] = result.pairings;
  assert.ok(played?.status === 'attempted');
  assert.equal(played.finished + played.stops.length, 2);
  assert.deepEqual(result.coverage?.map(({ deck: id }) => id), ['small', 'large']);
  assert.equal(result.passed, played.stops.length === 0
    && result.coverage!.every(({ neverPlayed }) => neverPlayed.length === 0));
  for (const { neverPlayed, plays } of result.coverage!) {
    for (const [name, times] of Object.entries(plays)) assert.equal(neverPlayed.includes(name), times === 0, name);
  }
});

test('a broken session costs one coverage game, not the campaign', async () => {
  const good = createGameManifest({
    authority: { mode: 'private-local', contentHash: authority.authorityHash, revisionId: authority.revisionId },
    cards: { avatar: facts.avatar!, site: facts.site!, small: facts.small! },
    decks: {
      north: { avatar: 'avatar', atlas: Array<string>(16).fill('site'), spellbook: Array<string>(36).fill('small') },
      south: { avatar: 'avatar', atlas: Array<string>(16).fill('site'), spellbook: Array<string>(36).fill('small') },
    },
    firstSeat: 'north', seed: 1,
  });
  const job = (manifest: typeof good, seed: number) => ({ manifest, north: 'a', seed, south: 'b' });
  const played = await playForCoverage(
    [job({ ...good, manifestId: `sha256:${'1'.repeat(64)}` }, 1), job(good, 2)], new Map(), new Map(), (id) => id);
  assert.deepEqual(played.stops.map(({ kind, seed }) => [kind, seed]), [['engine-error', 1]]);
  assert.deepEqual(played.finished.map(({ job: { seed } }) => seed), [2]);

  let starts = 0;
  const restarted = await playForCoverage([job(good, 1), job(good, 2)], new Map(), new Map(), (id) => id, async () => {
    starts += 1;
    if (starts === 1) throw new Error('no session');
    return await RustSessionClient.start();
  });
  assert.deepEqual(restarted.stops.map(({ reason, seed }) => [reason, seed]), [['no session', 1]]);
  assert.deepEqual(restarted.finished.map(({ job: { seed } }) => seed), [2]);

  const unread = await playForCoverage([job(good, 1)], new Map(), new Map(), (id) => id, async () => {
    const session = await RustSessionClient.start();
    const step = session.step.bind(session);
    session.step = async (request) => {
      const accepted = await step(request);
      if (JSON.stringify(accepted.receipt).includes('"site-played"')) {
        session.publicView = async () => { throw new Error('view lost'); };
      }
      return accepted;
    };
    return session;
  });
  assert.deepEqual(unread.stops.map(({ card, reason }) => [card, reason]), [['site', 'view lost']]);

  let stale = 0;
  const mixed = await playForCoverage([job(good, 1), job(good, 2)], new Map(), new Map(), (id) => id, async () => {
    const session = await RustSessionClient.start();
    const open = session.newSession.bind(session);
    stale += 1;
    if (stale === 1) session.newSession = async (text) => ({ ...await open(text), manifestId: `sha256:${'2'.repeat(64)}` });
    return session;
  });
  assert.deepEqual(mixed.stops.map(({ reason, seed }) => [reason, seed]), [['the session opened a different game', 1]]);
  assert.deepEqual([mixed.finished.map(({ job: { seed } }) => seed), stale], [[2], 2]);

  const late = await playForCoverage([job(good, 1)], new Map(), new Map(), (id) => id, async () => {
    const session = await RustSessionClient.start();
    Object.defineProperty(session, 'failure', { value: new Error('broken after the last reply') });
    return session;
  });
  assert.deepEqual([late.finished.length, late.stops], [1, []]);
  assert.deepEqual(late.batchFailures.map(({ games, reason }) => [games, reason]),
    [[[{ north: 'a', seed: 1, south: 'b' }], 'broken after the last reply']]);

  let sessions = 0;
  const dropped = await playForCoverage([job(good, 1), job(good, 2)], new Map(), new Map(), (id) => id, async () => {
    const session = await RustSessionClient.start();
    sessions += 1;
    if (sessions === 1) {
      const step = session.step.bind(session);
      session.step = async (request) => {
        const accepted = await step(request);
        const receipt = JSON.stringify(accepted.receipt);
        if (receipt.includes('"site-played"')) throw new Error('session ended');
        return accepted;
      };
    }
    return session;
  });
  assert.deepEqual(dropped.stops.map(({ card, reason, seed }) => [card, reason, seed]), [['site', 'session ended', 1]]);
  assert.deepEqual([dropped.finished.map(({ job: { seed } }) => seed), sessions], [[2], 2]);
});

test('a batch larger than the stored-record limit still reaches the engine', async () => {
  // Real card ids are long, so pad these until one batch holds more than 2 MB of manifests.
  const long = (id: string) => `${id}-${'x'.repeat(200)}`;
  const cards = [...authority.cards.map((card) => ({ ...card, stableId: long(card.stableId) }))];
  const longPool = new Map([...pool].filter(([id]) => id !== 'caller').map(([id, binding]) => [long(id), binding]));
  const seeds = Array.from({ length: 100 }, (_, index) => index + 1);
  let bytes = 0;
  const run = rustBatchRunner(2, 2);
  const result = await runStarterGauntlet({
    authority: { ...authority, cards },
    decks: { small: deck({ 'Synthetic small': 36 }), large: deck({ 'Synthetic large': 36 }) },
    pool: longPool,
    runBatch: async (jobs) => {
      bytes = Math.max(bytes, jobs.reduce((sum, { manifest }) => sum + JSON.stringify(manifest).length, 0));
      return await run(jobs);
    },
    seeds,
  });
  assert.ok(bytes > 2_000_000);
  const [played] = result.pairings;
  assert.ok(played?.status === 'attempted');
  assert.deepEqual([played.finished, played.stops, result.passed], [200, [], true]);
});

test('combat choices name the attacker, and controlled turns credit the deck being played', () => {
  const cards = new Map([['a', 'attacker'], ['d', 'defender']]);
  const act = (descriptor: Record<string, string>, seat: 'north' | 'south' = 'north') => ({ descriptor, seat });
  const combat = { decisionSeat: 'north', pendingCombat: { attacker: { instanceId: 'a' } } };
  assert.equal(attributeAction(act({ kind: 'resolve-strike' }), combat, cards, 'defender').cardId, 'attacker');
  assert.equal(attributeAction(act({ kind: 'choose' }), { pendingCombat: null }, cards, 'spell').cardId, 'spell');
  assert.equal(attributeAction(act({ kind: 'discard-card' }), { pendingCombat: null }, cards, 'spell').cardId, 'spell');
  assert.equal(attributeAction(act({ kind: 'draw-spell' }),
    { decisionSeat: 'north', players: { north: { avatar: { cardId: 'sorcerer' } } } }, cards, 'spell').cardId, 'sorcerer');
  assert.equal(attributeAction(act({ kind: 'end-turn' }), { pendingCombat: null }, cards, 'spell').cardId, null);
  assert.deepEqual(
    attributeAction(act({ kind: 'cast-magic', cardId: 'spell' }, 'south'), { decisionSeat: 'north' }, cards, null),
    { cardId: 'spell', deckSeat: 'north', named: 'spell' });
});

test('only a card that left its owner\'s hand counts as played, and only for that deck', () => {
  const tallies = { north: newDeckEvidence(), south: newDeckEvidence() };
  const event = (type: string, payload: Record<string, string>) => ({ events: [{ type, payload }] });
  assert.equal(recordPlays(event('magic-cast', { cardId: 'shared', seat: 'south' }), tallies), 'shared');
  recordPlays(event('minion-summoned', { cardId: 'raised', seat: 'south', sourceInstanceId: 'spell' }), tallies);
  recordPlays(event('random-choice-started', { cardId: 'deferred', seat: 'north' }), tallies);
  assert.equal(tallies.south.plays.get('shared') ?? 0, 1);
  assert.equal(tallies.north.plays.get('shared') ?? 0, 0);
  assert.equal(tallies.south.plays.get('raised') ?? 0, 0);
  assert.equal(tallies.north.plays.get('deferred') ?? 0, 0);
  assert.equal(actionCard({ kind: 'move-aura', auraInstanceId: 'x' }, new Map([['x', 'storm']])), 'storm');
  assert.equal(actionCard({ kind: 'drop-artifacts', artifactInstanceIds: ['r'], unit: { instanceId: 'u' } },
    new Map([['r', 'relic'], ['u', 'bearer']])), 'bearer');
});
