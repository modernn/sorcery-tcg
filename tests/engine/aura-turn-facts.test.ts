import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const aura = (facts: object) => () => validateCardDefinition({
  cardType: 'aura', manaCost: 1, thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...facts,
} as GameCardDefinition, 'fixture');

test('an Aura may shelter sites or erupt, and not both', () => {
  const shelter = { shelterAffectedSitesUntilControllerTurn: true };
  assert.doesNotThrow(aura(shelter));
  assert.doesNotThrow(aura({ atStartOfControllerTurnErupt: [5, 3, 1] }));
  for (const facts of [{}, { ...shelter, atStartOfControllerTurnErupt: [5, 3, 1] }, { atStartOfControllerTurnErupt: [5, 3] },
    { atStartOfControllerTurnErupt: [5, 3, 0] }, { shelterAffectedSitesUntilControllerTurn: false }]) {
    assert.throws(aura(facts), RangeError);
  }
});
