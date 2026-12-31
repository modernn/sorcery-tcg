import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson, type JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash } from '../../src/authority/hash.ts';
import { createGameManifest, validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = () => ({ ...base, cardType: 'minion', attack: 1, defense: 2 });
const validate = (card: unknown) => validateCardDefinition(card as GameCardDefinition, 'synthetic');
function effects(query: unknown) {
  return [
    ...['summon-token', 'conjure-token'].flatMap((op) => ['choose-site', 'each-site'].map((destination) =>
      ({ op, token: 'synthetic-token', count: 1, destination: { [destination]: query } }))),
    { op: 'damage', amount: { sites: query }, recipients: { query: { area: 'source' } } },
    { op: 'lose-life', amount: { sites: query }, who: 'controller' },
    { op: 'projectile', amount: { sites: query } },
  ];
}
function cards(program: unknown) {
  return [
    { ...base, cardType: 'magic', effectProgram: program },
    ...['genesisProgram', 'atStartOfControllerTurnProgram', 'atEndOfControllerTurnProgram',
      'deathriteProgram', 'afterSurvivingDamageProgram', 'activatedProgram'].map((field) =>
      ({ ...minion(), [field]: field === 'activatedProgram'
        ? { cost: [{ cost: 'tap' }], program } : program })),
    { cardType: 'site', elements: ['earth'], genesisProgram: program },
    { cardType: 'site', elements: ['earth'], activatedProgram: { cost: [], limit: 'once-per-turn', program } },
    { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false,
      activatedProgram: { cost: [{ cost: 'tap' }], program } },
  ];
}
const staticCard = (query: unknown) => ({ ...minion(), staticProgram: { effects: [
  { op: 'mod-power', recipients: 'self', amount: 1, per: { sites: query } },
] } });

test('every query consumer refuses water in every entry', () => {
  for (const area of ['realm', 'near-controller-avatar', 'near-source']) {
    const query = { area, controller: 'any', adjacentTo: 'water' };
    for (const effect of effects(query)) {
      for (const card of cards({ effects: [effect] })) assert.throws(() => validate(card));
      assert.throws(() => validate(cards({ effects: [effect] })[0]), /adjacentTo/);
    }
    assert.throws(() => validate(staticCard(query)), /adjacentTo/);
  }
});

test('wrong words, types and unknown fields refuse at load for every consumer and entry', () => {
  const queries = [
    { area: 'realm', controller: 'any', unknown: true },
    ...['land', 'Water', '', null, undefined, [], ['water'], {}, { water: null }, true, 1].map((adjacentTo) =>
      ({ area: 'realm', controller: 'any', adjacentTo })),
  ];
  for (const query of queries) {
    for (const effect of effects(query)) {
      for (const card of cards({ effects: [effect] })) assert.throws(() => validate(card));
    }
    assert.throws(() => validate(staticCard(query)));
  }
});

test('omitted filter preserves program and manifest bytes and hashes', () => {
  for (const area of ['realm', 'near-controller-avatar', 'near-source']) {
    for (const controller of ['any', 'allied', 'enemy']) {
      const query = { area, controller };
      const program = { effects: [{ op: 'lose-life', who: 'controller', amount: { sites: query } }] };
      const card = { ...minion(), genesisProgram: program };
      const before = JSON.stringify(card);
      validate(card);
      assert.equal(JSON.stringify(card), before);
      assert.equal(identityHash(card), identityHash(JSON.parse(before) as JsonValue));
    }
  }
  const program = { effects: [{ op: 'lose-life', who: 'controller', amount: {
    sites: { area: 'realm', controller: 'any' },
  } }] };
  const card = cards(program)[0];
  const manifest = createGameManifest({
    authority: { mode: 'synthetic', revisionId: 'synthetic-water-query', contentHash: `sha256:${'1'.repeat(64)}` },
    seed: 1, firstSeat: 'north',
    cards: { avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
      site: { cardType: 'site', elements: ['earth'] }, spell: card } as Record<string, GameCardDefinition>,
    decks: Object.fromEntries(['north', 'south'].map((seat) => [seat, {
      avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['spell', 'spell', 'spell'],
    }])) as Record<'north' | 'south', { avatar: string; atlas: string[]; spellbook: string[] }>,
  });
  assert.equal(canonicalJson(manifest.cards.spell as JsonValue), canonicalJson(card as JsonValue));
  const before = JSON.parse(JSON.stringify(manifest)) as Record<string, JsonValue>;
  (before.cards as Record<string, JsonValue>).spell = card as JsonValue;
  assert.equal(canonicalJson(manifest), canonicalJson(before));
  assert.equal(identityHash(manifest), identityHash(before));
  assert.doesNotMatch(JSON.stringify(manifest), /adjacentTo/);
});
