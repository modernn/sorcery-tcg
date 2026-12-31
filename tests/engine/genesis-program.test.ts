import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  validateCardDefinition,
  type GameCardDefinition,
  type GameDeckSpec,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const authority = {
  contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111' as const,
  mode: 'synthetic' as const,
  revisionId: 'synthetic-genesis-program-test',
};

function deck(seat: 'north' | 'south'): GameDeckSpec {
  return {
    atlas: [`${seat}-site-1`, `${seat}-site-2`, `${seat}-site-3`],
    avatar: `${seat}-avatar`,
    spellbook: [`${seat}-spell-1`, `${seat}-spell-2`, `${seat}-spell-3`],
  };
}

function input(
  genesisProgram: NonNullable<Extract<GameCardDefinition, { cardType: 'minion' }>['genesisProgram']>,
): GameManifestInput {
  const decks = { north: deck('north'), south: deck('south') };
  const cards: Record<string, GameCardDefinition> = {};
  for (const current of Object.values(decks)) {
    cards[current.avatar] = { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 };
    for (const site of current.atlas) cards[site] = { cardType: 'site', elements: ['earth'] };
    for (const spell of current.spellbook) {
      cards[spell] = {
        attack: 1,
        cardType: 'minion',
        defense: 1,
        manaCost: 1,
        thresholds: { air: 0, earth: 1, fire: 0, water: 0 },
      };
    }
  }
  cards['north-spell-1'] = {
    attack: 1,
    cardType: 'minion',
    defense: 1,
    genesisProgram,
    manaCost: 1,
    thresholds: { air: 0, earth: 1, fire: 0, water: 0 },
  };
  return { authority, cards, decks, firstSeat: 'north', seed: 77 };
}

test('genesis programs are cloned at the manifest boundary', () => {
  const relation = { measured: 2 };
  const effects = [{ amount: 1, op: 'damage' as const, recipients: 'target' as const }];
  const genesisProgram = {
    effects,
    selection: { kind: 'unit' as const, relation, unitKind: 'minion' as const },
  };
  const manifest = createGameManifest(input(genesisProgram));
  relation.measured = 99;
  effects.push({ amount: 2, op: 'damage', recipients: 'target' });

  const stored = manifest.cards['north-spell-1'];
  assert.equal(stored?.cardType, 'minion');
  if (stored?.cardType !== 'minion' || stored.genesisProgram === undefined) {
    throw new Error('genesis program missing');
  }
  assert.deepEqual(stored.genesisProgram.selection, {
    kind: 'unit',
    relation: { measured: 2 },
    unitKind: 'minion',
  });
  assert.equal(stored.genesisProgram.effects.length, 1);
});

