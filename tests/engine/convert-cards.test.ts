import assert from 'node:assert/strict';
import { after, before, describe, it } from 'node:test';

import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { convertCard } from '../../src/commands/card-checks/convert.ts';
import type { VerifiedCard } from '../../src/commands/card-checks/generate.ts';
import { convertCards, settledExtensions } from '../../src/commands/convert-cards.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';

type Json = Readonly<Record<string, JsonValue>>;
type Row = VerifiedCard & Readonly<{ cardId: string }>;
const you = [{ term: 'you' }];
const it1 = [{ term: 'it' }];
const water = [{ term: 'site' }, { term: 'water' }];
const damage = (n: number, recipients: JsonValue): Json => ({ op: 'damage', n, recipients });
const shot = (n: number, extra: Json = {}): Json => ({ op: 'projectile', hit: [damage(n, it1)], ...extra });
const when = (event: string, who?: JsonValue): Json => ({ kind: 'triggered', trigger: [{ event, ...(who ? { who } : {}) }] });

function row(name: string, type: string, abilities: readonly JsonValue[], extra: Partial<Row> = {}): Row {
  const stats: Json = {
    minion: { attack: 1, cost: 2, defense: 3, elements: ['Fire'], rarity: 'Ordinary', subtypes: ['Mortal', 'Beast'], threshold: { fire: 1 } },
    magic: { cost: 2, elements: ['Fire'], threshold: { fire: 1 } },
    site: { elements: ['Water'], rarity: 'Elite', threshold: { water: 1 } },
    avatar: { attack: 1, defense: 1, elements: [], life: 20 },
  }[type]!;
  return { abilities, cardId: `invented-${name}`, keywords: [], name, notes: [], stats, type, ...extra };
}

