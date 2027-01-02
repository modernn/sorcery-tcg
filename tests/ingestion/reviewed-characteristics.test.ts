import assert from 'node:assert/strict';
import test from 'node:test';
import { identityHash } from '../../src/authority/hash.ts';
import type { JsonValue } from '../../src/authority/canonical-json.ts';
import type { PrivateCardSnapshot } from '../../src/authority/private-cards.ts';
import { assertPrintedCardFacts, presetCardCatalog } from '../../src/ingestion/preset-card-pool.ts';
import { baselineGameDefinition } from '../../src/commands/run-private-game-check.ts';
import { buildCandidateManifest } from '../../src/ingestion/candidate-manifest.ts';
import type { GameCardDefinition } from '../../src/engine/game.ts';
import { mergeReviewedCardBindings } from '../../src/ingestion/reviewed-card-bindings.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const source = {
  stableId: 'synthetic-token', name: 'Synthetic token', cardType: 'minion' as const,
  attack: 1, defense: 1, manaCost: null, life: null, elements: [], thresholds,
  rarity: 'ordinary' as const, subtypes: ['Beast'], rulesText: '', printingSlugs: [], officialSourceId: null,
};
const authority: PrivateCardSnapshot = {
  authorityHash: identityHash({ fixture: 'reviewed-characteristics' }), revisionId: 'synthetic', cards: [source],
  format: { atlasMinimum: 30, spellbookMinimum: 60, avatarCount: 1,
    copyLimits: { ordinary: 4, exceptional: 3, elite: 2, unique: 1 }, name: 'Constructed',
    effectiveDate: '2026-01-01', parentFormatStableId: null, scope: null },
};
const facts = { cardType: 'minion', attack: 1, defense: 1, manaCost: null, thresholds,
  token: true, ordinary: true, elements: ['air'], subtypes: ['Beast', 'Undead'] };
const row = {
  cardId: source.stableId, sourceCardHash: identityHash(source as unknown as JsonValue), facts,
  characteristicSupplement: { elements: ['air'], subtypes: ['Undead'],
    sources: [{ contentHash: identityHash({ fixture: 'synthetic retained rule source' }), locator: 'Token characteristics' }] },
  review: { entireRulesText: true, proofs: ['synthetic source-characteristic consistency proof'] },
};
function binding(changed: unknown = row) {
  return { schemaVersion: 1, authorityHash: authority.authorityHash, revisionId: authority.revisionId, cards: [changed] };
}

test('reviewed supplements preserve printed absence and combine retained with sourced characteristics', () => {
  const merged = mergeReviewedCardBindings(binding(), authority, new Map());
  assert.deepEqual(merged.get(source.stableId)?.definition, facts);
  assert.equal(source.manaCost, null);
  assert.deepEqual(source.elements, []);
  assert.deepEqual(source.subtypes, ['Beast']);
});

test('supplements cannot replace printed scalars, remove retained traits or evade source identity', () => {
  for (const changed of [
    { ...row, facts: { ...facts, manaCost: 0 } },
    { ...row, facts: { ...facts, attack: 9 } },
    { ...row, facts: { ...facts, thresholds: { ...thresholds, air: 1 } } },
    { ...row, facts: { ...facts, ordinary: false } },
    { ...row, facts: { ...facts, subtypes: ['Undead'] } },
    { ...row, facts: { ...facts, elements: ['water'] } },
    { ...row, facts: { ...facts, subtypes: undefined } },
    { ...row, sourceCardHash: identityHash({ stale: true }) },
    { ...row, characteristicSupplement: undefined },
    { ...row, characteristicSupplement: { ...row.characteristicSupplement, sources: [] } },
    { ...row, characteristicSupplement: { ...row.characteristicSupplement, manaCost: 0 } },
  ]) assert.throws(() => mergeReviewedCardBindings(binding(changed), authority, new Map()));
});

const artifactSource = { ...source, cardType: 'artifact' as const, attack: null, defense: null,
  rarity: null, elements: ['air'] as const, subtypes: ['Device'] };
