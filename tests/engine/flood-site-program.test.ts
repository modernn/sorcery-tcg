import assert from 'node:assert/strict';
import test from 'node:test';
import { canonicalJson } from '../../src/authority/canonical-json.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';
import {
  createGameManifest,
  type GameCardDefinition,
  type GameManifestInput,
} from '../../src/engine/game.ts';

const choice = { area: 'near-source-body-of-water', op: 'choose-site' };
const flood = { duration: 'until-used-again', op: 'flood-site', site: 'chosen' };
const bind = {
  id: 1,
  op: 'bind-unit-set',
  query: { area: 'chosen-site', kind: 'minion', withoutKeyword: 'submerge' },
};
const ability = (effects: readonly object[]): object => ({
  activatedProgram: { limit: 'once-per-turn', program: { effects } },
});

function input(avatar: object, spell: object = {}): GameManifestInput {
  const deck = {
    atlas: ['site', 'site', 'site'],
    avatar: 'avatar',
    spellbook: ['spell', 'spell', 'spell'],
  };
  return {
    authority: {
      contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111',
      mode: 'synthetic',
      revisionId: 'synthetic-flood-site-program-test',
    },
    cards: {
      avatar: {
        attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20, ...avatar,
      } as GameCardDefinition,
      site: { cardType: 'site', elements: ['water'] },
      spell: {
        attack: 1,
        cardType: 'minion',
        defense: 1,
        manaCost: 1,
        thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
        ...spell,
      } as GameCardDefinition,
    },
    decks: { north: deck, south: deck },
    firstSeat: 'north',
    seed: 1,
  };
}

