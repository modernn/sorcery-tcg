import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const ring = (more: object = {}) => () => validateCardDefinition({ cardType: 'minion', manaCost: 7, attack: 10,
  defense: 10, thresholds: { air: 0, earth: 0, fire: 0, water: 3 }, occupiesOuterSquares: true, ...more,
} as unknown as GameCardDefinition, 'fixture');

test('a minion that covers the edge has nothing else', () => {
  assert.doesNotThrow(ring());
  assert.doesNotThrow(ring({ subtypes: ['Monster'], ranged: false }));
  for (const more of [{ occupiesOuterSquares: false }, { ward: true }, { occupiesSquareArea: 2 }, { movementBonus: 1 }]) {
    assert.throws(ring(more), RangeError);
  }
});
