import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object): unknown => ({ ...spell, attack: 1, cardType: 'minion', defense: 1, ...extra });
const magic = (...effects: object[]): unknown => ({ ...spell, cardType: 'magic', effectProgram: { effects } });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const refused = (card: unknown): void => assert.throws(() => check(card), RangeError);
const special = (what: string) => ({ op: 'special', what });
const pick = (extra: object) => ({ op: 'choose-unit', relation: 'nearby', kind: 'minion', ...extra });

test('a choice may say that it targets', () => {
  check(magic(pick({ targets: true }), { op: 'damage', recipients: 'chosen', amount: 1 }));
  refused(magic(pick({ targets: false }), { op: 'damage', recipients: 'chosen', amount: 1 }));
});

test('a token takes the place of a target or of the minion just chosen', () => {
  const token = { op: 'summon-token', token: 'page', count: 1, destination: 'instead-of-target' };
  check(magic(pick({}), token));
  refused(magic(token));
  refused(magic({ op: 'choose-unit', relation: 'nearby' }, token));
});

test('an artifact minion need not be fixed in place', () => {
  check(minion({ alsoArtifact: true }));
});

test('a sacrifice alone pays for an ability', () => {
  check(minion({ activatedProgram: { program: { effects: [pick({}), { op: 'untap', recipients: 'chosen' }, special('sacrifice-self')] } } }));
  refused(minion({ activatedProgram: { program: { effects: [pick({}), { op: 'untap', recipients: 'chosen' }] } } }));
});

test('a dying minion can strike one it chooses, and look for its like', () => {
  check(minion({ deathriteProgram: { effects: [pick({ only: 'enemy', targets: true }), { op: 'strike', striker: 'source', recipients: 'chosen' }] } }));
  const found = { op: 'choose-card', from: 'looked', cards: { card: 'pig', kind: 'minion' } };
  const looks = (first: string) => minion({
    deathriteProgram: { effects: [special(first), found, { op: 'bring-in-card', at: 'source' }, special('looked-to-bottom-shuffled')] },
  });
  check(looks('look-next-five'));
  refused(looks('look-top-seven'));
});

test('each one-card rule has its own kind of card', () => {
  const rule = (what: string) => ({ staticProgram: { effects: [special(what)] } });
  const artifact = { ...spell, cardType: 'artifact', elements: ['earth'], subtypes: ['Armor'] };
  for (const what of ['lethal-to-evil', 'allies-break-sites', 'gaze-beside', 'enduring']) {
    check(minion(rule(what)));
    refused({ ...artifact, ...rule(what) });
  }
  for (const what of ['dies-for-bearer', 'barricade']) {
    check({ ...artifact, ...rule(what) });
    refused(minion(rule(what)));
  }
  check({ cardType: 'site', elements: ['air'], ...rule('evil-costs-life') });
});

test('casting, killing, fighting and coming up set abilities off', () => {
  const when = (moment: string, ...effects: object[]) => ({ whenProgram: { when: { [moment]: {} }, program: { effects } } });
  const artifact = { ...spell, cardType: 'artifact', elements: ['earth'], subtypes: ['Relic'] };
  const ring = when('caster-casts', pick({ targets: true, optional: true }), special('done-unless-chosen'),
    { op: 'damage', recipients: 'chosen', amount: 1 }, { op: 'heal', who: 'controller', amount: 1 });
  check({ ...artifact, ...ring });
  check(minion(when('comes-up', { op: 'choose-site', area: 'desert-near-source' }, { op: 'may', then: 1 }, special('set-off-genesis'))));
  refused(minion(when('comes-up', special('set-off-genesis'))));
  check(minion(when('first-fight', special('untap-source'))));
  refused({ ...artifact, ...when('first-fight', special('untap-source')) });
  check(minion(when('kills-in-attack', { op: 'may', then: 1 }, { op: 'draw', zone: 'spellbook', count: 1 })));
  check(magic(special('double-next-strike')));
});
