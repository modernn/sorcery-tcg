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
  revisionId: 'synthetic-activated-program-test',
};

function deck(seat: 'north' | 'south'): GameDeckSpec {
  return {
    atlas: [`${seat}-site-1`, `${seat}-site-2`, `${seat}-site-3`],
    avatar: `${seat}-avatar`,
    spellbook: [`${seat}-spell-1`, `${seat}-spell-2`, `${seat}-spell-3`],
  };
}

function input(
  activatedProgram: NonNullable<Extract<GameCardDefinition, { cardType: 'minion' }>['activatedProgram']>,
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
    activatedProgram,
    manaCost: 1,
    thresholds: { air: 0, earth: 1, fire: 0, water: 0 },
  };
  return { authority, cards, decks, firstSeat: 'north', seed: 77 };
}

test('activated programs are cloned at the manifest boundary', () => {
  const effects = [{ op: 'draw-card' as const }];
  const cost = [{ cost: 'tap' as const }, { amount: 2, cost: 'mana' as const }];
  const activatedProgram = { cost, limit: 'once-per-turn' as const, program: { effects } };
  const manifest = createGameManifest(input(activatedProgram));
  effects.push({ op: 'draw-card' });
  cost.pop();

  const stored = manifest.cards['north-spell-1'];
  assert.ok(stored?.cardType === 'minion');
  assert.deepEqual(stored.activatedProgram, {
    cost: [{ cost: 'tap' }, { amount: 2, cost: 'mana' }],
    limit: 'once-per-turn',
    program: { effects: [{ op: 'draw-card' }] },
  });
});

test('activated programs are admitted by Rust', async () => {
  const manifest = createGameManifest(input({
    cost: [{ cost: 'tap' }],
    program: { effects: [{ op: 'draw-card' }] },
  }));
  const client = await RustSessionClient.start();
  try {
    await client.newSession(canonicalJson(manifest));
    assert.ok((await client.legalActions('north')).length > 0);
    assert.equal(await client.verifyReplay(), true);
  } finally {
    await client.close();
  }
});

test('activated programs refuse what Rust refuses', () => {
  const program = { effects: [{ op: 'draw-card' }] };
  const refused: readonly (readonly [unknown, RegExp])[] = [
    [{ program }, /needs a cost/],
    [{ cost: [{ cost: 'sacrifice' }], program }, /must be tap, mana, break-stealth, banish-self-from-cemetery, sacrifice-self, banish-one-dead or banish-dead/],
    [{ cost: [{ cost: 'tap' }, { cost: 'tap' }], program }, /repeats a cost/],
    [{ cost: [{ amount: -1, cost: 'mana' }], program }, /from 1 to 20/],
    [{ cost: [{ amount: 1, cost: 'tap' }], program }, /unknown field/],
    [{ cost: [{ cost: 'banish-dead', element: 'fire', kind: 'site' }], program }, /must be minion/],
    [{ cost: [{ cost: 'banish-dead', element: 'ice', kind: 'minion' }], program }, /must be an element/],
    [{ cost: [{ amount: 1, cost: 'banish-dead', element: 'fire', kind: 'minion' }], program }, /unknown field/],
    [{
      cost: [{ cost: 'banish-dead', element: 'water', kind: 'minion' }],
      program: { effects: [{ amount: { banishedThreshold: 'fire' }, op: 'lose-life', who: 'opponent' }] },
    }, /does not banish/],
    [{
      cost: [{ cost: 'tap' }],
      program: { effects: [{ op: 'skip-next-untap', recipients: 'target' }] },
    }, /must be a group/],
    [{ cost: null, limit: 'once-per-turn', program }, /cost must be an array/],
    [{ limit: null, program }, /needs a cost/],
    [{ limit: 'once-per-turn', program: { ...program, note: 'x' } }, /note is unsupported/],
    [{ limit: 'once-per-turn', program: { effects: [{ op: 'win' }] } }, /op is unsupported/],
    [{ limit: 'once-per-turn', program: { effects: [{ op: 'toString' }] } }, /op is unsupported/],
    [{ limit: 'once-per-turn', program: { effects: [{ op: 'draw-card', zone: 'atlas' }] } }, /zone is unsupported/],
    [{ limit: 'once-per-turn', program: { effects: [{ op: 'tap', recipients: 'bearer' }] } }, /artifact source/],
    ...[{ kind: 'minion', withoutKeyword: 'airborne' }, { withoutKeyword: 'submerge' }].map((query) => [{
      limit: 'once-per-turn',
      program: { effects: [{ op: 'tap', recipients: { query: { area: 'source', ...query } } }] },
    }, /withoutKeyword must be submerge/] as const),
    [{ limit: 'twice', program }, /must be once-per-turn/],
    [{ condition: 'x', limit: 'once-per-turn', program }, /unknown field/],
  ];
  for (const [ability, reason] of refused) {
    assert.throws(() => createGameManifest(input(ability as Parameters<typeof input>[0])), reason);
  }
  createGameManifest(input({ cost: [{ cost: 'tap' }], limit: null, program: { effects: [{ op: 'draw-card' }] } }));
});

