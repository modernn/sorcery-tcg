import assert from 'node:assert/strict';
import test from 'node:test';
import { createGameManifest, validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const filter = { kind: 'minion', controller: 'allied', subtype: 'Dragon' };
const selection = { kind: 'location', relation: 'nearby', orNear: filter };
const program = (target: unknown = selection) => ({ selection: target,
  effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'location' } } }] });
const magic = (effectProgram: unknown) => ({ ...base, cardType: 'magic', effectProgram });
const minion = (extra: object = {}) => ({ ...base, cardType: 'minion', attack: 1, defense: 3, subtypes: [], ...extra });
const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');

test('location anchor admits Magic and combines with caster exclusion', () => {
  assert.doesNotThrow(() => validate(magic(program())));
  assert.doesNotThrow(() => validate(magic({ selection, effects: [
    { op: 'damage', amount: 1, recipients: { query: { area: 'location', excludeCaster: true } } },
  ] })));
});

test('strict filter fields, object shape, kind, controller and relation', () => {
  for (const orNear of [null, undefined, [], ['minion', 'allied', 'Dragon'], {},
    { kind: 'minion', controller: 'allied' }, { kind: 'minion', subtype: 'Dragon' },
    { controller: 'allied', subtype: 'Dragon' }, { ...filter, kind: 'avatar' },
    { ...filter, controller: 'enemy' }, { ...filter, controller: 'any' },
    { ...filter, subtype: null }, { ...filter, subtype: [] }, { ...filter, subtype: '' },
    { ...filter, subtype: 'a'.repeat(33) }, { ...filter, extra: true }]) {
    assert.throws(() => validate(magic(program({ ...selection, orNear }))));
  }
  for (const relation of ['adjacent', 'anywhere', { measured: 2 }]) {
    assert.throws(() => validate(magic(program({ ...selection, relation }))));
  }
  for (const kind of ['unit', 'site']) {
    assert.throws(() => validate(magic(program({ ...selection, kind }))));
  }
  assert.throws(() => validate(magic(program({ ...selection, extra: 1 }))));
});

test('every non-Magic entry refuses the location anchor', () => {
  for (const field of ['genesisProgram', 'atStartOfControllerTurnProgram', 'atEndOfControllerTurnProgram',
    'deathriteProgram', 'afterSurvivingDamageProgram', 'activatedProgram', 'staticProgram', 'playProgram']) {
    const value = field === 'activatedProgram' ? { cost: [{ cost: 'tap' }], program: program() } : program();
    for (const card of [minion(), { cardType: 'site', elements: ['earth'] }]) {
      assert.throws(() => validate({ ...card, [field]: value }), field);
    }
  }
  assert.throws(() => validate({ cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false,
    activatedProgram: { cost: [{ cost: 'tap' }], program: program() } }));
});

function manifest(missing?: string, legacy = false, anchored = true) {
  const cards: Record<string, unknown> = {
    avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
    site: { cardType: 'site', elements: ['earth'] },
    spell: magic(program(anchored ? selection : { kind: 'location', relation: 'nearby' })),
    ally: minion({ genesisProgram: { effects: [
      { op: 'summon-token', token: 'token', count: 1, destination: 'source' },
    ] } }),
    opponent: minion(),
    token: minion({ token: true, manaCost: null }),
  };
  if (missing) {
    const card = cards[missing] as Record<string, unknown>;
    delete card.subtypes;
    if (legacy) card.undead = true;
  }
  return createGameManifest({
    authority: { mode: 'synthetic', revisionId: 'synthetic-anchor-test', contentHash: `sha256:${'1'.repeat(64)}` },
    seed: 1, firstSeat: 'north', cards: cards as Record<string, GameCardDefinition>,
    decks: {
      north: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['spell', 'ally', 'ally'] },
      south: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['opponent', 'opponent', 'opponent'] },
    },
  });
}

test('reachable minions and tokens on both sides need subtype lists, not legacy flags', () => {
  assert.doesNotThrow(() => manifest());
  for (const id of ['ally', 'opponent', 'token']) {
    for (const legacy of [false, true]) {
      assert.throws(() => manifest(id, legacy), new RegExp(`subtype.*${id}`));
    }
    assert.doesNotThrow(() => manifest(id, false, false));
  }
  assert.match(JSON.stringify(manifest()), /"orNear"/);
  assert.doesNotMatch(JSON.stringify(manifest(undefined, false, false)), /"orNear"/);
});
