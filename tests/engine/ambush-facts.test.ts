import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const ambush = { who: 'enemy', place: 'own-site-nearby', limit: 'every-time',
  program: { effects: [{ op: 'may', then: 1 }, { op: 'emerge' }] } };
const card = (ability: object, more: object = {}) => () => validateCardDefinition({ cardType: 'minion', manaCost: 0, attack: 1,
  defense: 1, thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, burrowing: true, atEntersPlaceProgram: ability, ...more,
} as unknown as GameCardDefinition, 'fixture');

test('a burrowed minion may come up under an enemy, and nothing else', () => {
  assert.doesNotThrow(card(ambush));
  for (const wrong of [card(ambush, { burrowing: false }), card({ ...ambush, limit: 'first-per-place' }),
    card({ ...ambush, who: 'self' }), card({ ...ambush, program: { effects: [{ op: 'emerge' }] } }),
    card(ambush, { occupiesSquareArea: 2 })]) assert.throws(wrong, RangeError);
});
