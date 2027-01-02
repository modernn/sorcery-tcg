import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const costs = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const check = (card: object) => validateCardDefinition(card as GameCardDefinition, 'fixture');
const minion = (extra: object) => check({ attack: 1, cardType: 'minion', defense: 1, ...costs, ...extra });
const unharmed = (extra: object) => ({ staticProgram: {
  condition: 'source-attacking', effects: [{ op: 'prevent-damage', recipients: 'self', ...extra }],
} });

test('joined edges, a wound that untaps and an unharmed attacker are minion facts', () => {
  for (const extra of [{ connectsSides: true, connectsTopBottom: true },
    { projectilesConnectTopBottom: true }, { untapsAtFirstDamageEachTurn: true }, unharmed({})]) {
    assert.doesNotThrow(() => minion(extra), JSON.stringify(extra));
  }
  for (const extra of [{ connectsSides: 1 }, { connectsSides: true, occupiesSquareArea: 2 },
    { projectilesConnectTopBottom: false }, unharmed({ limit: 'first-each-turn' }),
    { untapsAtFirstDamageEachTurn: true, ...unharmed({}) }]) {
    assert.throws(() => minion(extra), RangeError, JSON.stringify(extra));
  }
});

test('a site evens two different elements and an Aura may disable what stands atop', () => {
  const site = (evensAffinity: unknown) => check({ cardType: 'site', elements: [], evensAffinity });
  assert.doesNotThrow(() => site(['earth', 'fire']));
  for (const pair of [['earth'], ['earth', 'earth'], ['earth', 'void'], 'earth']) {
    assert.throws(() => site(pair), RangeError, JSON.stringify(pair));
  }
  const aura = (extra: object) => check({ cardType: 'aura', ...costs, ...extra });
  assert.doesNotThrow(() => aura({ disableMinionsAndArtifactsAtopAffectedSites: true }));
  assert.throws(() => aura({ disableMinionsAndArtifactsAtopAffectedSites: true, affectedSitesAreFlooded: true }), RangeError);
});
