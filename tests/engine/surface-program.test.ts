import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const surface = { op: 'surface', recipients: 'source' };
const ifSurfaced = { condition: { 'source-surfaced': true }, op: 'if', then: 1 };
const strike = {
  op: 'strike', recipients: { query: { area: 'source', excludeSource: true, relation: 'nearby' } }, striker: 'source',
};

function input(program: object, extra: object = {}): GameManifestInput {
  const deck = {
    atlas: ['site', 'site', 'site'],
    avatar: 'avatar',
    spellbook: ['minion', 'minion', 'minion'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-surface-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
      minion: {
        attack: 1, cardType: 'minion', defense: 1, manaCost: 1, activatedProgram: { cost: [{ cost: 'tap' }], program },
        thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...extra,
      } as GameCardDefinition,
      site: { cardType: 'site', elements: ['earth'] },
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('an ability that surfaces its minion loads in Rust', async () => {
  const client = await RustSessionClient.start();
  try {
    const manifest = createGameManifest(input({ effects: [surface, ifSurfaced, strike] }, { submerge: true }));
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('surface is refused as strictly as in Rust', () => {
  const only = { effects: [surface] };
  const plain = { activatedProgram: undefined };
  const refused: readonly (readonly [GameManifestInput, RegExp])[] = [
    [input({ effects: [ifSurfaced, strike] }), /requires an earlier surface/],
    [input({ effects: [ifSurfaced, surface] }), /requires an earlier surface/],
    [input({ effects: [{ op: 'surface' }] }), /recipients is unsupported/],
    [input({ effects: [{ op: 'surface', recipients: 'bearer' }] }), /recipients must be source/],
    [input({ effects: [{ ...surface, cell: 'C4' }] }), /cell is unsupported/],
    [input({ effects: [surface, { ...ifSurfaced, condition: { 'source-surfaced': null } }, strike] }),
      /condition is unsupported/],
    ...[{ 'source-surfacd': true }, 'source-surfaced', null, {}, { exists: { atLeast: 0, query: { area: { realm: {} } } } }]
      .map((condition) =>
        [input({ effects: [surface, { ...ifSurfaced, condition }, strike] }), /condition is unsupported/] as const),
    ...[undefined, 0, 2, '1'].map((then) =>
      [input({ effects: [surface, { ...ifSurfaced, then }, strike] }), /then must cover/] as const),
    [input({ effects: [surface, { amount: 1, op: 'damage', recipients: strike.recipients }] }),
      /location after a surface/],
    ...['genesisProgram', 'atEndOfControllerTurnProgram', 'atStartOfControllerTurnProgram', 'deathriteProgram']
      .map((field) => [input(only, { ...plain, [field]: only }), /surface is supported only/] as const),
  ];
  for (const [manifest, expected] of refused) {
    assert.throws(() => createGameManifest(manifest), expected);
  }
});
