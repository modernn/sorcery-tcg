import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';

import {
  createGameManifest,
  type GameCardDefinition,
  type GameDeckSpec,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const authority = {
  contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111' as const,
  mode: 'synthetic' as const,
  revisionId: 'synthetic-ordered-program-test',
};

function deck(seat: 'north' | 'south'): GameDeckSpec {
  return {
    atlas: [`${seat}-site-1`, `${seat}-site-2`, `${seat}-site-3`],
    avatar: `${seat}-avatar`,
    spellbook: [`${seat}-spell-1`, `${seat}-spell-2`, `${seat}-spell-3`],
  };
}

function baseCards(decks: Readonly<Record<'north' | 'south', GameDeckSpec>>): Record<string, GameCardDefinition> {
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
  return cards;
}

function input(effectProgram: NonNullable<Extract<GameCardDefinition, { cardType: 'magic' }>['effectProgram']>): GameManifestInput {
  const decks = { north: deck('north'), south: deck('south') };
  const cards = baseCards(decks);
  cards['north-spell-1'] = {
    cardType: 'magic',
    effectProgram,
    manaCost: 0,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  };
  return { authority, cards, decks, firstSeat: 'north', seed: 77 };
}

test('ordered effect programs preserve selection, operations, and nested relation copies', () => {
  const measured = { measured: 2 };
  const cohort: { query: {
    area: 'source';
    controller: 'allied';
    excludeSource: boolean;
    kind: 'avatar' | 'minion';
  } } = {
    query: {
      area: 'source',
      controller: 'allied',
      excludeSource: true,
      kind: 'minion',
    },
  };
  const effects = [
    {
      alliedOnly: true,
      op: 'choose-unit' as const,
      optional: true,
      relation: 'nearby' as const,
      kind: 'minion' as const,
    },
    {
      amount: 2,
      duration: 'this-turn' as const,
      modifier: 'power' as const,
      op: 'grant' as const,
      recipients: 'chosen' as const,
    },
    { op: 'give-stealth' as const, recipients: cohort },
    { op: 'draw-card' as const },
  ];
  const effectProgram = {
    effects,
    optionalSelection: false,
    selection: { kind: 'unit' as const, relation: measured, unitKind: 'minion' as const },
  };
  const manifest = createGameManifest(input(effectProgram));
  measured.measured = 99;
  cohort.query.excludeSource = false;
  cohort.query.kind = 'avatar';
  effects.push({ op: 'draw-card' });

  const stored = manifest.cards['north-spell-1'];
  assert.equal(stored?.cardType, 'magic');
  if (stored?.cardType !== 'magic' || stored.effectProgram === undefined) throw new Error('program missing');
  assert.deepEqual(stored.effectProgram.selection, {
    kind: 'unit',
    relation: { measured: 2 },
    unitKind: 'minion',
  });
  assert.equal(stored.effectProgram.effects.length, 4);
  assert.deepEqual(stored.effectProgram.effects[1], effects[1]);
  assert.deepEqual(stored.effectProgram.effects[2], {
    op: 'give-stealth',
    recipients: {
      query: {
        area: 'source',
        controller: 'allied',
        excludeSource: true,
        kind: 'minion',
      },
    },
  });
  assert.deepEqual(Object.keys(stored).sort(), ['cardType', 'effectProgram', 'manaCost', 'thresholds']);
});

test('authored programs from the deck manifest boundary are admitted by Rust', async () => {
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

test('bound cohort damage and Disable are admitted and survive an engine checkpoint', async () => {
  const effects = [
    {
      id: 1,
      op: 'bind-unit-set' as const,
      query: { area: 'source' as const, kind: 'minion' as const },
    },
    { amount: 1, op: 'damage' as const, recipients: { bound: 1 } },
    { duration: 'until-your-next-turn' as const, op: 'disable' as const, recipients: { bound: 1 } },
  ];
  const manifest = createGameManifest(input({ effects }));
  const stored = manifest.cards['north-spell-1'];
  if (stored?.cardType !== 'magic') throw new Error('magic fixture missing');
  assert.deepEqual(stored.effectProgram?.effects, effects);

  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    const before = await client.exportSession();
    await client.resume(await client.checkpoint());
    assert.deepEqual(await client.exportSession(), before);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('bound cohort IDs must use the engine slot shape', () => {
  for (const id of [-1, 1.5, 256, '1']) {
    assert.throws(
      () => createGameManifest(input({ effects: [
        { id: 1, op: 'bind-unit-set', query: { area: 'source' } },
        { op: 'damage', amount: 1, recipients: { bound: id } },
      ] } as never)),
      /recipients\.bound must be an integer from 0 to 255/,
    );
  }
  assert.throws(
    () => createGameManifest(input({ effects: [
      { id: 256, op: 'bind-unit-set', query: { area: 'source' } },
    ] } as never)),
    /effects\[0\]\.id must be an integer from 0 to 255/,
  );
  assert.throws(
    () => createGameManifest(input({ effects: [
      { id: 1, op: 'bind-unit-set', query: null },
    ] } as never)),
    /effects\[0\]\.query must be an object/,
  );
});

test('typed disable cohorts survive cloning and Rust admission', async () => {
  const cohort = {
    query: {
      area: 'source' as const,
      controller: 'enemy' as const,
      excludeSource: false,
      kind: 'minion' as const,
      relation: 'nearby' as const,
    },
  };
  const effectProgram = {
    effects: [{
      op: 'disable' as const,
      recipients: cohort,
      duration: 'until-your-next-turn' as const,
    }],
  };
  const manifest = createGameManifest(input(effectProgram));
  Object.assign(cohort.query, { kind: 'avatar', relation: 'anywhere' });
  const stored = manifest.cards['north-spell-1'];
  if (stored?.cardType !== 'magic' || stored.effectProgram === undefined) throw new Error('program missing');
  assert.deepEqual(stored.effectProgram.effects[0], {
    op: 'disable',
    recipients: {
      query: {
        area: 'source',
        controller: 'enemy',
        excludeSource: false,
        kind: 'minion',
        relation: 'nearby',
      },
    },
    duration: 'until-your-next-turn',
  });

  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('effect programs cannot be mixed with legacy Magic effects', () => {
  const candidate = input({ effects: [{ op: 'draw-card' as const }] });
  const card = candidate.cards['north-spell-1'];
  if (card?.cardType !== 'magic') throw new Error('magic fixture missing');
  const mixed = {
    ...candidate,
    cards: {
      ...candidate.cards,
      'north-spell-1': { ...card, damageTargetUnit: 1 as const },
    },
  };
  assert.throws(() => createGameManifest(mixed), /cannot be mixed with legacy Magic effects/);
});

test('effect programs require a supported grant duration', () => {
  assert.throws(
    () => createGameManifest(input({ effects: [{ amount: 1, modifier: 'power', op: 'grant', recipients: 'chosen' }] } as never)),
    /duration must be this-turn or until-your-next-turn/,
  );
  assert.throws(
    () => createGameManifest(input({
      effects: [{ amount: 1, modifier: 'power', op: 'grant-this-turn', recipients: 'chosen' }],
    } as never)),
    /grant-this-turn is obsolete/,
  );
});

test('disable effects require until-your-next-turn', () => {
  assert.throws(
    () => createGameManifest(input({ effects: [{
      duration: 'this-turn',
      op: 'disable',
      recipients: 'target',
    }] } as never)),
    /effects\[0\].duration must be until-your-next-turn/,
  );
});

test('location choices preserve their own destination independently of unit choices', () => {
  const relation = { measured: 2 };
  const candidate = input({ effects: [
    { op: 'choose-location', relation },
    { op: 'choose-unit', relation: 'anywhere', kind: 'minion' },
    { op: 'summon-token', destination: 'chosen-location', count: 7, token: 'token' },
    { op: 'draw', count: 1, zone: 'spellbook' },
  ] });
  const manifest = createGameManifest({ ...candidate, cards: { ...candidate.cards,
    token: { attack: 1, cardType: 'minion', defense: 1, manaCost: null, token: true,
      thresholds: { air: 0, earth: 0, fire: 0, water: 0 } },
  } });
  relation.measured = 99;
  const stored = manifest.cards['north-spell-1'];
  assert.equal(stored?.cardType, 'magic');
  if (stored?.cardType !== 'magic') throw new Error('magic fixture missing');
  assert.deepEqual(stored.effectProgram?.effects[0], { op: 'choose-location', relation: { measured: 2 } });
  assert.deepEqual(stored.effectProgram?.effects.slice(1),
    (candidate.cards['north-spell-1'] as Extract<GameCardDefinition, { cardType: 'magic' }>).effectProgram?.effects.slice(1));
});

test('location choices require a valid relation and cannot be optional', () => {
  for (const relation of [undefined, null, 'there', 2, {}, { measured: 0 }, { measured: -1 },
    { measured: 1.5 }, { measured: 256 }, { measured: 2, extra: true }]) {
    assert.throws(() => createGameManifest(input({ effects: [
      { op: 'choose-location', relation },
    ] } as never)), /effects\[0\].relation is unsupported/);
  }
  assert.throws(() => createGameManifest(input({ effects: [
    { op: 'choose-location', relation: 'anywhere', optional: true },
  ] } as never)), /optional is unsupported/);
});

test('chosen-location token destinations require an earlier location choice', () => {
  const summon = { op: 'summon-token', token: 'token', count: 7, destination: 'chosen-location' } as const;
  for (const effectProgram of [
    { effects: [summon] },
    { effects: [summon, { op: 'choose-location', relation: 'anywhere' }] },
    { effects: [{ op: 'choose-unit', relation: 'anywhere' }, summon] },
    { selection: { kind: 'location', relation: 'anywhere' }, effects: [summon] },
  ]) {
    assert.throws(() => createGameManifest(input(effectProgram as never)), /requires a preceding choose-location/);
  }
});

test('seven-token location programs from the deck manifest boundary are admitted by Rust', async () => {
  const candidate = input({ effects: [
    { op: 'choose-location', relation: 'nearby' },
    { op: 'summon-token', token: 'token', count: 7, destination: 'chosen-location' },
    { op: 'draw', count: 1, zone: 'spellbook' },
  ] });
  const manifest = createGameManifest({ ...candidate, cards: { ...candidate.cards,
    token: { attack: 1, cardType: 'minion', defense: 1, manaCost: null, token: true,
      thresholds: { air: 0, earth: 0, fire: 0, water: 0 } },
  } });
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('projectile and bottom-draw operations are admitted as strictly as the Rust engine does', () => {
  const aim = { op: 'choose-direction' } as const;
  for (const effects of [
    [aim, { op: 'projectile', amount: 1 }, { op: 'projectile', amount: 1 }],
    [aim, { op: 'projectile', amount: 2, piercing: true }],
    [aim, { op: 'projectile', amount: [3, 2, 1], piercing: true, optionalDamage: true }],
    [{ op: 'draw', zone: 'spellbook', count: 1, from: 'bottom' }],
  ] as const) {
    createGameManifest(input({ effects }));
  }
  for (const effects of [
    [{ op: 'projectile', amount: 1 }],
    [aim, { op: 'projectile' }],
    [aim, { op: 'projectile', amount: 0 }],
    [aim, { op: 'projectile', amount: [3, 2] }],
    [aim, { op: 'projectile', amount: [], piercing: true }],
    [aim, { op: 'projectile', amount: 1, optionalDamage: true }],
    [aim, { op: 'projectile', amount: 1, range: 0 }],
    [aim, { op: 'projectile', amount: 1, element: 'metal' }],
    [aim, { op: 'projectile', amount: 1, element: 'fire' }],
    [{ op: 'choose-direction', relation: 'adjacent' }],
    [aim, { op: 'if', then: 3, condition: { exists: { atLeast: 1, query: { area: { realm: {} } } } } },
      { op: 'if', then: 1, condition: { exists: { atLeast: 1, query: { area: { realm: {} } } } } },
      { op: 'draw', zone: 'atlas', count: 1 }, { op: 'projectile', amount: 1 }],
    [{ op: 'draw', zone: 'spellbook', count: 1, from: 'middle' }],
  ]) {
    assert.throws(
      () => createGameManifest(input({ effects } as unknown as Parameters<typeof input>[0])),
      RangeError,
      JSON.stringify(effects),
    );
  }
});

test('damage grids are admitted as strictly as the Rust engine does', () => {
  const aim = { op: 'choose-direction' };
  const at = (forward: number, side: number, amount: number) => ({ amount, forward, side });
  const grid = (anchor: string, ...squares: readonly unknown[]) => ({ anchor, op: 'damage-grid', squares });
  const plus = [at(0, 0, 4), at(1, 0, 2), at(-1, 0, 2), at(0, 1, 2), at(0, -1, 2)];
  const selection = { kind: 'location', relation: 'nearby' };
  const load = (program: unknown) =>
    createGameManifest(input(program as Parameters<typeof input>[0]));
  load({ effects: [aim, grid('shot-origin', at(1, 0, 5), at(2, -1, 3), at(2, 1, 3))] });
  load({ effects: [aim, { op: 'projectile' }, grid('impact', ...plus)] });
  load({ effects: [grid('target', ...plus)], selection });
  for (const program of [
    { effects: [grid('shot-origin', at(1, 0, 5))] },
    { effects: [aim, grid('impact', ...plus)] },
    { effects: [aim, { op: 'projectile' }, { op: 'projectile', amount: 1 }, grid('impact', ...plus)] },
    { effects: [aim, { op: 'projectile', amount: null }, grid('impact', ...plus)] },
    { effects: [aim, { op: 'projectile', amount: 1, piercing: true }, grid('impact', ...plus)] },
    { effects: [grid('target', ...plus)] },
    { effects: [grid('target', at(1, 0, 1))], selection },
    { effects: [aim, { op: 'projectile' }, grid('impact', at(1, 0, 1))] },
    { effects: [aim, grid('shot-origin', at(1, 1, 1))] },
    { effects: [aim, grid('caster', at(1, 0, 1))] },
    { effects: [aim, grid('shot-origin')] },
    { effects: [aim, grid('shot-origin', at(1, 0, 0))] },
    { effects: [aim, grid('shot-origin', at(5, 0, 1))] },
    { effects: [aim, grid('shot-origin', at(1, 0, 1), at(1, 0, 2))] },
    { effects: [aim, grid('shot-origin', { ...at(1, 0, 1), region: 'surface' })] },
    { effects: [aim, { ...grid('shot-origin', at(1, 0, 1)), range: 1 }] },
  ]) {
    assert.throws(() => load(program), RangeError, JSON.stringify(program));
  }
});

test('strikes are admitted as strictly as the Rust engine does', () => {
  const strike = (striker: string, recipients: unknown) => ({ op: 'strike', recipients, striker });
  const here = { query: { area: 'source', kind: 'minion' } };
  const selection = { kind: 'unit', relation: 'nearby', unitKind: 'minion' };
  const load = (program: unknown) =>
    createGameManifest(input(program as Parameters<typeof input>[0]));
  load({ effects: [strike('target', here)], selection });
  load({ effects: [{ op: 'choose-unit', relation: 'nearby' }, strike('chosen', 'chosen')] });
  for (const program of [
    { effects: [strike('target', here)] },
    { effects: [strike('chosen', here)] },
    { effects: [strike('bearer', here)], selection },
    { effects: [strike('source', 'target')], selection },
    { effects: [strike('target', 'source')], selection },
    { effects: [{ op: 'damage', amount: 1, recipients: 'source' }] },
    { effects: [{ ...strike('target', here), amount: 1 }], selection },
    { effects: [{ op: 'if', condition: { 'target-declared': true }, then: 1 }, strike('target', here)], selection },
  ]) {
    assert.throws(() => load(program), RangeError, JSON.stringify(program));
  }
});

test('healing units is admitted as strictly as the Rust engine does', () => {
  const allies = { query: { area: { realm: {} }, controller: 'allied' } };
  const heal = (amount: unknown, recipients: unknown = allies) => ({ op: 'heal-units', amount, recipients });
  const load = (program: unknown) =>
    createGameManifest(input(program as Parameters<typeof input>[0]));
  load({ effects: [heal(1)] });
  load({ effects: [heal({ bodyOfWater: 'recipient' })] });
  load({ effects: [heal({ damage: 'recipient' }, { query: { area: { realm: {} }, kind: 'minion' } })] });
  for (const program of [
    { effects: [heal(0)] },
    { effects: [heal({ bodyOfWater: 'source' })] },
    { effects: [heal({ bodyOfWater: 'recipient', plus: 1 })] },
    { effects: [heal(1, 'source')] },
    { effects: [heal({ damage: 'recipient' })] },
    { effects: [heal({ damage: 'source' }, { query: { area: { realm: {} }, kind: 'minion' } })] },
    { effects: [{ ...heal(1), who: 'controller' }] },
    { effects: [heal(1, 'target')], selection: { kind: 'unit', relation: 'nearby' } },
  ]) {
    assert.throws(() => load(program), RangeError, JSON.stringify(program));
  }
});

test('chosen and bound recipients need the step that names them, and minions for a heal of all damage', () => {
  const load = (effects: readonly unknown[]) =>
    createGameManifest(input({ effects } as Parameters<typeof input>[0]));
  const choose = (kind?: string) => ({ op: 'choose-unit', relation: 'nearby', ...(kind === undefined ? {} : { kind }) });
  const bind = (kind?: string) => ({
    op: 'bind-unit-set', id: 1, query: { area: { realm: {} }, ...(kind === undefined ? {} : { kind }) },
  });
  const heal = (recipients: unknown) => ({ op: 'heal-units', amount: { damage: 'recipient' }, recipients });
  const strike = (recipients: unknown) => ({ op: 'strike', striker: 'chosen', recipients });
  load([choose('minion'), heal('chosen')]);
  load([bind('minion'), heal({ bound: 1 })]);
  load([choose(), bind(), strike({ bound: 1 })]);
  for (const effects of [
    [heal('chosen')], [choose(), heal('chosen')], [choose('avatar'), heal('chosen')],
    [choose('minion'), choose(), heal('chosen')],
    [heal({ bound: 1 })], [bind(), heal({ bound: 1 })], [bind('minion'), heal({ bound: 2 })],
    [choose(), strike({ bound: 1 })], [strike({ bound: 1 }), bind()],
    [{ op: 'damage', amount: 1, recipients: 'chosen' }],
  ]) assert.throws(() => load(effects), RangeError, JSON.stringify(effects));
});

test('a body of water query takes no relation', () => {
  const hit = (query: object) => ({ effects: [{
    op: 'damage', amount: 1, recipients: { query: { area: 'source-body-of-water', kind: 'minion', ...query } },
  }] });
  createGameManifest(input(hit({}) as Parameters<typeof input>[0]));
  assert.throws(() =>
    createGameManifest(input(hit({ relation: 'nearby' }) as Parameters<typeof input>[0])), RangeError);
});

test('shapes the Rust engine rejects are rejected before any other check can end early', () => {
  const minions = { query: { area: { realm: {} }, kind: 'minion' } };
  const here = { query: { area: 'source', kind: 'minion' } };
  const selection = { kind: 'unit', relation: 'nearby', unitKind: 'minion' };
  const strike = (recipients: unknown) => ({ op: 'strike', striker: 'target', recipients });
  const load = (program: unknown) =>
    createGameManifest(input(program as Parameters<typeof input>[0]));
  load({ effects: [strike(here), { op: 'damage', amount: 1, recipients: minions }], selection });
  for (const program of [
    { effects: [{ op: 'choose-direction' }, { op: 'projectile', speed: 2 },
      { op: 'damage-grid', anchor: 'impact', squares: [{ forward: 0, side: 0, amount: 1 }] }] },
    { effects: [{ op: 'strike', striker: 'target' }], selection },
    { effects: [strike('everyone')], selection },
    { effects: [strike({ query: here.query, bound: 1 })], selection },
    { effects: [strike(minions), { op: 'damage', amount: 1, recipients: here }], selection },
  ]) {
    assert.throws(() => load(program), RangeError, JSON.stringify(program));
  }
});

test('cannot-be-intercepted lasts this turn and has no strength', () => {
  const load = (extra: object) => createGameManifest(input({ effects: [
    { op: 'choose-unit', relation: 'nearby' },
    {
      op: 'grant', recipients: 'chosen', modifier: 'cannot-be-intercepted', amount: 1, duration: 'this-turn', ...extra,
    },
  ] } as Parameters<typeof input>[0]));
  load({});
  assert.throws(() => load({ amount: 2 }), RangeError);
  assert.throws(() => load({ duration: 'until-your-next-turn' }), RangeError);
});

test('draw-card takes a count from 1 to 32', () => {
  const load = (step: object) => createGameManifest(input(
    { effects: [{ op: 'draw-card', ...step }] } as Parameters<typeof input>[0],
  ));
  load({});
  load({ count: 2 });
  for (const step of [{ count: 0 }, { count: 33 }, { count: 1.5 }, { count: '2' }, { count: null }, { n: 2 }]) {
    assert.throws(() => load(step), RangeError);
  }
});