const artifactFacts = { cardType: 'artifact', manaCost: null, thresholds, token: true,
  grantsBearerPower: 2, rarity: 'ordinary', elements: ['earth', 'air'], subtypes: ['Device', 'Weapon'] };
const artifactRow = { ...row, sourceCardHash: identityHash(artifactSource as unknown as JsonValue),
  facts: artifactFacts, characteristicSupplement: { rarity: 'ordinary', elements: ['earth'], subtypes: ['Weapon'],
    sources: row.characteristicSupplement.sources } };
const artifactAuthority: PrivateCardSnapshot = { ...authority, cards: [artifactSource] };

test('reviewed artifact supplements fill absent rarity while preserving retained traits and source identity', () => {
  const originalHash = identityHash(artifactSource as unknown as JsonValue);
  const pool = mergeReviewedCardBindings(binding(artifactRow), artifactAuthority, new Map());
  assert.deepEqual(pool.get(source.stableId)?.definition, artifactFacts);
  assert.equal(identityHash(artifactSource as unknown as JsonValue), originalHash);
  assert.equal(artifactSource.rarity, null);
  assert.equal(presetCardCatalog(artifactAuthority, pool).cards[0]?.rarity, 'ordinary');
  assert.throws(() => assertPrintedCardFacts(artifactSource, artifactFacts as GameCardDefinition, 'preset binding'));
  const retainedFacts = { ...artifactFacts, rarity: undefined, elements: ['air'], subtypes: ['Device'] };
  assertPrintedCardFacts(artifactSource, retainedFacts as unknown as GameCardDefinition, 'preset binding');
});

test('artifact supplements cannot overwrite rarity, invent unreviewed characteristics, or bypass printed scalars', () => {
  for (const changed of [
    { ...artifactRow, facts: { ...artifactFacts, rarity: undefined } },
    { ...artifactRow, facts: { ...artifactFacts, rarity: 'elite' } },
    { ...artifactRow, facts: { ...artifactFacts, subtypes: ['Weapon'] } },
    { ...artifactRow, facts: { ...artifactFacts, subtypes: undefined } },
    { ...artifactRow, facts: { ...artifactFacts, elements: ['earth'] } },
    { ...artifactRow, facts: { ...artifactFacts, manaCost: 0 } },
    { ...artifactRow, facts: { ...artifactFacts, thresholds: { ...thresholds, air: 1 } } },
    { ...artifactRow, characteristicSupplement: undefined },
    { ...artifactRow, characteristicSupplement: { ...artifactRow.characteristicSupplement, sources: [] } },
    { ...artifactRow, sourceCardHash: identityHash({ stale: true }) },
  ]) assert.throws(() => mergeReviewedCardBindings(binding(changed), artifactAuthority, new Map()));

  const retained = { ...artifactSource, rarity: 'elite' as const };
  const retainedRow = { ...artifactRow, sourceCardHash: identityHash(retained as unknown as JsonValue) };
  const knownFacts = { ...artifactFacts, rarity: 'elite', elements: ['air'], subtypes: ['Device'] };
  const knownPool = mergeReviewedCardBindings(binding({ ...retainedRow, facts: knownFacts,
    characteristicSupplement: undefined }), { ...authority, cards: [retained] }, new Map());
  assert.deepEqual(knownPool.get(source.stableId)?.definition, knownFacts);
  for (const rarity of ['ordinary', 'elite']) {
    assert.throws(() => mergeReviewedCardBindings(binding({ ...retainedRow,
      facts: { ...artifactFacts, rarity }, characteristicSupplement: { ...artifactRow.characteristicSupplement, rarity },
    }), { ...authority, cards: [retained] }, new Map()), /only fill absent artifact rarity/);
  }
  assert.throws(() => mergeReviewedCardBindings(binding({ ...row,
    characteristicSupplement: { ...row.characteristicSupplement, rarity: 'ordinary' },
  }), authority, new Map()), /only fill absent artifact rarity/);
});

