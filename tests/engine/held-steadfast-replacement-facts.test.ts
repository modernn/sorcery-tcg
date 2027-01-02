import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const costs = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object) => validateCardDefinition(
  { attack: 1, cardType: 'minion', defense: 1, ...costs, ...extra } as GameCardDefinition, 'fixture');
const magic = (effect: object) => validateCardDefinition(
  { cardType: 'magic', ...costs, effectProgram: { effects: [effect] } } as GameCardDefinition, 'fixture');

test('an artifact minion must hold its place', () => {
  assert.doesNotThrow(() => minion({ alsoArtifact: true, cannotBeDisabled: true, cannotBeForciblyMoved: true }));
  for (const extra of [{ alsoArtifact: false }, { cannotBeDisabled: false }, { cannotBeForciblyMoved: 1 }]) {
    assert.throws(() => minion(extra), RangeError, JSON.stringify(extra));
  }
});

test('a held spell is for a Genesis and a replaced column for a Magic', () => {
  const held = { op: 'draw-held-spell' };
  const column = { op: 'replace-sites', sites: 'column-forward' };
  assert.doesNotThrow(() => minion({ genesisProgram: { effects: [held] } }));
  assert.doesNotThrow(() => magic(column));
  assert.throws(() => magic(held), RangeError);
  assert.throws(() => minion({ genesisProgram: { effects: [column] } }), RangeError);
  assert.throws(() => magic({ ...column, sites: 'row' }), RangeError);
});

test('only a grid from the shot may be one-sided', () => {
  const grid = (extra: object) => minion({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
    { op: 'choose-direction' },
    { op: 'damage-grid', anchor: 'shot-origin', squares: [{ amount: 1, forward: 0, side: -1 }], ...extra },
  ] } } });
  assert.doesNotThrow(() => grid({ oneSided: true }));
  for (const extra of [{}, { oneSided: false }, { oneSided: true, anchor: 'impact' }]) {
    assert.throws(() => grid(extra), RangeError, JSON.stringify(extra));
  }
});
