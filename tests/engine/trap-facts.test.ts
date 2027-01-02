import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const site = (extra: object) =>
  validateCardDefinition({ cardType: 'site', elements: ['fire'], ...extra } as GameCardDefinition, 'fixture');
const reach = (relation: string) =>
  ({ op: 'damage', amount: 1, recipients: { query: { area: 'source', kind: 'minion', relation } } });
const trap = (program: object, extra: object = {}) =>
  ({ trap: true, activatedProgram: { limit: 'once-per-game', program, ...extra } });
const target = { kind: 'unit', unitKind: 'minion', relation: 'adjacent-sites', disabled: true, orImmobile: true };

test('a Trap springs once, for mana at most, and reaches both levels of a site', () => {
  for (const card of [trap({ effects: [reach('adjacent-sites')] }),
    trap({ effects: [reach('adjacent-sites')] }, { cost: [{ cost: 'mana', amount: 2 }] }),
    trap({ effects: [{ op: 'choose-unit', relation: 'source-site' }, { op: 'damage', amount: 3, recipients: 'chosen' }] }),
    trap({ selection: target, effects: [{ op: 'destroy', recipients: 'target' }] }),
    trap({ selection: { kind: 'location', relation: 'bordering-sites' },
      effects: [{ op: 'damage', amount: 3, recipients: { query: { area: 'location' } } }] })]) {
    assert.doesNotThrow(() => site(card), JSON.stringify(card));
  }
  const plain = trap({ effects: [reach('adjacent-sites')] });
  for (const card of [{ ...plain, trap: false }, { ...plain, isTower: true }, { ...plain, elements: ['fire', 'air'] },
    { ...plain, trap: undefined }, { trap: true },
    trap({ effects: [reach('adjacent-sites')] }, { limit: 'once-per-turn' }),
    trap({ effects: [reach('adjacent-sites')] }, { cost: [{ cost: 'sacrifice-self' }] }),
    trap({ effects: [{ op: 'draw', zone: 'spellbook', count: 1 }] }),
    trap({ selection: { ...target, disabled: undefined }, effects: [{ op: 'destroy', recipients: 'target' }] }),
    trap({ selection: { ...target, relation: 'bordering-sites' }, effects: [{ op: 'destroy', recipients: 'target' }] })]) {
    assert.throws(() => site(card), RangeError, JSON.stringify(card));
  }
  assert.throws(() => validateCardDefinition({ attack: 1, cardType: 'minion', defense: 1, manaCost: 0,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    genesisProgram: { effects: [reach('adjacent-sites')] } } as unknown as GameCardDefinition, 'fixture'), RangeError);
});