test('an avatar that chooses and floods a site loads in Rust', async () => {
  const effects = [choice, flood, bind, { op: 'tap', recipients: { bound: 1 } }];
  const manifest = createGameManifest(input(ability(effects)));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('site choices and floods are refused as strictly as in Rust', () => {
  const refused: readonly (readonly [readonly object[], RegExp])[] = [
    [[flood], /requires an earlier choose-site/],
    [[bind, choice], /requires an earlier choose-site/],
    [[{ ...choice, area: 'realm' }], /area is unsupported/],
    [[{ ...choice, extra: 1 }], /extra/],
    [[choice, { ...flood, duration: 'forever' }], /duration is unsupported/],
    [[choice, { ...flood, site: 'source' }], /site is unsupported/],
    [[choice, { ...flood, extra: 1 }], /extra/],
    [[choice, { ...bind, query: { ...bind.query, relation: 'nearby' } }], /cannot use a relation/],
  ];
  for (const [effects, message] of refused) {
    assert.throws(
      () => createGameManifest(input(ability(effects))), message, JSON.stringify(effects));
  }
  const program = { effects: [choice, { ...flood, duration: 'this-turn' }] };
  for (const field of ['genesisProgram', 'atEndOfControllerTurnProgram', 'atStartOfControllerTurnProgram', 'deathriteProgram']) {
    assert.throws(() => createGameManifest(input({}, { [field]: program })), /choose-site|flood-site/, field);
  }
  assert.throws(() => createGameManifest(input({}, ability([choice, flood]))), /avatar source/);
});

test('a site carries only a free ability that chooses and floods', async () => {
  const near = { ...choice, area: 'adjacent-to-source' };
  const brief = { ...flood, duration: 'this-turn' };
  const withSite = (program: object): GameManifestInput => {
    const base = input({});
    return { ...base, cards: { ...base.cards, site: {
      cardType: 'site', elements: ['water'], ...program } as GameCardDefinition } };
  };
  const free = ability([near, brief]) as { activatedProgram: object };
  const manifest = createGameManifest(withSite(free));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
  const costs = [
    { cost: 'tap' }, { amount: 1, cost: 'mana' },
    { cost: 'banish-dead', element: 'fire', kind: 'minion' },
  ];
  for (const cost of costs) {
    assert.throws(() => createGameManifest(withSite(
      { activatedProgram: { ...free.activatedProgram, cost: [cost] } })), /cost is unsupported/);
  }
  assert.throws(() => createGameManifest(withSite(ability([near, flood]))), /avatar source/);
  assert.throws(() => createGameManifest(withSite(ability([{ op: 'draw-card' }]))), /is unsupported/);
  assert.throws(() => createGameManifest(withSite({ activatedProgram: { program: {
    effects: [near, brief] } } })), /needs a cost or/);
});

test('a site may sacrifice itself to damage the units at nearby sites', async () => {
  const blast = (query: object = {}) => ({
    amount: 3, op: 'damage', recipients: { query: { area: 'sites-near-source', ...query } },
  });
  const eruption = {
    cost: [{ cost: 'sacrifice-self' }],
    program: { effects: [blast()] },
    requires: { affinity: 'fire', atLeast: 3 },
  };
  const withSite = (program: object): GameManifestInput => {
    const base = input({});
    return { ...base, cards: { ...base.cards, site: {
      activatedProgram: { ...eruption, ...program }, cardType: 'site', elements: ['fire'],
    } as GameCardDefinition } };
  };
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(createGameManifest(withSite({}))));
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
  const refused: readonly (readonly [object, RegExp])[] = [
    [{ cost: [] }, /needs a cost or/],
    [{ cost: [{ cost: 'sacrifice-self' }, { cost: 'sacrifice-self' }] }, /repeats a cost/],
    [{ cost: [{ cost: 'sacrifice-self' }, { cost: 'tap' }] }, /cost is unsupported/],
    [{ cost: [{ cost: 'sacrifice-self', kind: 'site' }] }, /unknown field/],
    [{ requires: { affinity: 'fire', atLeast: 0 } }, /atLeast must be/],
    [{ requires: { affinity: 'wood', atLeast: 3 } }, /affinity must be/],
    [{ requires: { ...eruption.requires, extra: 1 } }, /unknown field/],
    [{ program: { effects: [choice, { ...flood, duration: 'this-turn' }] } }, /is unsupported/],
    ...[-1, 0, 1.5, 256].map((amount) =>
      [{ program: { effects: [{ ...blast(), amount }] } }, /amount must be/] as const),
    [{ program: { effects: [blast({ kind: 'artifact' })] } }, /kind is unsupported/],
    [{ program: { effects: [blast({ relation: 'nearby' })] } }, /cannot use a relation/],
    [{ program: { effects: [blast({ area: 'source' })] } }, /is unsupported/],
    [{ program: { effects: [blast({ kind: 'minion', subtype: 'Beast' })] } }, /is unsupported/],
  ];
  for (const [program, message] of refused) {
    assert.throws(() => createGameManifest(withSite(program)), message, JSON.stringify(program));
  }
  assert.throws(() => createGameManifest(input({}, { activatedProgram: eruption })), /only on sites/);
  assert.throws(() => createGameManifest(input({}, { activatedProgram: {
    cost: [{ cost: 'tap' }], program: eruption.program } })), /sites-near-source/);
});

test('a skipped untap names a group of minions, as strictly as in Rust', () => {
  const skip = (step: object = {}) => ({
    op: 'skip-next-untap', recipients: { query: { area: 'chosen-site', kind: 'minion' } }, ...step,
  });
  createGameManifest(input(ability([choice, flood, skip()])));
  assert.throws(() => createGameManifest(input(ability([choice, flood, bind, bind]))), /repeats/);
  createGameManifest(input(ability([choice, flood, bind, skip({ recipients: { bound: 1 } })])));
  for (const step of [
    { recipients: undefined }, { recipients: 'chosen' }, { recipients: { bound: 2 } },
    { recipients: { query: { area: 'chosen-site' } } },
    { recipients: { query: { area: 'chosen-site', kind: 'avatar' } } },
    { recipients: { query: { area: 'everywhere', kind: 'minion' } } },
    { recipients: { query: { area: { realm: { region: 'sky' } }, kind: 'minion' } } },
    { recipients: { query: { area: 'chosen-site', kind: 'minion', controller: 'mine' } } },
    { recipients: { query: { area: 'chosen-site', kind: 'minion', color: 'red' } } },
    { recipients: { query: { area: 'chosen-site', kind: 'minion', relation: { measured: 0 } } } },
    { recipients: { query: { area: 'chosen-site', kind: 'minion', excludeSource: null } } },
  ]) {
    assert.throws(() => createGameManifest(input(ability([choice, flood, bind, skip(step)]))),
      /recipients/, JSON.stringify(step));
  }
});

test('a card that asks for the elements of others needs them listed', () => {
  const banishing = {
    activatedProgram: {
      cost: [{ cost: 'banish-dead', element: 'fire', kind: 'minion' }],
      program: { effects: [{ op: 'draw-card' }] },
    },
  };
  const replacing = { staticProgram: { effects: [{
    from: { element: 'fire' }, op: 'replace-damage', recipients: 'self',
    with: { amount: 1, duration: 'this-turn', gain: 'power' },
  }] } };
  const fire = { thresholds: { air: 0, earth: 0, fire: 1, water: 0 } };
  for (const [avatar, spell] of [[banishing, {}], [{}, replacing]] as const) {
    assert.throws(() => createGameManifest(input(avatar, spell)), /list its elements/);
    createGameManifest(input(avatar, { ...spell, elements: [] }));
    createGameManifest(input(avatar, { ...spell, ...fire }));
  }
  assert.throws(() => createGameManifest(input(banishing, {
    elements: [], thresholds: { air: 21, earth: 0, fire: 0, water: 0 },
  })), /at most 20/);
});
