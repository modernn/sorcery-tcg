import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object): unknown => ({ ...spell, attack: 1, cardType: 'minion', defense: 1, ...extra });
const artifact = (extra: object): unknown => ({ ...spell, cardType: 'artifact', elements: ['earth'], subtypes: ['Weapon'], ...extra });
const magic = (...effects: object[]): unknown => ({ ...spell, cardType: 'magic', effectProgram: { effects } });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const refused = (card: unknown): void => assert.throws(() => check(card), RangeError);
const special = (what: string) => ({ op: 'special', what });
const lent = (to: string, ...effects: object[]) => ({ lentProgram: { to, program: { effects } } });
const anyMinion = { kind: 'unit', unitKind: 'minion', relation: 'anywhere' };

test('a card can lend units near it an ability', () => {
  check(artifact({ lentProgram: { to: 'bearer', program: { selection: anyMinion, effects: [special('throw-lender')] } } }));
  check(artifact(lent('bearer', special('draw-shown-for-pain'))));
  check(artifact(lent('here', { op: 'choose-card', from: 'walls-and-monuments-beside', cards: {} }, special('destroy-chosen-card'))));
  check({ ...spell, cardType: 'aura', ...lent('minions-in-area', special('gain-one-mana')) });
  check(minion(lent('others-at-site', special('roll-for-spells'))));
  check({
    cardType: 'site', elements: ['air'],
    lentProgram: { to: 'allies-at-site', subtype: 'Faerie', program: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 1 }] } },
  });
});

test('each kind of card lends its own way, and only what is worked out', () => {
  refused(minion(lent('bearer', special('gain-one-mana'))));
  refused(artifact(lent('others-at-site', special('gain-one-mana'))));
  refused(artifact(lent('bearer', special('roll-for-spells'))));
  refused(artifact(lent('bearer', { op: 'push', recipients: 'chosen' })));
  refused(artifact(lent('bearer', special('throw-lender'))));
  refused(artifact(lent('here', { op: 'choose-card', from: 'walls-and-monuments-beside', cards: {} })));
});

test('lines, hauls, repeated pushes and shared discards need what comes before', () => {
  const activated = (...effects: object[]) => minion({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects } } });
  const hand = { op: 'choose-card', from: 'hand', cards: {} };
  const direction = { op: 'choose-direction' };
  check(activated(direction, special('shot-ahead'), { op: 'choose-unit', relation: 'anywhere', only: 'at-shot' },
    { op: 'damage', recipients: 'chosen', amount: 2 }));
  refused(activated(special('shot-ahead')));
  check(activated(direction, { op: 'projectile' }, special('haul-hit')));
  refused(activated(direction, { op: 'projectile' }));
  check(activated({ op: 'choose-card', from: 'any-realm', cards: { kind: 'artifact', subtypes: ['Document'] } },
    special('banish-chosen-artifact')));
  check(magic(special('sacrifice-all-for-power')));
  check(magic(hand, special('hold-card'), { ...hand, byOpponent: true }, special('discard-both')));
  refused(magic(hand, special('discard-both')));
  const push = [{ op: 'choose-unit', relation: 'here', only: 'enemy', optional: true }, { op: 'push', recipients: 'chosen' }];
  check(minion({ atEndOfControllerTurnProgram: { effects: [...push, special('ask-again')] } }));
  refused(minion({ atEndOfControllerTurnProgram: { effects: [push[1], special('ask-again')] } }));
});
