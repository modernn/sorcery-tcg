import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = (extra: object): unknown => ({ ...spell, attack: 1, cardType: 'minion', defense: 1, ...extra });
const site = (extra: object): unknown => ({ cardType: 'site', elements: ['earth'], ...extra });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const ban = (what: string) => ({ staticProgram: { effects: [{ op: 'special', what }] } });

const ofMinions = ['fix-own-site', 'spare-near-sites', 'stop-enemy-projectiles', 'bar-allies', 'keep-near-allies-dry',
  'hold-near-allies', 'unchangeable', 'shun-ordinary', 'cast-all-but-fire', 'cast-all-but-ordinary'];
const ofSites = ['undefended-first-attack', 'stop-projectiles', 'bar-summons-ahead', 'bar-void-exit'];

test('each ban belongs to one kind of card', () => {
  for (const what of ofMinions) {
    check(minion(ban(what)));
    assert.throws(() => check(site(ban(what))), RangeError);
  }
  for (const what of ofSites) {
    check(site(ban(what)));
    assert.throws(() => check(minion(ban(what))), RangeError);
  }
  check({ ...spell, cardType: 'aura', ...ban('trap-avatars') });
  assert.throws(() => check(minion(ban('trap-avatars'))), RangeError);
});

test('a Genesis may reach every level of a site', () => {
  const sting = (area: string, relation: string) => ({ op: 'damage', amount: 1,
    recipients: { query: { area, relation, kind: 'minion' } } });
  const selection = { kind: 'site', relation: 'nearby' };
  check(minion({ genesisProgram: { effects: [sting('source', 'adjacent-sites')] } }));
  check(site({ genesisProgram: { selection, effects: [sting('location', 'source-site')] } }));
  assert.throws(() => check(site({ genesisProgram: { selection, effects: [sting('location', 'nearby')] } })), RangeError);
  assert.throws(() => check(minion({ atEndOfControllerTurnProgram: { effects: [sting('source', 'adjacent-sites')] } })), RangeError);
});
