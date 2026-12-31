import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const water = { area: 'realm', controller: 'any', adjacentTo: 'water' };
const flood = { op: 'flood-sites', sites: { query: water }, duration: 'this-turn' };
const sink = {
  op: 'submerge', recipients: { query: { area: 'realm', kind: 'minion-or-artifact' } },
};

function input(spell: object): GameManifestInput {
  const deck = { atlas: ['site', 'site', 'site'], avatar: 'avatar', spellbook: ['spell', 'spell', 'spell'] };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-flood-sites-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 } as GameCardDefinition,
      site: { cardType: 'site', elements: ['water'] },
      spell: {
        manaCost: 1, thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...spell,
      } as GameCardDefinition,
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}
const magic = (effects: readonly object[]): GameManifestInput =>
  input({ cardType: 'magic', effectProgram: { effects } });

test('a spell that floods every site next to water loads in Rust', async () => {
  const manifest = createGameManifest(magic([flood, sink]));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('any other form or place is refused, as in Rust', () => {
  const refused: readonly object[] = [
    { ...flood, duration: 'until-used-again' },
    { ...flood, extra: 1 },
    { ...flood, sites: { query: water, extra: 1 } },
    { ...flood, sites: { query: { ...water, extra: 1 } } },
    { ...flood, sites: { query: { area: 'realm', controller: 'any' } } },
    { ...flood, sites: { query: { ...water, controller: 'allied' } } },
    { ...flood, sites: { query: { ...water, area: 'near-source' } } },
    { ...flood, sites: null },
  ];
  for (const effect of refused) {
    assert.throws(() => createGameManifest(magic([effect])), RangeError, JSON.stringify(effect));
  }
  for (const field of ['genesisProgram', 'atEndOfControllerTurnProgram', 'atStartOfControllerTurnProgram', 'deathriteProgram']) {
    const card = { attack: 1, cardType: 'minion', defense: 1, [field]: { effects: [flood] } };
    assert.throws(() => createGameManifest(input(card)), /flood-sites/, field);
  }
});
