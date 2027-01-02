import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object): unknown => ({ ...spell, attack: 1, cardType: 'minion', defense: 1, ...extra });
const site = (...effects: object[]): unknown => ({ cardType: 'site', elements: ['earth'], genesisProgram: { effects } });
const magic = (...effects: object[]): unknown => ({ ...spell, cardType: 'magic', effectProgram: { effects } });
const genesis = (...effects: object[]): unknown => minion({ genesisProgram: { effects } });
const turnEnd = (...effects: object[]): unknown => minion({ atEndOfControllerTurnProgram: { effects } });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const refused = (card: unknown): void => assert.throws(() => check(card), RangeError);
const special = (what: string) => ({ op: 'special', what });
const may = (then: number) => ({ op: 'may', then });
const choose = (from: string, cards: object, extra: object = {}) => ({ op: 'choose-card', from, cards, ...extra });

test('a program can end early to offer an alternative', () => {
  const gives = (element: string) => ({ op: 'provide-affinity', elements: [element] });
  check(site(may(2), gives('fire'), special('done'), gives('air')));
  check(genesis(choose('own-realm', { kind: 'minion' }, { optional: true }), special('sacrifice-card-then-done'),
    { op: 'heal', who: 'controller', amount: 1 }));
  check(genesis(may(2), { op: 'grant', recipients: 'source', modifier: 'spellcaster', amount: 1, duration: 'this-turn' },
    special('done'), { op: 'choose-direction' }, { op: 'projectile', amount: 1 }));
  refused(genesis(special('done-if-chosen')));
  refused(magic(special('done')));
});

test('draws and losses can be counted on the board', () => {
  for (const what of ['draw-per-unique-ally', 'draw-per-rarity', 'draw-per-undead-or-instrument', 'fill-life',
    'halve-most-life']) {
    check(magic(special(what)));
    refused(genesis(special(what)));
  }
  for (const what of ['draw-per-void-minion', 'lose-per-evil']) check(genesis(special(what)));
  check(minion({ atStartOfControllerTurnProgram: { effects: [special('each-draws-per-faerie')] } }));
});

test('searches and looks name where they look', () => {
  const beast = { kind: 'minion', airborne: true, maxCost: 2, subtypes: ['Beast'] };
  check(genesis(may(3), choose('hand-or-spellbook', beast), { op: 'bring-in-card', at: 'source' }, special('shuffle-spellbook')));
  refused(genesis(choose('hand-or-spellbook', { ...beast, kind: 'artifact' })));
  refused(genesis(choose('hand-or-spellbook', { ...beast, maxCost: -1 })));
  const evil = choose('looked', { kind: 'minion', evil: true }, { optional: true });
  check(magic(special('look-top-seven'), evil, special('take-looked'), special('looked-to-bottom')));
  refused(magic(evil, special('take-looked')));
  check(turnEnd(special('reveal-top-spell'), { op: 'bring-in-card', at: 'source' }));
  refused(turnEnd({ op: 'bring-in-card', at: 'source' }));
  check(turnEnd(special('done-unless-three-dead'), may(2), choose('own-cemetery', { kind: 'minion' }),
    { op: 'move-card', to: 'banished' }));
  check(site(special('reveal-opponent-hand')));
  const tool = { kind: 'artifact' };
  check(site(choose('hand', tool, { optional: true }), special('hold-card'), choose('collection-like-held', tool),
    special('trade-held-card')));
  refused(site(choose('collection-like-held', tool), special('trade-held-card')));
});

test('fights, transformations and paid marks name what they need', () => {
  const unit = (only: string) => ({ op: 'choose-unit', relation: 'nearby', only });
  check(genesis(unit('enemy'), special('hold-unit'), unit('enemy-beside-held'), special('fight-held')));
  refused(genesis(unit('enemy'), special('fight-held')));
  const selection = { kind: 'unit', unitKind: 'minion', relation: 'anywhere', subtype: 'Mortal' };
  const swap = { op: 'summon-token', token: 'foot', count: 1, destination: 'instead-of-target' };
  check({ ...spell, cardType: 'magic', effectProgram: { selection, effects: [swap] } });
  refused(magic(swap));
  const ally = { op: 'choose-unit', relation: 'anywhere', alliedOnly: true };
  const holy = choose('collection', { kind: 'site', card: 'holy' }, { optional: true });
  check(magic(ally, special('ward-chosen-site'), holy, special('transform-chosen-site')));
  refused(magic(holy, special('transform-chosen-site')));
  check(site(may(2), special('pay-one'), { op: 'conjure-token', token: 'lance', count: 1, destination: 'source' }));
  refused(site(special('pay-one')));
  check(site({ ...ally, relation: 'nearby', kind: 'minion', optional: true }, may(3), special('pay-one'),
    { op: 'tap', recipients: 'chosen' }, { op: 'give-ward', recipients: 'chosen' }));
});

test('deals on spells have one kind of source each', () => {
  check(magic(special('life-pays-next-spell')));
  refused(genesis(special('life-pays-next-spell')));
  const cost = [{ cost: 'tap' }];
  check(minion({ activatedProgram: { cost, program: { effects: [special('host-next-dragon')] } } }));
  const staticProgram = { effects: [special('first-knight-cheaper')] };
  check({ cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false, staticProgram });
  refused(minion({ staticProgram }));
});
