import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const ability = {
  who: 'self', place: 'corner', limit: 'first-per-place',
  program: { effects: [{ op: 'may', then: 1 }, { op: 'draw-card' }] },
};
const validate = (value: unknown) => validateCardDefinition({
  attack: 1, cardType: 'minion', defense: 1, manaCost: 0,
  thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, atEntersPlaceProgram: value,
} as GameCardDefinition, 'fixture');

test('a minion may draw when it enters a corner', () => {
  assert.doesNotThrow(() => validate(ability));
});

test('other entry abilities are refused', () => {
  assert.throws(() => validate(null), RangeError);
  for (const change of [
    { who: 'minion' }, { who: undefined }, { place: 'affected-water-site' }, { limit: 'every-time' },
    { once: true }, { program: undefined }, { program: { effects: [] } },
    { program: { effects: [{ op: 'heal', amount: 1 }] } },
    { program: { effects: Array(65).fill({ op: 'draw-card' }) } },
    ...[{ count: 0 }, { count: 33 }, { count: 1.5 }, { count: undefined }, { zone: 'x' }].map((change) => (
      { program: { effects: [{ op: 'draw', zone: 'atlas', count: 1, ...change }] } })),
  ]) assert.throws(() => validate({ ...ability, ...change }), RangeError, JSON.stringify(change));
});

test('an Aura may only submerge what enters its water sites and return to hand', () => {
  const curse = {
    who: 'minion', place: 'affected-water-site', limit: 'every-time',
    program: { effects: [{ op: 'submerge', recipients: 'entered' }, { op: 'return-source-to-hand' }] },
  };
  const aura = (value: unknown, extra = {}) => validateCardDefinition({
    cardType: 'aura', manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    atEntersPlaceProgram: value, ...extra,
  } as GameCardDefinition, 'fixture');
  assert.doesNotThrow(() => aura(curse));
  assert.throws(() => validate(curse), RangeError);
  assert.throws(() => aura(ability), RangeError);
  assert.throws(() => aura(curse, { affectedSitesAreFlooded: true }), RangeError);
  for (const change of [
    { who: 'self' }, { place: 'corner' }, { limit: 'first-per-place' }, { once: true },
    { program: { effects: [curse.program.effects[0]] } },
    { program: { effects: [...curse.program.effects].reverse() } },
    { program: { ...curse.program, optionalSelection: false } },
  ]) assert.throws(() => aura({ ...curse, ...change }), RangeError, JSON.stringify(change));
});
