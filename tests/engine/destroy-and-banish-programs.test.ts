import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object): unknown => ({ ...spell, attack: 1, cardType: 'minion', defense: 1, ...extra });
const site = (extra: object): unknown => ({ cardType: 'site', elements: ['earth'], ...extra });
const magic = (effects: unknown): unknown => ({ ...spell, cardType: 'magic', effectProgram: { effects } });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const special = (what: string) => ({ op: 'special', what });
const pick = (from: string, cards: object, extra: object = {}) => ({ cards, from, op: 'choose-card', ...extra });
const banish = { op: 'move-card', to: 'banished' };

test('destroying, banishing and losing cards as one card each', () => {
  for (const what of ['destroy-everything', 'destroy-noble', 'destroy-below']) check(magic([special(what)]));
  for (const what of ['steal-random-spell', 'destroy-random-artifact']) {
    check(minion({ genesisProgram: { effects: [special(what)] } }));
  }
  check(minion({ deathriteProgram: { effects: [special('opponent-discards-random')] } }));
  check(minion({ atEndOfControllerTurnProgram: { effects: [special('near-avatars-discard-random')] } }));
  check(minion({ atEndOfControllerTurnProgram: { effects: [
    { area: 'adjacent-without-avatar', op: 'choose-site' }, { op: 'may', then: 1 }, special('banish-site')] } }));
  check(site({ genesisProgram: { effects: [{ op: 'may', then: 1 }, special('destroy-arms-near')] } }));
  check(site({ staticProgram: { effects: [special('kill-below-near')] } }));
  check(site({ ordinary: true, rarity: 'ordinary' }));
  check(site({ genesisProgram: { effects: [pick('any-cemetery', {}, { optional: true }), banish,
    pick('same-cemetery', {}, { optional: true }), banish] } }));
  check(minion({ genesisProgram: { effects: [pick('own-dead-this-turn', { kind: 'minion' }, { optional: true }),
    { op: 'move-card', to: 'hand' }] } }));
  check(magic([pick('own-cemetery', { rarity: 'unique' }, { optional: true }), special('shuffle-in-card'), { op: 'draw-card' }]));
  check(site({ genesisProgram: { effects: [
    pick('own-cemetery', { kind: 'minion' }, { byOpponent: true, optional: true }), special('hold-card'),
    pick('own-cemetery', { kind: 'minion' }, { optional: true }), special('raise-both')] } }));
  check(magic(['minion', 'artifact', 'aura'].flatMap((kind) => [
    pick('own-realm', { kind }, { optional: true }), special('sacrifice-card-or-skip'),
    pick('own-realm', { kind }, { byOpponent: true }), special('sacrifice-card')])));
});

test('what is out of place is refused', () => {
  for (const card of [
    magic([special('steal-random-spell')]), magic([special('shuffle-in-card')]),
    magic([pick('same-cemetery', {}), banish]), magic([pick('own-realm', {}), banish]),
    minion({ staticProgram: { effects: [special('kill-below-near')] } }),
    minion({ atEndOfControllerTurnProgram: { effects: [special('banish-site')] } }),
    site({ rarity: 'ordinary' }),
  ]) {
    assert.throws(() => check(card), RangeError, JSON.stringify(card));
  }
});
