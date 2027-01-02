import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const ally = { op: 'choose-unit', relation: 'anywhere', alliedOnly: true };
const trail = { op: 'fire-trail', recipients: 'chosen', amount: 2 };
const magic = (...effects: object[]) => () => validateCardDefinition({ cardType: 'magic', manaCost: 0,
  thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, effectProgram: { effects } } as unknown as GameCardDefinition, 'fixture');

test('a fire trail needs a chosen unit and an amount', () => {
  assert.doesNotThrow(magic(ally, trail));
  for (const card of [magic(trail), magic(ally, { ...trail, amount: 0 }), magic(ally, { ...trail, recipients: 'source' }),
    magic(ally, { ...trail, duration: 'this-turn' })]) assert.throws(card, RangeError);
});
