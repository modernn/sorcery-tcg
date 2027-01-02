import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const check = (card: object) => () =>
  validateCardDefinition({ manaCost: 0, thresholds, ...card } as GameCardDefinition, 'fixture');
const magic = (...effects: object[]) => check({ cardType: 'magic', effectProgram: { effects } });
const minion = (...effects: object[]) =>
  check({ attack: 1, cardType: 'minion', defense: 1, genesisProgram: { effects } });
const aim = { op: 'choose-direction', sideways: true };
const wave = { op: 'damage-wave', amounts: [7, 5] };
const give = { op: 'sacrifice-site', site: 'source' };
const done = { op: 'if', condition: { 'site-sacrificed': true }, then: 1 };
const grid = { op: 'damage-grid', anchor: 'source', squares: [{ forward: 0, side: 0, amount: 1 }] };

test('a wave needs a direction and belongs to Magic', () => {
  assert.doesNotThrow(magic(aim, wave));
  for (const card of [magic(wave), magic(aim, { ...wave, amounts: [] }), magic(aim, { ...wave, amounts: [1, 0] }),
    magic(aim, { ...wave, amounts: [1, 1, 1, 1, 1, 1] }), magic({ ...aim, sideways: 1 }, wave), minion(aim, wave)]) {
    assert.throws(card, RangeError);
  }
});

test('a minion gives up its own site, and a grid may depend on that', () => {
  assert.doesNotThrow(minion(give, done, grid));
  assert.throws(minion(done, grid), RangeError);
  assert.throws(magic(give), RangeError);
  assert.throws(magic(grid), RangeError);
});
