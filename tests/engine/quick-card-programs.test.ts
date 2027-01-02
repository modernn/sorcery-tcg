import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const costs = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object) => validateCardDefinition({
  attack: 1, cardType: 'minion', defense: 1, ...costs, ...extra,
} as GameCardDefinition, 'fixture');
const magic = (...effects: object[]) => validateCardDefinition({
  cardType: 'magic', ...costs, effectProgram: { effects },
} as GameCardDefinition, 'fixture');
const disables = 'until-your-next-turn';
const aim = { op: 'choose-direction' };
const shot = { op: 'projectile', amount: 1, range: 2 };
const grid = {
  op: 'damage-grid', anchor: 'shot-origin', squares: [{ amount: 1, forward: 1, side: 0 }],
};
const arrival = { selection: { kind: 'location', relation: 'adjacent' }, effects: [
  { op: 'damage', amount: 1, recipients: { query: { area: 'location', kind: 'minion' } }, disables },
] };
const atImpact = {
  op: 'disable', duration: disables,
  recipients: { query: { area: 'impact', relation: 'adjacent', kind: 'minion' } },
};

test('damage may disable, a shot may be short and a grid may strike whole sites', () => {
  assert.doesNotThrow(() => minion({ genesisProgram: arrival }));
  assert.doesNotThrow(() => magic(aim, shot, aim, shot));
  assert.doesNotThrow(() => magic(aim, { op: 'projectile', amount: 3 }, atImpact));
  assert.doesNotThrow(() => magic(aim, { ...grid, atSites: true, excludeCaster: true }));
  assert.doesNotThrow(() => magic(aim, { ...grid, disables }));
});

test('unsettled shots and grids are refused', () => {
  for (const range of [0, 256, 1.5, null, '2']) {
    assert.throws(() => magic(aim, { ...shot, range }), RangeError, String(range));
  }
  assert.throws(() => magic(aim, atImpact), RangeError);
  assert.throws(() => magic(aim, { ...shot, piercing: true }, atImpact), RangeError);
  for (const change of [{ disables: 'this-turn' }, { disables: null }, { atSites: 1 },
    { excludeCaster: null }]) {
    assert.throws(() => magic(aim, { ...grid, ...change }), RangeError, JSON.stringify(change));
  }
  assert.throws(() => minion({ genesisProgram: {
    effects: [aim, { ...grid, excludeCaster: true }],
  } }), RangeError);
  assert.throws(() => minion({ deathriteProgram: {
    effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'source' } }, disables }],
  } }), RangeError);
});

test('longer range needs Ranged', () => {
  assert.doesNotThrow(() => minion({ ranged: true, rangedSteps: 3 }));
  for (const extra of [{ rangedSteps: 3 }, { ranged: true, rangedSteps: 1 },
    { ranged: true, rangedSteps: 6 }]) assert.throws(() => minion(extra), RangeError);
});

test('breaking Stealth and once per game belong to minions', () => {
  const program = { effects: [{
    op: 'destroy-cards', recipients: { query: { area: 'near-source', kind: 'artifact-or-disabled-minion' } },
  }] };
  assert.doesNotThrow(() => minion({
    stealth: true, activatedProgram: { cost: [{ cost: 'break-stealth' }], program },
  }));
  assert.doesNotThrow(() => minion({
    activatedProgram: { cost: [], limit: 'once-per-game', program: { effects: [aim, shot] } },
  }));
});
