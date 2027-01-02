import assert from 'node:assert/strict';
import test from 'node:test';

import { identityHash } from '../../src/authority/hash.ts';
import { assertCanonicalGameManifest, createGameManifest } from '../../src/engine/game.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const spell = (cardType: string, extra: object) => ({ cardType, manaCost: 0, thresholds, ...extra });
const call = { op: 'cast-from-collection', card: 'hound', requires: { affinity: 'fire', atLeast: 2 } };
const roll = { op: 'roll-from-collection', card: 'ball' };

function build(collection: unknown, extra: object = {}) {
  const cards = {
    avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
    hound: spell('minion', { attack: 1, defense: 1 }),
    kit: spell('artifact', { sacrificeToCastOrdinaryFromCollection: true }),
    balm: spell('magic', { ordinary: true, effectProgram: { effects: [{ op: 'heal', who: 'controller', amount: 1 }] } }),
    pit: { cardType: 'site', elements: ['fire'], genesisProgram: { effects: [call] } },
    maw: {
      cardType: 'site', elements: ['earth'], trap: true,
      activatedProgram: { limit: 'once-per-game', program: { effects: [{ op: 'choose-direction' }, roll] } },
    },
    ...extra,
  };
  const deck = { avatar: 'avatar', atlas: ['pit', 'maw', 'pit'], spellbook: ['kit', 'kit', 'hound'], collection };
  return createGameManifest({
    authority: { mode: 'synthetic', revisionId: 'collection', contentHash: identityHash({ fixture: 'collection' }) },
    cards, decks: { north: deck, south: deck }, firstSeat: 'north', seed: 1,
  } as unknown as Parameters<typeof createGameManifest>[0]);
}

test('a deck carries a collection of up to ten spells', () => {
  const manifest = build(['balm', 'hound']);
  assert.deepEqual(manifest.decks.north.collection, ['balm', 'hound']);
  assertCanonicalGameManifest(manifest);
  const { balm } = manifest.cards;
  assert.equal(balm?.cardType === 'magic' && balm.ordinary, true);
  assert.throws(() => build(Array(11).fill('balm')), /at most 10/u);
  assert.ok(build(['balm', 'pit']));
  assert.throws(() => build(['balm', 'nowhere']), RangeError);
});

test('operations that reach the collection are refused where Rust refuses them', () => {
  const site = (effects: object[]) => ({ cardType: 'site', elements: ['fire'], genesisProgram: { effects } });
  const trap = (effects: object[]) => ({
    cardType: 'site', elements: ['earth'], trap: true,
    activatedProgram: { limit: 'once-per-game', program: { effects } },
  });
  for (const extra of [
    { pit: site([{ ...call, requires: { affinity: 'fire', atLeast: 0 } }]) },
    { pit: site([call, call]) },
    { pit: site([{ op: 'choose-direction' }, roll]) },
    { maw: trap([roll]) },
    { maw: trap([{ op: 'choose-direction' }, roll, roll]) },
    { maw: trap([call]) },
  ]) assert.throws(() => build(['balm'], extra), RangeError, JSON.stringify(extra));
});
