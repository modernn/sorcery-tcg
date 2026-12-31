import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import { applyCardCorrections, loadCorrectedCards } from '../../src/authority/card-corrections.ts';
import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash } from '../../src/authority/hash.ts';
import type { NormalizedCard } from '../../src/authority/schemas.ts';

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
  const invalid: readonly [unknown, RegExp][] = [
    [file({ ...fillDefense, cardId: 'complete', name: complete.name, sourceCardHash: hashOf(complete) }), /only fill a blank/],
    [file({ ...addTower, addSubtypes: undefined, defense: 1 }), /only fill a blank/],
    [file({ ...fillDefense, addSubtypes: ['Spirit'] }), /already present/],
    [file({ ...fillDefense, sourceCardHash: hashOf(complete) }), /changed or is absent/],
    [file({ ...fillDefense, name: 'Someone Else' }), /changed or is absent/],
    [file({ ...fillDefense, cardId: 'missing' }), /changed or is absent/],
    [file(fillDefense, fillDefense), /duplicate/],
    [{ ...file(fillDefense), revisionId: 'other' }, /different official snapshot/],
    [{ ...file(fillDefense), authorityHash: hashOf(blank) }, /different official snapshot/],
    [file({ ...fillDefense, defense: undefined }), /must supply/],
    [file({ ...fillDefense, attack: 9 }), /attack/],
    [file({ ...fillDefense, sources: [] }), /sources/],
    [file({ ...addTower, sources: [{ ...addTower.sources[0], contentHash: null }] }), /named by its hash/],
    [file(), /corrections/],
  ];
  for (const [input, message] of invalid) assert.throws(() => applyCardCorrections(input, official), message);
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
  await writeFile(join(root, 'corrections', 'synthetic.json'), '{');
  await assert.rejects(loadCorrectedCards(root, official));
});
