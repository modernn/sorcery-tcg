import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const minion = (extra: object) => validateCardDefinition({ attack: 1, cardType: 'minion', defense: 1,
  manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...extra } as GameCardDefinition, 'fixture');
const site = (extra: object) =>
  validateCardDefinition({ cardType: 'site', elements: ['fire'], ...extra } as GameCardDefinition, 'fixture');
const suppress = (extra: object = {}) =>
  ({ op: 'suppress-sites', sites: 'near-source', how: 'silenced', duration: 'until-your-next-turn', ...extra });
const arrival = (effects: object[], extra: object = {}) => ({ genesisProgram: { effects, ...extra } });
const atSite = { selection: { kind: 'site', relation: 'nearby' } };

test('a minion may suppress sites and hold what it disabled', () => {
  for (const extra of [arrival([suppress()]), arrival([suppress({ sites: 'target', how: 'disabled' })], atSite),
    { atEndOfControllerTurnProgram: { effects: [suppress({ sites: 'source', duration: 'while-source-in-realm' })] } },
    arrival([{ op: 'disable', recipients: { query: { area: 'location', kind: 'minion' } },
      duration: 'while-source-in-realm' }])]) {
    assert.doesNotThrow(() => minion(extra), JSON.stringify(extra));
  }
  for (const extra of [arrival([suppress({ sites: 'realm' })]), arrival([suppress({ how: 'sunk' })]),
    arrival([suppress({ duration: 'this-turn' })]), arrival([suppress({ sites: 'target' })]),
    arrival([suppress()], atSite), arrival([suppress({ sites: 'target' }), { op: 'draw-or-play-site' }], atSite), { deathriteProgram: { effects: [suppress()] } }]) {
    assert.throws(() => minion(extra), RangeError, JSON.stringify(extra));
  }
});

test('raised damage belongs to a site, and a drawn or played site comes last', () => {
  const raise = (amount: number) => arrival([{ op: 'raise-damage-nearby', amount }]);
  const choose = { op: 'draw-or-play-site' };
  assert.doesNotThrow(() => site(raise(1)));
  assert.throws(() => site(raise(0)), RangeError);
  assert.throws(() => minion(raise(1)), RangeError);
  assert.doesNotThrow(() => minion(arrival([choose])));
  assert.throws(() => minion(arrival([choose, choose])), RangeError);
  assert.throws(() => site(arrival([choose])), RangeError);
});

test('the damage left behind is a whole number of 1 or more', () => {
  assert.doesNotThrow(() => minion({ atLeavesSiteDamageEachUnitThere: 1 }));
  for (const amount of [0, 1.5, 101]) {
    assert.throws(() => minion({ atLeavesSiteDamageEachUnitThere: amount }), RangeError);
  }
});
