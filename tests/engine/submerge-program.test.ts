import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const either = { kind: 'minion-or-artifact', relation: 'anywhere' };
const target = { op: 'submerge', recipients: 'target' };
const group = (area: string, extra: object = {}): object => ({
  op: 'submerge',
  recipients: { query: { area, kind: 'minion-or-artifact', ...extra } },
});

function input(spell: object): GameManifestInput {
  const deck = {
    atlas: ['site', 'site', 'site'],
    avatar: 'avatar',
    spellbook: ['spell', 'spell', 'spell'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-submerge-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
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

const magic = (selection: object | null, ...effects: readonly object[]): GameManifestInput =>
  input({ cardType: 'magic', effectProgram: { effects, selection } });

test('spells that submerge a target or a group load in Rust', async () => {
  const client = await RustSessionClient.start();
  try {
    for (const spell of [
      magic(either, target),
      magic({ kind: 'unit', relation: 'nearby', unitKind: 'minion' }, target),
      magic(null, group('realm')),
      magic({ kind: 'location', relation: 'anywhere' }, group('location')),
    ]) {
      await client.newSession(canonicalJson(createGameManifest(spell)));
      assert.ok((await client.legalActions('north')).length > 0);
      assert.equal(await client.verifyReplay(), true);
    }
  } finally {
    await client.close();
  }
});

test('submerge is refused as strictly as in Rust', () => {
  const refused: readonly (readonly [GameManifestInput, RegExp])[] = [
    [magic(null, target), /minion or artifact selection/],
    [magic({ kind: 'unit', relation: 'anywhere' }, target), /minion or artifact selection/],
    [magic(null, group('location')), /requires location selection/],
    [magic(either, { op: 'tap', recipients: 'target' }), /requires unit selection/],
    [magic(either, { ...target, recipients: { target: null } }), /recipients is unsupported/],
    [magic(either, { ...target, recipients: 'chosen' }), /recipients is unsupported/],
    [magic(either, { ...target, extra: 1 }), /extra/],
    [magic(null, group('source')), /recipients is unsupported/],
    [magic(null, group('realm', { kind: 'avatar' })), /recipients is unsupported/],
    [magic(null, group('realm', { extra: 1 })), /recipients is unsupported/],
    [magic({ ...either, unitKind: 'minion' }, target), /unitKind/],
  ];
  for (const [manifest, message] of refused) {
    assert.throws(() => createGameManifest(manifest), message, JSON.stringify(manifest.cards.spell));
  }
  const minion = { attack: 1, cardType: 'minion', defense: 1 };
  for (const field of ['genesisProgram', 'atEndOfControllerTurnProgram', 'deathriteProgram']) {
    assert.throws(
      () => createGameManifest(input({
        ...minion, [field]: { effects: [target], selection: either },
      })),
      /minion-or-artifact/,
      field,
    );
  }
  assert.throws(
    () => createGameManifest(input({ ...minion, deathriteProgram: { effects: [group('realm')] } })),
    /submerge is unsupported/,
  );
});
