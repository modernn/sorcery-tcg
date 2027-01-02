import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const check = (card: object) => () =>
  validateCardDefinition(card as GameCardDefinition, 'fixture');
const magic = (...effects: object[]) =>
  check({ cardType: 'magic', manaCost: 0, thresholds, effectProgram: { effects } });
const site = (...effects: object[]) => check({ cardType: 'site', elements: ['water'], isRiver: true,
  activatedProgram: { limit: 'once-per-turn', program: { effects } } });
const ally = { op: 'choose-unit', relation: 'anywhere', alliedOnly: true };
const slide = { op: 'slide', recipients: 'chosen' };
const strike = { op: 'strike-own-site', striker: 'chosen' };
const rest = { op: 'damage', recipients: { query: { area: 'others-near-chosen' } }, amount: 2 };
const drift = { op: 'choose-unit', relation: 'source-rivers', kind: 'minion', optional: true };
const push = { op: 'push', recipients: 'chosen' };

test('a Magic may slide a unit or have it strike its own site', () => {
  assert.doesNotThrow(magic({ ...ally, orDisabledEnemy: true }, { op: 'choose-direction' }, slide));
  assert.doesNotThrow(magic(ally, strike, rest));
  for (const card of [magic(ally, slide), magic({ op: 'choose-direction' }, slide), magic(strike), magic(rest),
    magic({ ...ally, alliedOnly: false, orDisabledEnemy: true }, strike), magic(ally, push), site(ally, strike)]) {
    assert.throws(card, RangeError);
  }
});

test('a Magic may put the sites of an area in order and bury what stands there', () => {
  const order = { op: 'rearrange-area' };
  const bury = { op: 'burrow-area' };
  assert.doesNotThrow(magic(order, bury));
  for (const card of [magic(bury), magic(bury, order), site(order), magic({ ...order, size: 2 })]) {
    assert.throws(card, RangeError);
  }
});

test('a minion may have Charge while a site or a Bear is in its cemetery', () => {
  const bear = { cardType: 'minion', manaCost: 0, thresholds, attack: 1, defense: 1, isBear: true };
  const staticProgram = { condition: 'cemetery-has-site-or-bear',
    effects: [{ op: 'grant-keyword', recipients: 'self', keyword: 'charge' }] };
  assert.doesNotThrow(check({ ...bear, staticProgram }));
  assert.throws(check({ ...bear, isBear: false }), RangeError);
});

test('a River pushes a minion at the Rivers joined to it', () => {
  assert.doesNotThrow(site(drift, push));
  assert.throws(site(push), RangeError);
  assert.throws(magic(drift, strike), RangeError);
  assert.throws(check({ cardType: 'site', elements: ['water'], isRiver: false }), RangeError);
});
