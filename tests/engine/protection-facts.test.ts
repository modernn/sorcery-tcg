import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const buried = { cost: 'banish-self-from-cemetery' };
const ally = { op: 'choose-unit', relation: 'anywhere', kind: 'minion', alliedOnly: true };
const firm = { op: 'grant', recipients: 'chosen', modifier: 'cannot-be-disabled', amount: 1, duration: 'no-end' };
const safe = { ...firm, modifier: 'takes-no-damage', duration: 'until-your-next-turn' };
const minion = (effects: object[], cost: object[] = [{ cost: 'mana', amount: 1 }, buried], more = {}) => () =>
  validateCardDefinition({ cardType: 'minion', manaCost: 0, thresholds, attack: 1, defense: 1,
    activatedProgram: { cost, program: { effects }, ...more } } as unknown as GameCardDefinition, 'fixture');

test('a dead minion may choose a unit and protect it', () => {
  assert.doesNotThrow(minion([ally, { op: 'give-stealth', recipients: 'chosen' }, firm, safe]));
  for (const card of [minion([ally, { ...firm, duration: 'this-turn' }]), minion([ally, { ...safe, duration: 'no-end' }]),
    minion([{ ...ally, relation: 'nearby' }, firm]), minion([{ op: 'draw', zone: 'atlas', count: 1 }]),
    minion([ally, firm], [buried, { cost: 'tap' }]), minion([ally, firm], [buried], { limit: 'once-per-turn' })]) {
    assert.throws(card, RangeError);
  }
});
