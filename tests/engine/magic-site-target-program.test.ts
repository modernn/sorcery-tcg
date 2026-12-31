import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const effects = [{ op: 'damage', amount: 1, recipients: { query: { area: 'location', kind: 'minion' } } }];
const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');
const magic = (selection: object) => ({ ...base, cardType: 'magic', effectProgram: { selection, effects } });
const water = { kind: 'site', relation: 'anywhere', terrain: 'water' };

test('Magic may target a site, or only a water site', () => {
  for (const selection of [water, { ...water, terrain: null }, { kind: 'site', relation: 'nearby' }]) {
    assert.doesNotThrow(() => validate(magic(selection)));
  }
});

test('unknown terrain and terrain elsewhere are refused', () => {
  for (const selection of [
    { ...water, terrain: 'land' },
    { ...water, terrain: ['water'] },
    { ...water, wet: true },
    { ...water, kind: 'location' },
    { ...water, kind: 'unit' },
  ]) assert.throws(() => validate(magic(selection)), /selection/);
  const program = { selection: water, effects };
  for (const field of ['genesisProgram', 'deathriteProgram', 'atEndOfControllerTurnProgram']) {
    assert.throws(() => validate({ ...base, attack: 1, cardType: 'minion', defense: 1, [field]: program }));
  }
  assert.throws(
    () => validate({ cardType: 'site', elements: ['fire'], genesisProgram: program }),
    /terrain/,
  );
});
