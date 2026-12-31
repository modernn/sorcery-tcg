import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');
const step = { op: 'step', recipients: 'target', within: 'body-of-water', layer: 'same' };
const selection = { kind: 'unit', relation: 'source-body-of-water' };
const site = (program: object) => ({ cardType: 'site', elements: ['water'], genesisProgram: program });

test('a site may give a unit in its water one step', () => {
  assert.doesNotThrow(() => validate(site({ selection, effects: [step] })));
  assert.doesNotThrow(() => validate(site({ selection, effects: [{ ...step, layer: 'any' }] })));
});

test('other steps are refused', () => {
  for (const change of [
    { layer: 'other' }, { layer: undefined }, { within: 'realm' }, { recipients: 'chosen' }, { may: true },
  ]) {
    assert.throws(
      () => validate(site({ selection, effects: [{ ...step, ...change }] })), RangeError, JSON.stringify(change),
    );
  }
  assert.throws(() => validate(site({ selection, effects: [step, step] })), RangeError);
  assert.throws(() => validate(site({ optionalSelection: true, selection, effects: [step] })), RangeError);
  assert.throws(() => validate(site({ selection: { ...selection, relation: 'anywhere' }, effects: [step] })),
    /body of water/);
  const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
  assert.throws(() => validate({ ...base, cardType: 'magic', effectProgram: { selection, effects: [step] } }),
    /site Genesis/);
  assert.throws(() => validate({
    ...base, attack: 1, cardType: 'minion', defense: 1, genesisProgram: { selection, effects: [step] },
  }), /site Genesis/);
});