test('an Avatar cannot heal all of its damage, which is life', () => {
  const load = (amount: unknown, card: object) => validateCardDefinition({
    ...card,
    activatedProgram: {
      cost: [{ cost: 'tap' }], program: { effects: [{ op: 'heal-units', amount, recipients: 'source' }] },
    },
  } as unknown as GameCardDefinition, 'fixture');
  const avatar = { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 };
  const minion = {
    attack: 1, cardType: 'minion', defense: 1, manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  };
  load(2, avatar);
  load({ damage: 'recipient' }, minion);
  assert.throws(() => load({ damage: 'recipient' }, avatar), /requires a minion source/);
});

test('an ability may need several elements, disable any unit and ask who is disabled, as in Rust', () => {
  const avatar = { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 };
  const spell = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
  const load = (card: object) => validateCardDefinition(card as unknown as GameCardDefinition, 'fixture');
  const need = (affinity: string, atLeast = 2) => ({ affinity, atLeast });
  const using = (requires: unknown) => load({
    ...avatar, activatedProgram: { limit: 'once-per-turn', program: { effects: [{ op: 'draw-card' }] }, requires },
  });
  using(need('air'));
  using([need('air'), need('water')]);
  for (const [requires, reason] of [
    [[], /at least two/], [[need('air')], /at least two/], [[need('air'), need('air')], /once/],
    [[need('air'), need('ice')], /an element/], [[need('air'), need('fire', 0)], /1-20/],
    [[need('air'), ['fire', 2]], /list of objects/], ['air', /object/],
  ] as const) assert.throws(() => using(requires), reason, JSON.stringify(requires));

  const casting = (selection: unknown, effect: object) => load({
    ...spell, cardType: 'magic', effectProgram: { effects: [effect], ...(selection ? { selection } : {}) },
  });
  const disable = (recipients: unknown) => ({ duration: 'until-your-next-turn', op: 'disable', recipients });
  const unit = (extra: object = {}) => ({ kind: 'unit', relation: 'nearby', ...extra });
  const group = (extra: object) => ({ query: { area: { realm: {} }, ...extra } });
  const submerge = { op: 'submerge', recipients: 'target' };
  casting(unit(), disable('target'));
  casting(null, disable(group({})));
  casting(unit({ disabled: true, unitKind: 'minion' }), { op: 'destroy', recipients: 'target' });
  casting({ disabled: true, kind: 'minion-or-artifact', relation: 'nearby' }, submerge);
  casting(null, { op: 'tap', recipients: group({ disabled: true, kind: 'minion' }) });
  for (const [selection, effect] of [
    [unit({ unitKind: 'avatar' }), disable('target')],
    [null, disable(group({ kind: 'avatar' }))],
    [unit({ disabled: false, unitKind: 'minion' }), disable('target')],
    [unit({ disabled: true }), disable('target')],
    [{ disabled: true, kind: 'location', relation: 'nearby' }, { op: 'draw-card' }],
    [null, { op: 'tap', recipients: group({ disabled: true }) }],
    [null, { op: 'tap', recipients: group({ disabled: false, kind: 'minion' }) }],
  ] as const) assert.throws(() => casting(selection, effect), RangeError, JSON.stringify([selection, effect]));
  assert.throws(() => load({
    ...spell, attack: 1, cardType: 'minion', defense: 1,
    staticProgram: { effects: [{ amount: 1, op: 'mod-power', recipients: group({ disabled: true, kind: 'minion' }).query }] },
  }), /disabled/);
});