test('genesis programs are admitted by Rust', async () => {
  const manifest = createGameManifest(input({ effects: [{ op: 'draw-card' }] }));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('genesis programs reject legacy Genesis fields and location selection', () => {
  const program = { effects: [{ op: 'draw-card' as const }] };
  const candidate = input(program);
  const card = candidate.cards['north-spell-1'];
  if (card?.cardType !== 'minion') throw new Error('minion fixture missing');
  assert.throws(
    () => createGameManifest({
      ...candidate,
      cards: { ...candidate.cards, 'north-spell-1': { ...card, genesisDrawSite: false } },
    }),
    /cannot be mixed with legacy Genesis effects/,
  );
  assert.throws(
    () => createGameManifest(input({
      effects: [{ op: 'draw-card' }],
      selection: { kind: 'location', relation: 'nearby' },
    })),
    /location selection is unsupported for Genesis programs/,
  );
});

test('deathrite programs cross the manifest boundary and Rust decides which operations load', async () => {
  const candidate = input({ effects: [{ op: 'draw-card' }] });
  const card = candidate.cards['north-spell-1'];
  if (card?.cardType !== 'minion') throw new Error('minion fixture missing');
  const plain = { ...card };
  delete plain.genesisProgram;
  const manifest = (facts: object) => createGameManifest({
    ...candidate,
    cards: { ...candidate.cards, 'north-spell-1': { ...plain, ...facts } },
  });
  const admitted = manifest({ deathriteProgram: { effects: [{ op: 'draw-card' }] } });
  assert.throws(
    () => manifest({ deathriteDrawSite: false, deathriteProgram: { effects: [{ op: 'draw-card' }] } }),
    /cannot be mixed with legacy Deathrite effects/,
  );
  assert.throws(
    () => manifest({
      deathriteProgram: {
        effects: [{ op: 'draw-card' }],
        selection: { kind: 'unit', relation: 'nearby', unitKind: null },
      },
    }),
    /declared selection is unsupported for Deathrite programs/,
  );
  const closed = manifest({ deathriteProgram: { effects: [{ op: 'choose-location', relation: 'nearby' }] } });
  const client = await RustSessionClient.start();
  try {
    await assert.rejects(client.newSession(canonicalJson(closed)), /deathriteProgram/);
    await client.newSession(canonicalJson(admitted));
    assert.ok((await client.legalActions('north')).length > 0);
  } finally {
    await client.close();
  }
});

test('a weaker target, a teleport to the source and a may load only where Rust admits them', () => {
  const selection = { kind: 'unit', power: 'less-than-source', relation: 'anywhere', unitKind: 'minion' };
  const teleport = { op: 'teleport', recipients: 'target', destination: 'source' };
  const may = { op: 'may', then: 1 };
  const strike = { op: 'strike', striker: 'source', recipients: 'target' };
  const effects = [teleport, may, strike];
  const load = (program: unknown) => createGameManifest(input(program as Parameters<typeof input>[0]));
  load({ effects, selection });
  for (const program of [
    { effects },
    { effects, selection: { ...selection, unitKind: 'avatar' } },
    { effects, selection: { ...selection, power: 'less' } },
    { effects, selection: { ...selection, power: null } },
    { effects: [strike], selection: { ...selection, unitKind: null } },
    { effects: [strike], selection: { kind: 'location', power: 'less-than-source', relation: 'nearby' } },
    { effects: [{ ...teleport, destination: 'target' }], selection },
    { effects: [{ ...teleport, recipients: 'source' }], selection },
    { effects: [teleport, { op: 'may', then: 0 }, strike], selection },
    { effects: [teleport, { op: 'may', then: 2 }, strike], selection },
    { effects: [teleport, { ...may, who: 'opponent' }, strike], selection },
    { effects: [may, may, strike], selection },
    { effects: [{ op: 'destroy', recipients: 'target' }, teleport], selection },
  ]) {
    assert.throws(() => load(program), RangeError, JSON.stringify(program));
  }
  const elsewhere = (card: object) => {
    const manifest = load({ effects: [{ op: 'draw-card' }] });
    const cards = { ...manifest.cards, 'north-spell-1': { manaCost: 0,
      thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...card } };
    return createGameManifest({ authority, cards: cards as unknown as GameManifestInput['cards'],
      decks: manifest.decks, firstSeat: 'north', seed: 77 });
  };
  const draw = { effects: [may, { op: 'draw-card' }] };
  const minion = { attack: 1, cardType: 'minion', defense: 1 };
  elsewhere({ ...minion, atEndOfControllerTurnProgram: draw });
  assert.throws(() => elsewhere({ ...minion, deathriteProgram: draw }), RangeError);
  assert.throws(() => elsewhere({ cardType: 'magic', effectProgram: draw }), RangeError);
  assert.throws(() => elsewhere({ cardType: 'magic', effectProgram: { effects: [strike], selection } }), RangeError);
});

test('a target can be another unit, for a source in the realm only', () => {
  const effects = [{ op: 'damage', amount: 1, recipients: 'target' }];
  const load = (selection: object) => createGameManifest(input(
    { effects, selection } as unknown as Parameters<typeof input>[0],
  ));
  const unit = { kind: 'unit', relation: 'nearby' };
  load({ ...unit, excludeSource: true });
  assert.throws(() => load({ ...unit, excludeSource: 'yes' }), RangeError);
  assert.throws(() => load({ ...unit, excludeSource: null }), RangeError);
  const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
  const magic = (excludeSource: boolean) => validateCardDefinition({
    ...base, cardType: 'magic', effectProgram: { effects, selection: { ...unit, excludeSource } },
  } as unknown as GameCardDefinition, 'fixture');
  magic(false);
  assert.throws(() => magic(true), /excludeSource/);
});