test('both Site ingestion paths require exact printed subtypes without inventing empty-source traits', () => {
  for (const printed of [[], ['River']]) {
    const siteSource = { ...source, cardType: 'site' as const, attack: null, defense: null,
      manaCost: null, elements: ['water'] as const, subtypes: printed };
    const siteAuthority = { ...authority, cards: [siteSource] };
    const originalHash = identityHash(siteSource as unknown as JsonValue);
    for (const supplied of [undefined, [], ['River'], ['Tower'], ['River', 'River'], ['Tower', 'River']]) {
      const siteFacts = { cardType: 'site', elements: ['water'], ordinary: true,
        ...(supplied !== undefined ? { subtypes: supplied } : {}) };
      const accept = supplied === undefined ? printed.length === 0 : JSON.stringify(supplied) === JSON.stringify(printed);
      const preset = () => assertPrintedCardFacts(siteSource, siteFacts as GameCardDefinition, 'preset binding');
      const reviewed = () => mergeReviewedCardBindings(binding({ cardId: siteSource.stableId,
        sourceCardHash: originalHash, facts: siteFacts, review: row.review }), siteAuthority, new Map());
      if (accept) { preset(); reviewed(); } else { assert.throws(preset); assert.throws(reviewed); }
    }
    assert.throws(() => mergeReviewedCardBindings(binding({ cardId: siteSource.stableId,
      sourceCardHash: originalHash, facts: { cardType: 'site', elements: ['water'], ordinary: true, subtypes: printed },
      characteristicSupplement: row.characteristicSupplement, review: row.review }), siteAuthority, new Map()), /supplements require/);
    assert.equal(identityHash(siteSource as unknown as JsonValue), originalHash);
  }
});

test('official keywords and umbrellas are never dropped without a review that names them', () => {
  const plain = { ...source, manaCost: 1 };
  const plainFacts = {
    cardType: 'minion', attack: 1, defense: 1, manaCost: 1, thresholds, ordinary: true, subtypes: ['Beast'],
  };
  const noTags = { category: 'Spell', slot: null, keywords: [], umbrellas: [], back: null };
  for (const tags of [{ keywords: ['Ward'] }, { umbrellas: ['Knight'] }]) {
    const tagged = { ...plain, officialDetails: { ...noTags, ...tags } };
    const within: PrivateCardSnapshot = { ...authority, cards: [tagged] };
    const review = (officialDetails?: unknown) => binding({
      cardId: tagged.stableId, sourceCardHash: identityHash(tagged as unknown as JsonValue), facts: plainFacts,
      review: { ...row.review, ...(officialDetails === undefined ? {} : { officialDetails }) },
    });
    assert.throws(() => baselineGameDefinition(tagged), /does not cover the official/);
    assert.throws(() => assertPrintedCardFacts(tagged, plainFacts as GameCardDefinition, 'preset binding'),
      /does not cover the official/);
    const deck = { avatar: tagged.stableId, atlas: [], spellbook: [] };
    assert.deepEqual(buildCandidateManifest(within, {} as never, 1, { north: deck, south: deck }).diagnostics,
      [{ cardId: tagged.stableId, reason: 'unsupported-card-facts' }]);
    for (const incomplete of [undefined, { keywords: [], umbrellas: [] }, { keywords: ['Ward'], umbrellas: ['Knight'] }]) {
      assert.throws(() => mergeReviewedCardBindings(review(incomplete), within, new Map()), /does not cover the official/);
    }
    const exact = { keywords: [], umbrellas: [], ...tags };
    assert.equal(mergeReviewedCardBindings(review(exact), within, new Map()).size, 1);
  }
  const untagged = { ...plain, officialDetails: noTags };
  assert.equal(baselineGameDefinition(untagged).cardType, 'minion');
});

test('a Demon whose facts neither list subtypes nor say demon is refused', () => {
  const demon = { ...source, subtypes: ['Demon'] };
  const load = (extra: object) => mergeReviewedCardBindings(binding({
    ...row, characteristicSupplement: undefined, sourceCardHash: identityHash(demon as unknown as JsonValue),
    facts: { ...facts, elements: [], subtypes: undefined, ...extra },
  }), { ...authority, cards: [demon] }, new Map());
  assert.throws(() => load({}), /source demon/);
  assert.doesNotThrow(() => load({ demon: true }));
  assert.doesNotThrow(() => load({ subtypes: ['Demon'] }));
});
