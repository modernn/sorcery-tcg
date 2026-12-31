import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');
const site = { kind: 'site', relation: 'anywhere' };
const pull = { op: 'pull', recipients: 'chosen', toward: 'target', through: 'region' };
const magic = (effect: object, selection: object | undefined = site) => ({
  ...base, cardType: 'magic',
  effectProgram: { selection, effects: [{ op: 'choose-unit', relation: 'anywhere' }, effect] },
});

test('Magic may pull a unit toward its target site', () => {
  assert.doesNotThrow(() => validate(magic(pull)));
});

test('other pulls are refused', () => {
  for (const change of [
    { toward: 'source' }, { toward: 'chosen' }, { toward: null }, { through: 'straight' },
    { through: undefined }, { recipients: 'source' }, { recipients: 'target' }, { far: true },
  ]) assert.throws(() => validate(magic({ ...pull, ...change })), RangeError, JSON.stringify(change));
  assert.throws(() => validate(magic(pull, { kind: 'location', relation: 'anywhere' })), /site selection/);
  const program = {
    effects: [{ ...pull, toward: 'source', recipients: { query: { area: 'source', kind: 'minion' } } }],
  };
  for (const field of ['genesisProgram', 'atStartOfControllerTurnProgram', 'deathriteProgram']) {
    assert.throws(() => validate({ ...base, attack: 1, cardType: 'minion', defense: 1, [field]: program }), /pull/);
  }
});
