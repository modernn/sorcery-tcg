import assert from 'node:assert/strict';
import test from 'node:test';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const plain = {
  attack: 1, cardType: 'minion', defense: 1, manaCost: 0,
  thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
} as const;

function input(minion: object, site: object = {}): GameManifestInput {
  const deck = {
    atlas: ['site', 'site', 'site'], avatar: 'avatar', spellbook: ['minion', 'minion', 'minion'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-continuous-pieces-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
      minion: { ...plain, ...minion } as GameCardDefinition,
      site: { cardType: 'site', elements: ['earth'], ...site } as GameCardDefinition,
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('a site may name the realm corners and nothing else in playProgram', () => {
  const playProgram = { allow: [{ at: 'realm-corner' }] };
  const { site } = createGameManifest(input({}, { playProgram })).cards;
  assert(site?.cardType === 'site');
  assert.deepEqual(site.playProgram, playProgram);
  assert.notEqual(site.playProgram, playProgram);
  for (const refused of [
    null, [], {}, { allow: [] }, { allow: [{ at: 'corner' }] }, { allow: [{ at: null }] },
    { allow: [{ at: 'realm-corner' }], '': 1 }, { allow: [{ at: 'realm-corner', '': 1 }] },
    { allow: [{ at: 'realm-corner', cost: 1 }] }, { allow: [{ at: 'realm-corner' }], condition: null },
    { allow: [{ at: 'realm-corner' }, { at: 'realm-corner' }] },
  ]) {
    assert.throws(() => createGameManifest(input({}, { playProgram: refused })), /playProgram/u);
  }
  assert.throws(() => createGameManifest(input({ playProgram })), /playProgram/u);
});

test('power may count the land joined to a source on one site', () => {
  const program = (per: unknown) => ({
    staticProgram: { effects: [{ amount: 1, op: 'mod-power', per, recipients: 'self' }] },
  });
  createGameManifest(input(program({ connectedLand: 'source' })));
  for (const refused of [{ connectedLand: 'realm' }, { connectedLand: 'source', count: 1 }]) {
    assert.throws(() => createGameManifest(input(program(refused))), /per must/u);
  }
  assert.throws(
    () => createGameManifest(input({ ...program({ connectedLand: 'source' }), occupiesSquareArea: 2 })), /one site/u);
});

test('power may count the body of water of a source on one site', () => {
  const program = (per: unknown) => ({
    staticProgram: { effects: [{ amount: 1, op: 'mod-power', per, recipients: 'self' }] },
  });
  createGameManifest(input(program({ bodyOfWater: 'source' })));
  for (const refused of [
    { bodyOfWater: 'realm' }, { bodyOfWater: { source: null } }, { bodyOfWater: 'source', count: 1 },
  ]) {
    assert.throws(() => createGameManifest(input(program(refused))), /per must/u);
  }
  assert.throws(
    () => createGameManifest(input({ ...program({ bodyOfWater: 'source' }), occupiesSquareArea: 2 })),
    /one site/u,
  );
  const { staticProgram } = program({ bodyOfWater: 'source' });
  assert.throws(() => createGameManifest(input({ staticProgram: { ...staticProgram, '': 1 } })), /staticProgram/u);
  createGameManifest(input({ staticProgram, siteProvidesNoThreshold: true }));
  for (const bound of ['landbound', 'waterbound', 'disabledUnlessAdjacentAlliedSpellcaster']) {
    assert.throws(
      () => createGameManifest(input({ siteProvidesNoThreshold: true, [bound]: true })),
      /siteProvidesNoThreshold needs/u,
    );
  }
});

test('continuous control loads only where arrival order settles it', () => {
  const recipients = { area: { realm: {} }, kind: 'minion', subtype: 'Mortal' };
  const effect = { op: 'gain-control', recipients };
  const king = (effects: readonly object[], extra: object = {}) =>
    input({ staticProgram: { effects, ...extra }, subtypes: ['Mortal'] });
  createGameManifest(king([effect]));
  for (const refused of [
    { ...effect, amount: 1 }, { ...effect, recipients: 'self' },
    { ...effect, recipients: { ...recipients, controller: 'enemy' } },
    { ...effect, recipients: { ...recipients, excludeSource: true } },
    { ...effect, recipients: { ...recipients, orSubtype: 'Beast' } },
    { ...effect, recipients: { ...recipients, area: { realm: { region: 'void' } } } },
    { ...effect, recipients: { area: { realm: {} }, kind: 'minion' } },
  ]) {
    assert.throws(() => createGameManifest(king([refused])), /staticProgram/u);
  }
  assert.throws(() => createGameManifest(king([effect, effect])), /gain control once/u);
  assert.throws(() => createGameManifest(king([effect], { condition: 'source-has-ward' })), /condition/u);
  assert.throws(
    () => createGameManifest(king([{ ...effect, recipients: { ...recipients, subtype: 'Beast' } }])),
    /subtype it controls/u,
  );
  assert.throws(() => createGameManifest(input({
    genesisGainControlOfTappedMinionsHereUntilThisLeaves: true,
    staticProgram: { effects: [effect] }, subtypes: ['Mortal'],
  })), /another card that changes control/u);
});

test('a minion may be unable to strike back, written one way', () => {
  const program = (effect: object) => ({ staticProgram: { effects: [effect] } });
  const effect = { act: 'strike-back', op: 'cannot', recipients: 'self' };
  createGameManifest(input(program(effect)));
  for (const refused of [
    { ...effect, act: 'strike' }, { ...effect, act: { 'strike-back': null } },
    { ...effect, duration: 'this-turn' }, { act: 'strike-back', op: 'cannot' },
    { ...effect, recipients: { area: 'source', kind: 'minion', relation: 'nearby' } },
  ]) {
    assert.throws(() => createGameManifest(input(program(refused))), /staticProgram/u);
  }
});

test('a minion may prevent damage to itself, from Deserts or once each turn', () => {
  const program = (effect: object, extra: object = {}) => ({
    staticProgram: {
      effects: [{ op: 'prevent-damage', recipients: 'self', ...effect }], ...extra,
    },
  });
  const from = { site: { subtype: 'Desert' } };
  createGameManifest(input(program({ limit: 'first-each-turn' })));
  createGameManifest(input(program({ from }), { subtypes: [] }));
  for (const [effect, message] of [
    [{ from, limit: 'first-each-turn' }, /both from and limit/u],
    [{ limit: 'once' }, /limit must be/u], [{ limit: null }, /limit must be/u],
    [{ from: null }, /from must/u], [{ from: { site: {} } }, /from must/u],
    [{ from: { ...from, extra: 1 } }, /extra/u], [{ amount: 1 }, /amount/u],
    [{ recipients: { area: 'source' } }, /must be self/u],
  ] as const) {
    assert.throws(() => createGameManifest(input(program(effect), { subtypes: [] })), message);
  }
  assert.throws(() => createGameManifest(
    input(program({}, { condition: 'source-has-ward' }))), /condition/u);
});

test('a minion may gain power this turn in place of damage of one element', () => {
  const effect = {
    op: 'replace-damage', recipients: 'self', from: { element: 'fire' },
    with: { gain: 'power', amount: 1, duration: 'this-turn' },
  };
  const program = (changes: object = {}, extra: object = {}) => ({
    elements: ['fire'], staticProgram: { effects: [{ ...effect, ...changes }], ...extra },
  });
  createGameManifest(input(program()));
  for (const [changes, message] of [
    [{ recipients: { area: 'source' } }, /must be self/u], [{ from: undefined }, /from must/u],
    [{ from: { element: 'smoke' } }, /from must/u],
    [{ from: { element: 'fire', site: {} } }, /from\.site/u],
    [{ with: { ...effect.with, amount: 0 } }, /with must/u],
    [{ with: { ...effect.with, gain: 'life' } }, /with must/u],
    [{ with: { ...effect.with, duration: 'forever' } }, /with must/u],
    [{ with: { ...effect.with, extra: 1 } }, /extra/u], [{ limit: 'first-each-turn' }, /limit/u],
  ] as const) assert.throws(() => createGameManifest(input(program(changes))), message);
  assert.throws(() => createGameManifest(
    input(program({}, { condition: 'source-has-ward' }))), /condition/u);
  assert.throws(() => createGameManifest(input({
    elements: ['fire'], staticProgram: { effects: [effect, { op: 'prevent-damage', recipients: 'self' }] },
  })), /only once/u);
});

test('a minion that needs a Spellcaster must have one way to enter', () => {
  const needy = {
    disabledUnlessAdjacentAlliedSpellcaster: true,
    staticProgram: { effects: [{ amount: 1, op: 'mod-power', recipients: 'self' }] },
  };
  createGameManifest(input(needy));
  createGameManifest(input({ ...needy, spellcaster: true, submerge: true }));
  const keyword = { keyword: 'charge', op: 'grant-keyword', recipients: 'self' };
  createGameManifest(input({ ...needy, staticProgram: { effects: [keyword] }, submerge: true }));
  for (const extra of [
    { burrowing: true }, { submerge: true }, { gainsPowerRangedAndSpellcasterAtopTower: 2 },
    { entersCarrying: ['minion'] },
  ]) {
    assert.throws(() => createGameManifest(input({ ...needy, ...extra })), /one way to enter/u);
  }
});
