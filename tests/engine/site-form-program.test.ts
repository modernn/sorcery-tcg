import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const none = { air: 0, earth: 0, fire: 0, water: 0 };
const turn = { form: 'beast', op: 'transform-self' };
const rubble = { at: 'source', flooded: true, op: 'place-rubble' };
const ability = (effects: readonly object[] = [turn, rubble], extra: object = {}): object => ({
  activatedProgram: {
    cost: [], program: { effects }, requires: { affinity: 'water', atLeast: 8 }, ...extra,
  },
});

function input(site: object, beast: object = {}, spell: object = {}): GameManifestInput {
  const deck = {
    atlas: ['egg', 'egg', 'egg'], avatar: 'avatar', spellbook: ['spell', 'spell', 'spell'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-site-form-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
      beast: {
        attack: 8, cardType: 'minion', defense: 8, elements: ['water'], form: true,
        manaCost: null, provides: 'water', subtypes: ['Monster'], thresholds: none, ...beast,
      } as GameCardDefinition,
      egg: { cardType: 'site', elements: ['water'], ...site } as GameCardDefinition,
      spell: {
        attack: 1, cardType: 'minion', defense: 1, manaCost: 1, subtypes: ['Monster'],
        thresholds: none, ...spell,
      } as GameCardDefinition,
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('a site with a minion form loads in Rust', async () => {
  const manifest = createGameManifest(input(ability()));
  assert.deepEqual(manifest.cards.beast, input(ability()).cards.beast);
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
  } finally {
    await client.close();
  }
});

test('other steps, costs and forms are refused', () => {
  const together = /does only transform-self and then place-rubble/;
  const cases: readonly (readonly [GameManifestInput, RegExp])[] = [
    [input(ability([turn])), together],
    [input(ability([rubble, turn])), together],
    [input(ability([turn, rubble, { op: 'draw-card' }])), together],
    [input(ability([turn, { ...rubble, at: 'target' }])), /must be at the source/],
    [input(ability([turn, { ...rubble, flooded: 'yes' }])), /must be at the source/],
    [input(ability([turn, { ...rubble, owner: 'north' }])), /unsupported|unknown/],
    [input(ability([{ ...turn, form: 'spell' }, rubble])), /must reference a minion form/],
    [input(ability([turn, rubble], { cost: [{ cost: 'sacrifice-self' }] })), /no cost or limit/],
    [input(ability([turn, rubble], { limit: 'once-per-turn' })), /no cost or limit/],
    [input(ability(), { charge: true }), /charge is unsupported/],
    [input(ability(), { manaCost: 0 }), /must be null/],
    [input(ability(), { thresholds: { ...none, water: 1 } }), /must be zero/],
    [input(ability(), { subtypes: undefined }), /must list its elements and subtypes/],
    [input({ ...ability(), cannotBeMovedDestroyedOrModified: true }), /cannot transform/],
    [input(ability(), {}, {
      staticProgram: {
        effects: [{ op: 'gain-control', recipients: { area: { realm: {} }, kind: 'minion', subtype: 'Monster' } }],
      },
    }), /continuous control of the subtype/],
    [input(ability(), {}, { activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [turn, rubble] } } }),
      /only for site activated programs/],
  ];
  for (const [candidate, expected] of cases) {
    assert.throws(() => createGameManifest(candidate), expected);
  }
  const deck = { ...input(ability()).decks.north, spellbook: ['spell', 'spell', 'beast'] };
  assert.throws(() => createGameManifest({
    ...input(ability()), decks: { north: deck, south: deck },
  }), /unsupported spell/);
});
