import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const flood = { op: 'flood', site: 'source' };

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
      revisionId: 'synthetic-carried-flood-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
      minion: {
        attack: 1, cardType: 'minion', defense: 1, manaCost: 1, staticProgram: program,
        thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...extra,
      } as GameCardDefinition,
      site: { cardType: 'site', elements: ['earth'] },
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('a minion that floods its own site loads in Rust', async () => {
  const client = await RustSessionClient.start();
  try {
    const manifest = createGameManifest(input({ effects: [flood] }, { submerge: true }));
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('a carried flood is refused as strictly as in Rust', () => {
  const only = { effects: [flood] };
  const refused: readonly (readonly [GameManifestInput, RegExp])[] = [
    [input({ effects: [{ op: 'flood' }] }), /site must be source/],
    [input({ effects: [{ op: 'flood', site: 'chosen' }] }), /site must be source/],
    [input({ effects: [{ op: 'flood', site: { source: null } }] }), /site must be source/],
    [input({ effects: [{ ...flood, recipients: 'self' }] }), /recipients is unsupported/],
    [input({ effects: [flood, flood] }), /must be the only effect/],
    [input({ condition: 'source-has-ward', effects: [flood] }), /must be the only effect/],
    ...[
      { occupiesSquareArea: 2 }, { burrowing: true }, { waterbound: true }, { landbound: true },
      { disabledUnlessAdjacentAlliedSpellcaster: true },
    ].map((extra) => [input(only, extra), /a flood needs a source/] as const),
  ];
  for (const [manifest, expected] of refused) {
    assert.throws(() => createGameManifest(manifest), expected);
  }
});
