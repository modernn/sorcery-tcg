import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { inspect } from 'node:util';

import { applyCardCorrections, loadCorrectedCards } from '../../src/authority/card-corrections.ts';
import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash } from '../../src/authority/hash.ts';
import { AuthorityValidationError, type NormalizedCard } from '../../src/authority/schemas.ts';

function card(id: string, overrides: Partial<NormalizedCard> = {}): NormalizedCard {
  return {
    stableId: id, officialSourceId: null, name: `Synthetic ${id}`, cardType: 'minion', elements: [], rarity: 'ordinary',
    manaCost: 1, attack: 3, defense: null, life: null, thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    rulesText: '', subtypes: ['Spirit'], printingSlugs: [id], ...overrides,
  };
}

const blank = card('blank');
const site = card('site', { cardType: 'site', attack: null, manaCost: null, subtypes: [] });
const complete = card('complete', { defense: 2 });
const official = {
  authorityHash: identityHash({ fixture: 'official' }), revisionId: 'synthetic', cards: [blank, site, complete],
};
const hashOf = (value: NormalizedCard) => identityHash(value as unknown as JsonValue);
const printed = { kind: 'printed-card', locator: 'synthetic printed card', contentHash: null };
const fillDefense = {
  cardId: 'blank', name: blank.name, sourceCardHash: hashOf(blank), defense: 4, reason: 'blank in file', sources: [printed],
};
const addTower = {
  cardId: 'site', name: site.name, sourceCardHash: hashOf(site), addSubtypes: ['Tower'], reason: 'dropped from file',
  sources: [{ kind: 'earlier-snapshot', locator: 'synthetic base', contentHash: official.authorityHash }],
};
function file(...corrections: unknown[]) {
  return { schemaVersion: 1, revisionId: official.revisionId, authorityHash: official.authorityHash, corrections };
}

function codes(run: () => unknown): readonly string[] {
  try {
    run();
  } catch (error: unknown) {
    if (error instanceof AuthorityValidationError) return error.diagnostics.map(({ code }) => code);
    throw error;
  }
  return [];
}

test('corrections fill gaps in memory and mark the result as not purely official', () => {
  const before = structuredClone(official);
  const result = applyCardCorrections(file(fillDefense, addTower), official);
  assert.deepEqual(result.cards, [{ ...blank, defense: 4 }, { ...site, subtypes: ['Tower'] }, complete]);
  assert.notEqual(result.authorityHash, official.authorityHash);
  assert.equal(result.corrections?.officialAuthorityHash, official.authorityHash);
  assert.equal(result.corrections?.count, 2);
  assert.notEqual(applyCardCorrections(file(fillDefense), official).authorityHash, result.authorityHash);
  assert.deepEqual(official, before);
});

test('corrections cannot replace an official value, skip evidence or outlive the record they fix', () => {
  const invalid: readonly [unknown, string][] = [
    [file({ ...fillDefense, cardId: 'complete', name: complete.name, sourceCardHash: hashOf(complete) }), 'defense_not_blank_beside_attack'],
    [file({ ...addTower, addSubtypes: undefined, defense: 1 }), 'defense_not_blank_beside_attack'],
    [file({ ...fillDefense, addSubtypes: ['Spirit'] }), 'subtype_already_present'],
    [file({ ...fillDefense, sourceCardHash: hashOf(complete) }), 'corrected_card_changed_or_absent'],
    [file({ ...fillDefense, name: 'Someone Else' }), 'corrected_card_changed_or_absent'],
    [file({ ...fillDefense, cardId: 'missing' }), 'corrected_card_changed_or_absent'],
    [file(fillDefense, fillDefense), 'duplicate_correction'],
    [{ ...file(fillDefense), revisionId: 'other' }, 'corrections_for_other_snapshot'],
    [{ ...file(fillDefense), authorityHash: hashOf(blank) }, 'corrections_for_other_snapshot'],
    [file({ ...fillDefense, defense: undefined }), 'custom'],
    [file({ ...fillDefense, attack: 9 }), 'unrecognized_key'],
    [file({ ...fillDefense, sources: [] }), 'too_small'],
    [file({ ...addTower, sources: [{ ...addTower.sources[0], contentHash: null }] }), 'custom'],
    [file(), 'too_small'],
  ];
  for (const [input, expected] of invalid) assert.deepEqual(codes(() => applyCardCorrections(input, official)), [expected]);
});

test('corrections load by revision, and no file leaves the official snapshot as it is', async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'sorcery-corrections-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  assert.deepEqual(await loadCorrectedCards(root, official), {
    authorityHash: official.authorityHash, cards: official.cards, corrections: null,
  });
  await mkdir(join(root, 'corrections'));
  await writeFile(join(root, 'corrections', 'synthetic.json'), JSON.stringify(file(fillDefense)));
  assert.equal((await loadCorrectedCards(root, official)).cards[0]?.defense, 4);
  for (const contents of [
    '{', '{"Private words":1,"Private words":2}', '{"Private words": oops}',
    JSON.stringify({ ...file(fillDefense), 'Private words': 1 }),
    JSON.stringify(file({ ...fillDefense, cardId: 'Private words' })),
    JSON.stringify(file({ ...fillDefense, 'Private words': 1 })),
  ]) {
    await writeFile(join(root, 'corrections', 'synthetic.json'), contents);
    await assert.rejects(loadCorrectedCards(root, official), (error: unknown) => {
      assert.ok(error instanceof AuthorityValidationError);
      assert.doesNotMatch(inspect(error), /Private/);
      return true;
    });
  }
});