/** Invented cards. Each joins parts the way no printed card is known to. */
const good: readonly (readonly [Row, Json])[] = [
  [row('plain', 'minion', [], { keywords: [{ keyword: 'airborne' }, { keyword: 'spellcaster', e: 'air' }] }), {
    airborne: true, attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, spellcaster: true,
    spellcasterElements: ['air'], subtypes: ['Beast', 'Mortal'], thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
  }],
  [row('volley', 'magic', [{
    kind: 'spell', effects: [{ control: 'repeat', n: 2, effects: [shot(4, { dir: 'same' })] }, { op: 'draw', deck: 'atlas', end: 'bottom' }],
  }]), {
    cardType: 'magic', manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: 4 }, { op: 'projectile', amount: 4 },
      { op: 'draw', zone: 'atlas', count: 1, from: 'bottom' },
    ] },
  }],
  [row('fading ray', 'magic', [{
    kind: 'spell', effects: [{
      op: 'projectile', piercing: true, hit: [{
        control: 'if', condition: { cond: 'compare', op: 'le', a: { quantity: 'step' }, b: 1 },
        effects: [{
          op: 'damage', n: { quantity: 'sub', a: 6, b: { quantity: 'step' } },
          recipients: [{ term: 'other', than: [{ term: 'caster' }] }, { term: 'it' }, { term: 'upTo', n: 1 }],
        }],
      }],
    }],
  }]), {
    cardType: 'magic', manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: [6, 5], piercing: true, optionalDamage: true },
    ] },
  }],
  [row('burst', 'magic', [{
    kind: 'spell', target: [[{ term: 'location' }, { term: 'within', n: 3, of: [{ term: 'caster' }] }]],
    effects: [damage(2, [{ term: 'enemy' }, { term: 'minion' }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'magic', manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: {
      effects: [{ op: 'damage', amount: 2, recipients: { query: { area: 'location', controller: 'enemy', kind: 'minion' } } }],
      selection: { kind: 'location', relation: { measured: 3 } },
    },
  }],
  [row('pool guard', 'minion', [
    { kind: 'static', effects: [{ op: 'modPower', n: 2, per: { quantity: 'count', of: [{ term: 'connected', via: water }, ...water] } }] },
    { ...when('endTurn', you), effects: [damage(1, [{ term: 'nearby' }, { term: 'other' }, { term: 'minion' }])] },
    { ...when('genesis'), effects: [{ op: 'draw', n: 2 }] },
    { kind: 'activated', cost: [{ cost: 'tap' }], effects: [shot(1)] },
  ]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    staticProgram: { effects: [{ op: 'mod-power', amount: 2, recipients: 'self', per: { bodyOfWater: 'source' } }] },
    atEndOfControllerTurnProgram: {
      effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'source', excludeSource: true, kind: 'minion', relation: 'nearby' } } }],
    },
    genesisProgram: { effects: [{ op: 'draw-card' }, { op: 'draw-card' }] },
    activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 1 }] } },
  }],
  [row('pond dweller', 'minion', [], {
    keywords: [{ keyword: 'waterbound' }],
    stats: { attack: 1, cost: 2, defense: 3, defenseInferred: true, elements: ['Water'], rarity: 'Elite', subtypes: ['Beast'] },
  }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['water'], manaCost: 2, subtypes: ['Beast'],
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, waterbound: true,
  }],
  [row('rich lake', 'site', [], { stats: { elements: ['Water'], rarity: 'Elite', threshold: { water: 2 } } }), {
    cardType: 'site', elements: ['water'], siteAffinity: { air: 0, earth: 0, fire: 0, water: 2 },
  }],
  [row('quake', 'site', [{
    ...when('genesis'), target: [[{ term: 'site' }, { term: 'adjacent' }]],
    effects: [damage(3, [{ term: 'enemy' }, { term: 'minion' }, { term: 'atop', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'site', elements: ['water'], genesisProgram: {
      effects: [{ op: 'damage', amount: 3, recipients: { query: { area: 'location', controller: 'enemy', kind: 'minion' } } }],
      selection: { kind: 'site', relation: 'adjacent' },
    },
  }],
  [row('host', 'avatar', [{
    kind: 'activated', cost: [{ cost: 'tap' }], effects: [{ control: 'choose', n: 1, modes: [[{ op: 'draw', deck: 'atlas' }], [
      { op: 'playSite', recipients: [{ term: 'n', n: 1 }, { term: 'mine' }, { term: 'site' }, { term: 'zone', z: 'hand' }] },
    ]] }],
  }]), { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 }],
];

const bad: readonly (readonly [string, Row, RegExp])[] = [
  ['a note', row('x', 'minion', [], { notes: ['read me'] }), /note/u],
  ['open points', row('x', 'minion', [], { provenance: { openPoints: ['?'] } }), /open points/u],
  ['an unknown row field', { ...row('x', 'minion', []), lost: 'text' } as Row, /unknown field/u],
  ['an unknown keyword', row('x', 'minion', [], { keywords: [{ keyword: 'sparkling' }] }), /keyword sparkling/u],
  ['a blank number', row('x', 'magic', [], { stats: { cost: null, threshold: {} } }), /cost is blank/u],
  ['an unknown effect', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'draw' }, { op: 'sing' }] }]), /"sing"/u],
  ['every one written as 99', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'draw', n: 99 }] }]), /not a plain number/u],
  ['a target nothing uses', row('x', 'magic', [{ kind: 'spell', target: [[{ term: 'minion' }]], effects: [{ op: 'draw' }] }]), /do not use/u],
  ['a target limited to enemies', row('x', 'magic', [
    { kind: 'spell', target: [[{ term: 'enemy' }, { term: 'minion' }]], effects: [damage(1, [{ term: 'target' }])] }]), /whose unit/u],
  ['a trigger a site has no program for', row('x', 'site', [{ ...when('endTurn', you), effects: [{ op: 'draw' }] }]), /how a site/u],
  ['units at a targeted site, which may be under it', row('x', 'site', [{
    ...when('genesis'), target: [[{ term: 'site' }, { term: 'nearby' }]],
    effects: [damage(1, [{ term: 'minion' }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), /where its target is/u],
  ['two abilities for one place', row('x', 'minion', [
    { ...when('genesis'), effects: [{ op: 'draw' }] }, { ...when('genesis'), effects: [shot(1)] }]), /a second genesisProgram/u],
  ['an unsettled extension', row('x', 'avatar', [{ kind: 'extension', shape: 'later', file: 'f' }]), /extension later/u],
  ['an artifact', row('x', 'artifact', [], { stats: {} }), /artifacts/u],
];

/** Every copy of a value with one unknown field added to one of its objects. */
function* spoiled(value: JsonValue): Generator<JsonValue> {
  if (typeof value !== 'object' || value === null) return;
  if (Array.isArray(value)) {
    for (const [index, item] of value.entries()) for (const next of spoiled(item as JsonValue)) yield value.with(index, next) as JsonValue;
    return;
  }
  yield { ...value, unheardOf: true };
  for (const [key, item] of Object.entries(value)) for (const next of spoiled(item)) yield { ...value, [key]: next };
}

void describe('converting checked translations to engine data', () => {
  let client: RustSessionClient;
  before(async () => { client = await RustSessionClient.start(); });
  after(async () => { await client.close(); });

  for (const [card, facts] of good) {
    void it(`converts ${card.name}, and the engine takes it`, async () => {
      assert.deepEqual(convertCard(card), { card: card.name, facts, status: 'converted' });
      assert.deepEqual(await convertCards(client, [card], {}), { cards: [{ cardId: card.cardId, facts, name: card.name }], refused: [] });
    });
    void it(`refuses ${card.name} with an unknown detail anywhere`, () => {
      for (const part of ['abilities', 'keywords'] as const) {
        for (const next of spoiled(card[part])) {
          assert.equal(convertCard({ ...card, [part]: next }).status, 'refused', JSON.stringify(next));
        }
      }
    });
  }
  for (const [what, card, reason] of bad) {
    void it(`refuses ${what}`, () => {
      const result = convertCard(card);
      assert.ok(result.status === 'refused');
      assert.match(result.reasons.join('\n'), reason);
    });
  }

  void it('names every missing part, not only the first', () => {
    const result = convertCard(row('x', 'magic', [
      { kind: 'spell', effects: [{ op: 'sing' }, { op: 'dance' }] }], { keywords: [{ keyword: 'sparkling' }] }));
    assert.ok(result.status === 'refused');
    assert.match(result.reasons.join('\n'), /sparkling[^]*"sing"[^]*"dance"/u);
  });

  void it('refuses what the engine will not load', async () => {
    const card = row('double', 'minion', [{ ...when('deathrite'), effects: [
      damage(1, [{ term: 'here' }, { term: 'unit' }]), damage(1, [{ term: 'here' }, { term: 'unit' }])] }]);
    assert.equal(convertCard(card).status, 'converted');
    const { cards, refused } = await convertCards(client, [card], {});
    assert.deepEqual(cards, []);
    assert.match(refused[0]!.reasons[0]!, /engine refuses/u);
  });

  void it('refuses a site program the engine has not settled', async () => {
    const { refused } = await convertCards(client, [row('x', 'site', [{ ...when('genesis'), effects: [{ op: 'draw' }] }])], {});
    assert.match(refused[0]!.reasons[0]!, /engine refuses/u);
  });

  void it('uses only extensions with nothing left open', () => {
    const shape = { activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'draw-card' }] } } };
    const extensions = settledExtensions({ shapes: { done: { open: [], shape }, later: { open: ['?'], shape } } });
    assert.deepEqual(extensions, { done: shape });
    const card = row('x', 'avatar', [{ kind: 'extension', shape: 'done', file: 'f' }], { provenance: { unsettledClauses: ['decided since'] } });
    const result = convertCard(card, extensions);
    assert.ok(result.status === 'converted');
    assert.deepEqual(result.facts.activatedProgram, shape.activatedProgram);
  });

  void it('adds the direction that a supplied shot leaves unsaid', async () => {
    const shape = (effects: readonly Json[]): Json => ({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects } } });
    const shoot = { op: 'projectile', amount: 1, element: 'air' };
    const card = row('x', 'avatar', [{ kind: 'extension', shape: 'aim', file: 'f' }]);
    const { cards } = await convertCards(client, [card], { aim: shape([{ op: 'draw-card' }, shoot]) });
    assert.deepEqual(cards[0]?.facts.activatedProgram,
      shape([{ op: 'draw-card' }, { op: 'choose-direction' }, shoot]).activatedProgram);
  });
});
