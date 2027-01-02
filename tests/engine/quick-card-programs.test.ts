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

const ability = (program: object, extra = {}) => minion({
  activatedProgram: { limit: 'once-per-turn', program, ...extra },
});
const closer = { op: 'step', recipients: 'target', within: 'closer-to-source', layer: 'same' };
const ashore = { op: 'step', recipients: 'source', within: 'adjacent-water-site', layer: 'any' };
const gather = {
  op: 'step', within: 'onto-target', layer: 'same',
  recipients: { query: { area: 'location', relation: 'adjacent', kind: 'minion' } },
};
const draw = { op: 'draw-card' };
const enemy = { kind: 'unit', unitKind: null, relation: 'nearby', controller: 'enemy' };
const atWater = (effect: object) => validateCardDefinition({
  cardType: 'magic', ...costs,
  effectProgram: { selection: { kind: 'site', relation: 'anywhere', terrain: 'water' }, effects: [effect] },
} as unknown as GameCardDefinition, 'fixture');

test('each step belongs to its own kind of ability', () => {
  assert.doesNotThrow(() => ability({ selection: enemy, effects: [closer, { op: 'tap', recipients: 'target' }] }));
  assert.doesNotThrow(() => ability({ effects: [ashore] }));
  assert.doesNotThrow(() => atWater(gather));
  for (const effects of [[closer], [{ ...ashore, layer: 'same' }], [ashore, draw], [gather]]) {
    assert.throws(() => ability({ effects }), RangeError, JSON.stringify(effects));
  }
  assert.throws(() => ability({
    selection: { ...enemy, controller: 'nobody' }, effects: [closer],
  }), RangeError);
  assert.throws(() => atWater({ ...gather, layer: 'any' }), RangeError);
  assert.throws(() => minion({ genesisProgram: { effects: [ashore] } }), RangeError);
});

test('limits on casting, targeting and paying are checked', () => {
  assert.doesNotThrow(() => minion({ mustBeCastAwayFromAllies: true, cannotBeTargetedByMagic: true }));
  assert.throws(() => minion({ mustBeCastAwayFromAllies: true, submerge: true }), RangeError);
  assert.throws(() => minion({ cannotBeTargetedByMagic: 1 }), RangeError);
  const cost = [{ cost: 'banish-one-dead', kind: 'minion' }];
  assert.doesNotThrow(() => ability({ effects: [draw] }, { cost }));
  assert.throws(() => ability({ effects: [draw] }, { cost: [{ cost: 'banish-one-dead' }] }), RangeError);
  const named = (alsoCastBy: unknown) => validateCardDefinition({
    cardType: 'magic', ...costs, alsoCastBy, effectProgram: { effects: [draw] },
  } as GameCardDefinition, 'fixture');
  assert.doesNotThrow(() => named(['Beast', 'Spirit']));
  for (const names of [[], ['Spirit', 'Beast'], 'Beast', [''], null]) {
    assert.throws(() => named(names), RangeError, JSON.stringify(names));
  }
});
