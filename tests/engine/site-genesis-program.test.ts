import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

type SiteProgram = NonNullable<Extract<GameCardDefinition, { cardType: 'site' }>['genesisProgram']>;

const program: SiteProgram = {
  effects: [{
    amount: 1,
    op: 'damage',
    recipients: { query: { area: 'location', kind: 'minion' } },
  }],
  selection: { kind: 'site', relation: 'nearby' },
};
const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };

function input(site: object, spell: object = {}): GameManifestInput {
  const deck = {
    atlas: ['site', 'site', 'site'],
    avatar: 'avatar',
    spellbook: ['spell', 'spell', 'spell'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-site-genesis-program-test',
    },
    cards: {
      avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
      site: { cardType: 'site', elements: ['fire'], ...site } as GameCardDefinition,
      spell: {
        attack: 1, cardType: 'minion', defense: 1, manaCost: 1, thresholds, ...spell,
      } as GameCardDefinition,
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('a site Genesis program is kept in the manifest and loads in Rust', async () => {
  const manifest = createGameManifest(input({ genesisProgram: program }));
  const site = manifest.cards.site;
  assert.ok(site?.cardType === 'site');
  assert.deepEqual(site.genesisProgram, program);
  assert.notEqual(site.genesisProgram, program);
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('empty optional query fields are accepted, as in Rust', async () => {
  const effect = { ...program.effects[0], recipients: { query: {
    area: 'location', controller: 'any', excludeSource: false, kind: 'minion', orSubtype: null,
    relation: null, subtype: null, withoutKeyword: null } } };
  const manifest = createGameManifest(input({ genesisProgram: { ...program, effects: [effect] } }));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
  } finally {
    await client.close();
  }
});

test('site Genesis programs refuse everything not settled for a site source', () => {
  const effect = program.effects[0];
  const query = (extra: object) => ({
    ...program,
    effects: [{ ...effect, recipients: { query: { area: 'location', kind: 'minion', ...extra } } }],
  });
  const refused: readonly (readonly [object, RegExp])[] = [
    [{ genesisGainMana: 1, genesisProgram: program }, /cannot be mixed with legacy Genesis/],
    [{ genesisProgram: { ...program, selection: { kind: 'location', relation: 'nearby' } } }, /site selection/],
    [{ genesisProgram: { effects: [{ count: 1, op: 'draw', zone: 'atlas' }] } }, /site selection/],
    [{ genesisProgram: { ...program, optionalSelection: true } }, /optionalSelection/],
    [{ genesisProgram: { ...program, selection: { ...program.selection, extra: 1 } } }, /extra/],
    [{ genesisProgram: { ...program, effects: [{ count: 1, op: 'draw', zone: 'atlas' }] } }, /effects\[0\]/],
    [{ genesisProgram: { ...program, effects: [{ ...effect, amount: 0 }] } }, /effects\[0\]/],
    [{ genesisProgram: query({ area: 'source' }) }, /effects\[0\]/],
    [{ genesisProgram: query({ kind: null }) }, /effects\[0\]/],
    [{ genesisProgram: query({ relation: 'nearby' }) }, /effects\[0\]/],
    [{ genesisProgram: query({ subtype: 'Undead' }) }, /effects\[0\]/],
    [{ genesisProgram: query({ mystery: 1 }) }, /mystery/],
    [{ genesisProgram: query({ controller: 'nobody' }) }, /effects\[0\]/],
    [{ genesisProgram: query({ excludeSource: null }) }, /effects\[0\]/],
    [{ genesisProgram: query({ withoutKeyword: 'submerge' }) }, /effects\[0\]/],
    [{ genesisProgram: { ...program, effects: [{ amount: 1, op: 'damage',
      recipients: { extra: 1, query: { area: 'location', kind: 'minion' } } }] } }, /effects\[0\]/],
    [{ genesisProgram: { ...program, selection: { kind: 'site', relation: { nearby: null } } } }, /relation/],
    [{ genesisProgram: { ...program, effects: [] } }, /1-64 operations/],
    [{ genesisProgram: { ...program, selection: { kind: 'site', relation: { measured: 0 } } } }, /1-255/],
    [{ genesisProgram: query({ excludeSource: true }) }, /effects\[0\]/],
  ];
  for (const [site, message] of refused) {
    assert.throws(() => createGameManifest(input(site)), message, JSON.stringify(site));
  }
});

test('only a site may target a site', () => {
  for (const field of [
    'genesisProgram', 'atEndOfControllerTurnProgram', 'atStartOfControllerTurnProgram',
    'deathriteProgram',
  ]) {
    assert.throws(() => createGameManifest(input({}, { [field]: program })), /selection/, field);
  }
});

test('an earth site with a program is refused beside an Avatar that makes Rubble', () => {
  const game = (element: 'earth' | 'fire') => {
    const base = input({ elements: [element], genesisProgram: program });
    const { avatar } = base.cards;
    assert.ok(avatar?.cardType === 'avatar');
    return { ...base, cards: { ...base.cards, avatar: { ...avatar, earthSitePlayCreatesAdjacentRubble: true as const } } };
  };
  assert.doesNotThrow(() => createGameManifest(game('fire')));
  assert.throws(() => createGameManifest(game('earth')), /create Rubble/);
});
