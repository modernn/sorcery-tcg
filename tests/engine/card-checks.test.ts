import assert from 'node:assert/strict';
import { after, before, describe, it } from 'node:test';

import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { compare, runScenario } from '../../src/commands/card-checks/check.ts';
import {
  calculate, generateChecks, matches, templateSchema, type Template, type VerifiedCard,
} from '../../src/commands/card-checks/generate.ts';
import { scenarioSchema } from '../../src/commands/card-checks/scenario.ts';
import { cardStatus, checkCard } from '../../src/commands/run-card-checks.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';

type Json = Readonly<Record<string, JsonValue>>;
const NONE = { air: 0, earth: 0, fire: 0, water: 0 };
const minion = (extra: Json = {}): Json =>
  ({ attack: 1, cardType: 'minion', defense: 3, manaCost: 0, summonToAnySite: true, thresholds: NONE, ...extra });
const source = { author: 'test', rules: ['invented'] };

/** Invented rules for invented cards: enough to join an entry with two effects. */
const templates: readonly Template[] = templateSchema.array().parse([
  {
    ...source, kind: 'entry', name: 'cast', match: { type: 'magic', ability: { kind: 'spell' } },
    places: { here: 'C4', adjacent: 'C3', diagonal: 'B3', far: 'C2' },
    hand: ['subject'], move: { act: 'play', card: 'subject' },
    then: {
      'north.mana': { by: '=-cost' }, 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' },
    },
    nearMisses: [
      { variant: 'one mana short', mana: '=cost-1', expect: 'refused' },
      { variant: 'no fire', affinity: {}, expect: 'refused' },
    ],
  },
  {
    ...source, kind: 'entry', name: 'enter', match: { type: 'minion', ability: null },
    places: { here: 'C4' }, hand: ['subject'], move: { act: 'play', card: 'subject', at: '@here' },
    then: { 'north.mana': { by: '=-cost' }, 'north.hand-spells': { by: -1 }, 'subject.zone': { to: 'realm' }, 'subject.at': { to: '@here' } },
    nearMisses: [{ variant: 'one mana short', mana: '=cost-1', expect: 'refused' }],
  },
  {
    ...source, kind: 'effect', name: 'damage', match: {
      target: [{ term: 'minion' }, { term: 'nearby' }], effect: { op: 'damage', n: '$n', recipients: [{ term: 'it' }] },
    },
    cards: { foe: minion({ defense: 9 }), bystander: minion({ defense: 9 }) },
    realm: [{ name: 'foe', seat: 'south', at: '@adjacent' }, { name: 'bystander', seat: 'south', at: '@adjacent' }],
    picks: ['foe'], then: { 'foe.damage': { to: '=n' } },
    nearMisses: [{
      variant: 'too far away', realm: [{ name: 'foe', seat: 'south', at: '@far' }], cards: { foe: minion({ defense: 9 }) }, expect: 'refused',
    }],
  },
  {
    ...source, kind: 'effect', name: 'draw', match: { effect: { op: 'draw', n: '$n' } },
    then: { 'north.hand-spells': { by: '=n' }, 'north.spellbook': { by: '=-n' } },
  },
]);
const target = [{ term: 'nearby' }, { term: 'minion' }];
const spell: VerifiedCard = {
  name: 'Invented Spark', type: 'magic', stats: { cost: 2, threshold: { ...NONE, fire: 1 } }, keywords: [],
  abilities: [{ kind: 'spell', target, effects: [{ op: 'damage', n: 2, recipients: [{ term: 'it' }] }, { op: 'draw', n: 1 }] }],
};
const spark = (amount: number): Json => ({
  cardType: 'magic', manaCost: 2, thresholds: { ...NONE, fire: 1 },
  effectProgram: {
    selection: { kind: 'unit', unitKind: 'minion', relation: 'nearby' },
    effects: [{ op: 'damage', recipients: 'target', amount }, { op: 'draw', zone: 'spellbook', count: 1 }],
  },
});

describe('card check templates', () => {
  it('should match exactly, in any selector order', () => {
    const found = {};
    assert.equal(matches({ op: 'damage', n: '$n' }, { op: 'damage', n: 3 }, found), true);
    assert.deepEqual(found, { n: 3 });
    assert.equal(matches({ op: 'damage', n: '$n' }, { op: 'damage', n: 3, by: 'x' }, {}), false);
    assert.equal(matches([{ term: 'a' }, { term: 'b' }], [{ term: 'b' }, { term: 'a' }], {}), true);
    assert.equal(matches([{ term: 'a' }, { term: 'b' }], [{ term: 'a' }, { term: 'a' }], {}), false);
  });

  it('should calculate sums and refuse anything else', () => {
    assert.equal(calculate('-cost', { cost: 4 }), -4);
    assert.equal(calculate('n+1-cost', { cost: 4, n: 2 }), -1);
    assert.equal(calculate('cost|3', { cost: 5 }), 5);
    assert.equal(calculate('cost|3', { cost: 1 }), 3);
    assert.throws(() => calculate('missing', {}));
  });

  it('should report every part without a template as a gap', () => {
    const { gaps, scenarios } = generateChecks({
      ...spell, keywords: [{ keyword: 'charge' }], abilities: [{ kind: 'spell', effects: [{ op: 'heal', n: 2 }] }],
    }, templates);
    assert.equal(scenarios.length, 0);
    assert.equal(gaps.length, 2);
    assert.equal(cardStatus([], gaps), 'incomplete');
  });

  it('should pick keyword boards by the other keywords of the card', () => {
    const board = (name: string, extra: Readonly<Record<string, readonly string[]>>) => templateSchema.parse({
      name, kind: 'scene', author: 'test', rules: ['invented'], match: { keyword: { keyword: 'charge' }, ...extra },
      scenes: [{
        variant: 'waits', cards: {}, mana: 1, realm: [{ name: 'subject', seat: 'north', at: 'C4' }],
        when: [{ act: 'end-turn' }], then: { 'game.turn': { to: 'south' } },
      }],
    });
    const boards = [board('hidden', { with: ['stealth'] }), board('seen', { without: ['stealth'] })];
    const used = (keywords: readonly string[]) => generateChecks(
      { ...spell, abilities: [], keywords: keywords.map((keyword) => ({ keyword })) }, boards);
    assert.deepEqual(used(['charge']).templates, ['seen'], JSON.stringify(used(['charge']).gaps));
    assert.deepEqual(used(['charge', 'stealth']).templates, ['hidden'], JSON.stringify(used(['charge', 'stealth']).gaps));
    assert.deepEqual(used(['charge', 'airborne']).templates, ['seen'], JSON.stringify(used(['charge', 'airborne']).gaps));
  });

  it('should refuse to guess when two effects change the same card', () => {
    const effects = [{ op: 'damage', n: 1, recipients: [{ term: 'it' }] }, { op: 'damage', n: 2, recipients: [{ term: 'it' }] }];
    const { gaps, scenarios } = generateChecks({ ...spell, abilities: [{ kind: 'spell', target, effects }] }, templates);
    assert.equal(scenarios.length, 0);
    assert.match(gaps[0]!, /both change foe\.damage/u);
  });

  it('should fail on a change nobody predicted', () => {
    assert.deepEqual(compare({ 'a.damage': 0, 'b.damage': 0 }, { 'a.damage': 1, 'b.damage': 0 }, { 'a.damage': { by: 1 } }), []);
    assert.equal(compare({ 'a.damage': 0, 'b.damage': 0 }, { 'a.damage': 1, 'b.damage': 1 }, { 'a.damage': { by: 1 } }).length, 1);
    assert.equal(compare({ 'a.damage': 0 }, { 'a.damage': 0 }, { 'a.damage': { by: 1 } }).length, 1);
  });
});

describe('card checks against the engine', () => {
  let client: RustSessionClient;
  before(async () => { client = await RustSessionClient.start(); });
  after(async () => { await client.close(); });
  const start = () => RustSessionClient.start();

  it('should pass a card whose engine data matches its card data', async () => {
    const report = await checkCard(start, spell, templates, spark(2));
    assert.deepEqual(report.results.flatMap(({ id, problems }) => problems.map((problem) => `${id}: ${problem}`)), []);
    assert.equal(report.results.length, 5);
    assert.equal(report.status, 'pass');
  });

  it('should fail when the engine data has the wrong amount, cost or reach', async () => {
    const wrong = [
      spark(3),
      { ...spark(2), manaCost: 1 },
      { ...spark(2), effectProgram: { ...spark(2).effectProgram as Json, selection: { kind: 'unit', unitKind: 'minion', relation: 'anywhere' } } },
    ];
    for (const definition of wrong) {
      const { status } = await checkCard(start, spell, templates, definition);
      assert.equal(status, 'fail');
    }
  });

  it('should name the card and step behind a wrong result', async () => {
    const { results } = await checkCard(start, spell, templates, spark(3));
    const problems = results.flatMap(({ problems: found }) => found).filter((problem) => problem.startsWith('foe.damage'));
    assert.ok(problems.length > 0);
    for (const problem of problems) assert.match(problem, /expected 2, got 3.*Changed by: subject's .*step 1 \(damage\)$/u);
  });

  it('should give a one-mana board its element, and pick a direction by name', async () => {
    const shot: Json = {
      cardType: 'magic', manaCost: 1, thresholds: { ...NONE, fire: 1 },
      effectProgram: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 2 }] },
    };
    const result = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'aimed', pieces: ['aimed'], variant: 'works', provenance: source, subject: 'subject', mana: 1, affinity: { fire: 1 },
      cards: { foe: minion({ defense: 9 }) }, realm: [{ name: 'foe', seat: 'south', at: 'C1' }], hand: ['subject'],
      when: [{ act: 'play', card: 'subject', picks: ['direction:north'] }],
      then: { 'north.mana': { by: -1 }, 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' } },
    }), shot);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should bring in a card last when it acts at the end of the turn', async () => {
    const result = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'late', pieces: ['late'], variant: 'works', provenance: source, subject: 'subject', mana: 2,
      cards: { foe: minion({ defense: 9 }) }, realm: [{ name: 'foe', seat: 'south', at: 'C4' }, { name: 'subject', seat: 'north', at: 'C4' }],
      // Damage on minions heals as the turn ends, so the avatar here shows the hit.
      when: [{ act: 'end-turn' }],
      then: { 'north.life': { by: -1 }, 'north.mana': { to: 0 }, 'south.mana': { to: 1 }, 'game.turn': { to: 'south' } },
    }), minion({ atEndOfControllerTurnProgram: { effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'source', excludeSource: true } } }] } }));
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  const scene = (extra: Json): ReturnType<typeof scenarioSchema.parse> => scenarioSchema.parse({
    version: 1, id: 'scene', pieces: ['scene'], variant: 'works', provenance: source, subject: 'subject', mana: 2, cards: {}, ...extra,
  });
  const quake: Json = {
    cardType: 'site', elements: [], genesisProgram: {
      selection: { kind: 'site', relation: 'nearby' },
      effects: [{ op: 'damage', amount: 2, recipients: { query: { area: 'location', kind: 'minion' } } }],
    },
  };
  const playsSite = { 'north-avatar.tapped': { to: true }, 'north.hand-sites': { by: -1 }, 'north.mana': { by: 1 }, 'subject.zone': { to: 'realm' }, 'subject.at': { to: 'C3' } };

  it('should pick a site by its name, and Rubble by its cell', async () => {
    const foe = { cards: { foe: minion({ defense: 9 }), yard: { cardType: 'site', elements: [] } }, hand: ['subject'], clear: ['C3'] };
    const named = scene({
      ...foe, realm: [{ name: 'yard', seat: 'north', at: 'B4' }, { name: 'foe', seat: 'south', at: 'B4' }],
      when: [{ act: 'play', card: 'subject', at: 'C3', picks: ['yard'] }], then: { ...playsSite, 'foe.damage': { to: 2 } },
    });
    const rubble = scene({
      cards: { foe: minion({ defense: 9 }) }, hand: ['subject'], clear: ['C3'], rubble: ['B4'], realm: [{ name: 'foe', seat: 'south', at: 'B4' }],
      when: [{ act: 'play', card: 'subject', at: 'C3', picks: ['B4'] }], then: { ...playsSite, 'foe.damage': { to: 2 } },
    });
    for (const scenario of [named, rubble]) {
      const result = await runScenario(client, scenario, quake);
      assert.deepEqual([result.status, result.problems], ['pass', []]);
    }
  });

  it('should know who attacks, and say what a unit was given', async () => {
    const attack = await runScenario(client, scene({
      realm: [{ name: 'subject', seat: 'north', at: 'C4' }, { name: 'foe', seat: 'south', at: 'C3' }], cards: { foe: minion({ defense: 9, attack: 0 }) },
      when: [{ act: 'move', card: 'subject', at: 'C3' }, { act: 'attack', card: 'subject', picks: ['foe'] }],
      then: { 'subject.at': { to: 'C3' }, 'subject.tapped': { to: true }, 'foe.damage': { to: 1 } },
    }), minion());
    assert.ok(!attack.problems.some((problem) => problem.includes('not available')), attack.problems.join('\n'));

    const gift: Json = {
      cardType: 'magic', manaCost: 0, thresholds: NONE, effectProgram: { effects: [
        { op: 'choose-unit', relation: 'anywhere', alliedOnly: true }, { op: 'grant', recipients: 'chosen', modifier: 'movement', amount: 1, duration: 'this-turn' },
      ] },
    };
    const given = await runScenario(client, scene({
      cards: { friend: minion() }, realm: [{ name: 'friend', seat: 'north', at: 'C4' }], hand: ['subject'],
      when: [{ act: 'play', card: 'subject', picks: ['friend'] }],
      then: { 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' }, 'friend.granted': { to: ['movement 1'] } },
    }), gift);
    assert.deepEqual([given.status, given.problems], ['pass', []]);
  });

  it('should answer the second question about one pick', async () => {
    const ray: Json = {
      cardType: 'magic', manaCost: 0, thresholds: NONE,
      effectProgram: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: [4, 3], piercing: true, optionalDamage: true }] },
    };
    const result = await runScenario(client, scene({
      cards: { foe: minion({ defense: 9 }), other: minion({ defense: 9 }) }, hand: ['subject'],
      realm: [{ name: 'foe', seat: 'south', at: 'C3' }, { name: 'other', seat: 'south', at: 'C3' }],
      when: [{ act: 'play', card: 'subject', picks: ['direction:south', 'foe'] }],
      then: { 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' }, 'foe.damage': { to: 3 } },
    }), ray);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should check a card that is nowhere on the board', async () => {
    const result = await runScenario(client, scene({ refuses: [{ act: 'play', card: 'subject' }] }), quake);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should keep south off the cells north needs', async () => {
    const result = await runScenario(client, scene({
      mana: 3, cards: { near: minion(), far: minion(), foe: minion() },
      realm: [{ name: 'near', seat: 'north', at: 'C3' }, { name: 'far', seat: 'north', at: 'C2' }, { name: 'foe', seat: 'south', at: 'C3' }],
      hand: ['subject'], refuses: [{ act: 'play', card: 'subject', at: 'C2' }],
    }), quake);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should count named sites towards affinity', async () => {
    const lake = { cardType: 'site', elements: ['water'] };
    const board = { cards: { lake, pond: lake }, realm: [{ name: 'lake', seat: 'north', at: 'C4' }, { name: 'pond', seat: 'north', at: 'C3' }] };
    // Two of three sites give water, so three water is one too many.
    const spellFor = (water: number): Json => ({ cardType: 'magic', manaCost: 0, thresholds: { ...NONE, water }, effectProgram: { effects: [{ op: 'draw-card' }] } });
    const cast = [{ act: 'play', card: 'subject' }];
    for (const [water, moves] of [[2, { offers: cast }], [3, { refuses: cast }]] as const) {
      const result = await runScenario(client, scene({ ...board, mana: 3, affinity: { water: 2 }, hand: ['subject'], ...moves }), spellFor(water));
      assert.deepEqual([result.status, result.problems], ['pass', []]);
    }
    const full = await runScenario(client, scene({ ...board, mana: 2, affinity: { fire: 1 }, hand: ['subject'], offers: cast }), spellFor(0));
    assert.equal(full.status, 'not-checked');
    assert.match(full.problems.join(), /room for 0/u);
  });

  it('should give a blank site two elements, and keep room for it beside named sites', async () => {
    const lake = { cardType: 'site', elements: ['water'] };
    const both: Json = { cardType: 'magic', manaCost: 0, thresholds: { ...NONE, air: 1, fire: 1, water: 2 }, effectProgram: { effects: [{ op: 'draw-card' }] } };
    const result = await runScenario(client, scene({
      cards: { lake, pond: lake }, realm: [{ name: 'lake', seat: 'north', at: 'C3' }, { name: 'pond', seat: 'north', at: 'B3' }],
      mana: 3, affinity: { water: 2, fire: 1, air: 1 }, hand: ['subject'], offers: [{ act: 'play', card: 'subject' }],
    }), both);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should follow an aura that moves, and refuse where it has been', async () => {
    const aura = { atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent: 3, cardType: 'aura', manaCost: 0, thresholds: NONE };
    const ground = { cardType: 'site', elements: [] };
    const board = (back: string): Json => ({
      mana: 4, hand: ['subject'], cards: { west: ground, end: ground, side: ground },
      realm: [{ name: 'west', seat: 'north', at: 'B4' }, { name: 'end', seat: 'north', at: 'A4' }, { name: 'side', seat: 'north', at: 'B3' }], when: [
        { act: 'play', card: 'subject', at: 'C4', picks: ['C4'] }, { act: 'end-turn' },
        { act: 'choose', picks: ['B4'], refuses: [{ act: 'choose', picks: ['D3'] }] },
        { act: 'draw', picks: ['zone:atlas'] }, { act: 'end-turn' },
        { act: 'choose', picks: ['A4'], refuses: [{ act: 'choose', picks: [back] }] },
      ],
      then: { 'subject.zone': { to: 'realm' }, 'subject.at': { to: 'A4' } },
    });
    const right = await runScenario(client, scene(board('C4')), aura);
    assert.deepEqual(right.problems.filter((problem) => /subject|refused|available/u.test(problem)), []);
    const wrong = await runScenario(client, scene(board('B3')), aura);
    assert.match(wrong.problems.join(), /should be refused before .*B3/u);
  });

  it('should bring in last a card that asks something at the end of the turn', async () => {
    const card = minion({ attack: 1, atEndOfControllerTurnProgram: {
      selection: { kind: 'unit', relation: 'adjacent' }, optionalSelection: true, effects: [
        { op: 'if', condition: { 'target-declared': true }, then: 1 }, { op: 'strike', striker: 'source', recipients: 'target' },
      ],
    } });
    const result = await runScenario(client, scene({
      cards: { foe: minion({ defense: 1 }) }, realm: [{ name: 'subject', seat: 'north', at: 'C4' }, { name: 'foe', seat: 'south', at: 'C3' }],
      when: [{ act: 'end-turn' }, { act: 'choose', card: 'subject', picks: ['foe'] }],
      then: { 'foe.zone': { to: 'cemetery' }, 'game.turn': { to: 'south' } },
    }), card);
    assert.deepEqual(result.problems.filter((problem) => /foe|available|asks/u.test(problem)), []);
    assert.notEqual(result.status, 'not-checked');
  });

  it('should tell a yes from a no to an optional part', async () => {
    const card = minion({ genesisProgram: { effects: [{ op: 'may', then: 1 }, { op: 'draw', zone: 'spellbook', count: 1 }] } });
    const played = { 'subject.zone': { to: 'realm' }, 'subject.at': { to: 'C4' }, 'subject.region': { to: 'surface' } };
    for (const [answer, drawn] of [[{ act: 'choose', card: 'subject' }, 1], [{ act: 'decline' }, 0]] as const) {
      const result = await runScenario(client, scene({
        hand: ['subject'], when: [{ act: 'play', card: 'subject', at: 'C4' }, answer],
        then: { ...played, ...(drawn === 1 ? { 'north.spellbook': { by: -1 } } : { 'north.hand-spells': { by: -1 } }) },
      }), card);
      assert.deepEqual(result.problems.filter((problem) => /north\.|asks|available/u.test(problem)), []);
    }
  });

  it('should start with a card in play that would ask for a target as it enters', async () => {
    const card = minion({ attack: 5, defense: 5, genesisProgram: {
      selection: { kind: 'unit', relation: 'anywhere', unitKind: 'minion' }, effects: [{ op: 'damage', amount: 1, recipients: 'target' }],
    } });
    const result = await runScenario(client, scene({
      mana: 3, cards: { foe: minion(), friend: minion() },
      realm: [{ name: 'foe', seat: 'south', at: 'C1' }, { name: 'friend', seat: 'north', at: 'C4' }, { name: 'subject', seat: 'north', at: 'C3' }],
      hand: [], offers: [{ act: 'move', card: 'subject', at: 'C4' }],
    }), card);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should start with a card in play that hits someone as it enters, whoever is there', async () => {
    const hits = (damage: number): Json => minion({ defense: 5, genesisProgram: {
      selection: { kind: 'unit', relation: 'nearby' }, effects: [{ op: 'damage', amount: damage, recipients: 'target' }],
    } });
    const board = scene({
      mana: 3, cards: { foe: minion() }, realm: [{ name: 'foe', seat: 'south', at: 'C1' }, { name: 'subject', seat: 'north', at: 'C3' }],
      hand: [], when: [{ act: 'move', card: 'subject', at: 'C4' }], then: { 'subject.at': { to: 'C4' }, 'subject.tapped': { to: true } },
    });
    const result = await runScenario(client, board, hits(3));
    assert.deepEqual([result.status, result.problems], ['pass', []]);
    const deadly = await runScenario(client, board, hits(17));
    assert.equal(deadly.status, 'not-checked');
    assert.match(deadly.problems.join(), /entering left an avatar changed/u);
  });

  it('should take any listed result of something random, and miss none', async () => {
    const bolt: Json = { cardType: 'magic', damageRandomUnitAtLocation: 2, elements: [], manaCost: 1, thresholds: NONE };
    const hit = (name: string): Json => ({ [`${name}.damage`]: { by: 2 } });
    const board = (oneOf: readonly Json[]) => scene({
      mana: 3, cards: { one: minion(), two: minion(), away: minion() }, hand: ['subject'],
      realm: [{ name: 'one', seat: 'south', at: 'C1' }, { name: 'two', seat: 'south', at: 'C1' }, { name: 'away', seat: 'north', at: 'C4' }],
      when: [{ act: 'play', card: 'subject', picks: ['C1:surface'] }],
      then: { 'north.mana': { by: -1 }, 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' } }, oneOf,
    });
    const avatar = { 'south.life': { by: -2 } };
    const result = await runScenario(client, board([hit('one'), hit('two'), avatar]), bolt);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
    const missing = await runScenario(client, board([hit('one'), avatar]), bolt);
    assert.equal(missing.status, 'fail');
    assert.match(missing.problems.join(), /two\.damage|expected/u);
  });

  it('should fail when a listed result never comes up', async () => {
    const sure: Json = { cardType: 'magic', damageRandomUnitAtLocation: 2, elements: [], manaCost: 1, thresholds: NONE };
    const result = await runScenario(client, scene({
      mana: 1, hand: ['subject'], when: [{ act: 'play', card: 'subject', picks: ['C1:surface'] }],
      then: { 'north.mana': { by: -1 }, 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' } },
      oneOf: [{ 'south.life': { by: -2 } }, { 'north.life': { by: -2 } }],
    }), sure);
    assert.equal(result.status, 'fail');
    assert.match(result.problems.join(), /never happened/u);
  });

  it('should make a named site the next one drawn', async () => {
    const survey: Json = { cardType: 'magic', drawSiteThenMayPlayLandSite: true, elements: [], manaCost: 1, thresholds: NONE };
    const result = await runScenario(client, scene({
      mana: 2, cards: { found: { cardType: 'site', elements: [] } }, hand: ['subject'], clear: ['B4'], top: { atlas: ['found'] },
      when: [{ act: 'play', card: 'subject' }, { act: 'play', card: 'found', at: 'B4' }],
      then: {
        'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'north.atlas': { by: -1 }, 'subject.zone': { to: 'cemetery' },
        'found.zone': { to: 'realm' }, 'found.at': { to: 'B4' }, 'found.controller': { to: 'north' }, 'found.flooded': { to: false },
      },
    }), survey);
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should show which named sites a spell flooded', async () => {
    const tide: Json = { cardType: 'magic', elements: [], manaCost: 1, thresholds: NONE, effectProgram: {
      effects: [{ op: 'flood-sites', sites: { query: { area: 'realm', controller: 'any', adjacentTo: 'water' } }, duration: 'this-turn' }],
    } };
    const board = (then: Json) => scene({
      mana: 4, hand: ['subject'],
      cards: { lake: { cardType: 'site', elements: ['water'] }, shore: { cardType: 'site', elements: [] }, inland: { cardType: 'site', elements: [] } },
      realm: [{ name: 'lake', seat: 'north', at: 'A4' }, { name: 'shore', seat: 'north', at: 'B4' }, { name: 'inland', seat: 'north', at: 'D4' }],
      when: [{ act: 'play', card: 'subject' }],
      then: { 'north.mana': { by: -1 }, 'north.hand-spells': { by: -1 }, 'north.cemetery': { by: 1 }, 'subject.zone': { to: 'cemetery' }, ...then },
    });
    const right = await runScenario(client, board({ 'lake.flooded': { to: true }, 'shore.flooded': { to: true } }), tide);
    assert.deepEqual([right.status, right.problems], ['pass', []]);
    const missed = await runScenario(client, board({}), tide);
    assert.equal(missed.status, 'fail');
    assert.match(missed.problems.join(), /shore\.flooded/u);
  });

  it('should leave cards to draw for a check over several turns', async () => {
    const result = await runScenario(client, scene({
      mana: 6, cards: { near: minion(), far: minion() }, hand: ['subject'],
      realm: [{ name: 'near', seat: 'north', at: 'A4' }, { name: 'far', seat: 'south', at: 'E3' }],
      when: [
        { act: 'end-turn' }, { act: 'draw', picks: ['zone:atlas'] }, { act: 'end-turn' }, { act: 'draw', picks: ['zone:atlas'] },
        { act: 'end-turn' }, { act: 'draw', picks: ['zone:atlas'] }, { act: 'end-turn' }, { act: 'draw', picks: ['zone:atlas'] },
      ],
      then: { 'north.atlas': { by: -2 }, 'north.hand-sites': { by: 2 }, 'south.atlas': { by: -2 }, 'south.hand-sites': { by: 2 } },
    }), minion());
    // South's mana may differ between turns. All that matters here is that nobody ran out.
    assert.deepEqual(result.problems.filter((problem) => !problem.startsWith('south.mana')), []);
  });

  it('should run every set of boards that fits, each under its own id', async () => {
    const scenes = (name: string, variant: string): Json => ({
      ...source, kind: 'scene', name, match: { type: 'minion', ability: { kind: 'invented' } },
      scenes: [{ variant, cards: {}, mana: 1, realm: [{ name: 'subject', seat: 'north', at: 'C4' }], when: [{ act: 'end-turn' }], then: { 'game.turn': { to: 'south' } } }],
    });
    const card: VerifiedCard = {
      name: 'Invented Ox', type: 'minion', stats: { cost: 1, attack: 1, defense: 1, threshold: NONE }, keywords: [], abilities: [{ kind: 'invented' }],
    };
    const { gaps, scenarios } = generateChecks(card, [scenes('older', 'waits'), scenes('newer', 'waits'), scenes('newest', 'rests')]
      .map((template) => templateSchema.parse(template)));
    const ids = scenarios.map(({ id }) => id).filter((id) => /waits|rests/u.test(id));
    assert.equal(ids.length, 3, JSON.stringify(gaps));
    assert.equal(new Set(ids).size, 3);
  });

  it('should take a tested site as a site, also at the start', async () => {
    const lake: Json = { cardType: 'site', elements: ['water'], subtypes: [] };
    const start = await runScenario(client, scene({
      realm: [{ name: 'subject', seat: 'north', at: 'C4' }], mana: 1, when: [{ act: 'end-turn' }], then: { 'north.mana': { to: 0 }, 'south.mana': { to: 1 }, 'game.turn': { to: 'south' } },
    }), lake);
    assert.deepEqual([start.status, start.problems], ['pass', []]);
  });

  it('should not take the square a minion enters for the site it picks', async () => {
    const card = minion({ genesisProgram: {
      selection: { kind: 'unit', relation: 'nearby', unitKind: 'minion' }, effects: [{ op: 'damage', amount: 1, recipients: 'target' }],
    } });
    const yard = { cardType: 'site', elements: [], subtypes: [] };
    const result = await runScenario(client, scene({
      cards: { yard, foe: minion({ defense: 9 }) }, realm: [{ name: 'yard', seat: 'north', at: 'C4' }, { name: 'foe', seat: 'south', at: 'C4' }],
      hand: ['subject'], when: [{ act: 'play', card: 'subject', at: 'C4', picks: ['yard'] }], then: { 'foe.damage': { by: 1 } },
    }), card);
    assert.notEqual(result.status, 'pass');
    assert.match(result.problems.join(), /not available|yard|asks/u);
  });

  it('should have all its mana when a card with a cost comes in at the end of the turn', async () => {
    const result = await runScenario(client, scene({
      realm: [{ name: 'subject', seat: 'north', at: 'C4' }], when: [{ act: 'end-turn' }],
      then: { 'north.mana': { by: -2 }, 'south.mana': { to: 1 }, 'game.turn': { to: 'south' } },
    }), minion({ manaCost: 2 }));
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should tell a banished card from one that is just gone', async () => {
    const burn: Json = { ...spark(9), manaCost: 0, thresholds: NONE };
    const result = await runScenario(client, scene({
      cards: { burn, ember: minion({ elements: ['fire'], defense: 1 }) }, mana: 1, hand: ['burn'],
      realm: [{ name: 'subject', seat: 'north', at: 'C4' }, { name: 'ember', seat: 'north', at: 'C4' }],
      when: [{ act: 'play', card: 'burn', picks: ['ember'] }, { act: 'activate', card: 'subject' }],
      then: {
        'burn.zone': { to: 'cemetery' }, 'ember.zone': { to: 'banished' }, 'north.cemetery': { by: 1 }, 'north.spellbook': { by: -2 }, 'north.hand-spells': { by: 1 }, 'subject.tapped': { to: true },
      },
    }), minion({ elements: [], activatedProgram: {
      cost: [{ cost: 'tap' }, { cost: 'banish-dead', element: 'fire', kind: 'minion' }], program: { effects: [{ op: 'draw', zone: 'spellbook', count: 1 }] },
    } }));
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should give one site more of an element when there is no room for more sites', async () => {
    const deep: Json = { cardType: 'magic', manaCost: 1, thresholds: { ...NONE, water: 2, fire: 1 }, effectProgram: { effects: [{ op: 'draw-card' }] } };
    const cast = [{ act: 'play', card: 'subject' }];
    for (const [water, moves] of [[2, { offers: cast }], [1, { refuses: cast }]] as const) {
      const result = await runScenario(client, scene({ mana: 1, affinity: { water, fire: 1 }, hand: ['subject'], ...moves }), deep);
      assert.deepEqual([result.status, result.problems], ['pass', []]);
    }
  });

  it('should reach a board with named sites all round, and play a card below the surface', async () => {
    const lake = { cardType: 'site', elements: ['water'] };
    const land = { cardType: 'site', elements: [] };
    const result = await runScenario(client, scene({
      mana: 3, cards: { lake, pond: lake, yard: land, far: land, foe: minion() }, hand: ['subject'],
      realm: [{ name: 'lake', seat: 'north', at: 'C4' }, { name: 'pond', seat: 'north', at: 'B4' }, { name: 'yard', seat: 'north', at: 'C3' },
        { name: 'far', seat: 'south', at: 'C1' }, { name: 'foe', seat: 'south', at: 'C1' }],
      when: [{ act: 'play', card: 'subject', at: 'C4', picks: ['C4:underwater'] }],
      then: { 'subject.zone': { to: 'realm' }, 'subject.at': { to: 'C4' }, 'subject.region': { to: 'underwater' }, 'north.hand-spells': { by: -1 } },
    }), minion({ submerge: true }));
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should let south pay for a dear card under test, whatever mana north has', async () => {
    const result = await runScenario(client, scene({
      mana: 2, cards: { yard: { cardType: 'site', elements: [] }, foe: minion() },
      realm: [{ name: 'yard', seat: 'south', at: 'C1' }, { name: 'subject', seat: 'south', at: 'C1' }, { name: 'foe', seat: 'north', at: 'C3' }],
      when: [{ act: 'end-turn' }], then: { 'game.turn': { to: 'south' }, 'north.mana': { to: 0 }, 'south.mana': { to: 7 } },
    }), minion({ manaCost: 6, summonToAnySite: false }));
    // How many sites south has by then depends on the shuffle.
    assert.deepEqual(result.problems.filter((problem) => !problem.startsWith('south.mana')), []);
    assert.notEqual(result.status, 'not-checked');
  });

  it('should answer an ability that finds nobody', async () => {
    const card = minion({ atStartOfControllerTurnLureNearbyEnemyMinion: true });
    const result = await runScenario(client, scene({
      realm: [{ name: 'subject', seat: 'north', at: 'C4' }], when: [{ act: 'end-turn' }, { act: 'draw', picks: ['zone:atlas'] }, { act: 'end-turn' }],
      then: { 'south.atlas': { by: -1 }, 'south.hand-sites': { by: 1 } },
    }), card);
    assert.deepEqual(result.problems.filter((problem) => /asks|available/u.test(problem)), []);
    assert.notEqual(result.status, 'not-checked');
  });

  it('should split a draw between the decks in one answer', async () => {
    const study: Json = { cardType: 'magic', manaCost: 0, thresholds: NONE, effectProgram: { effects: [{ op: 'draw-card', count: 2 }] } };
    const spent = { 'subject.zone': { to: 'cemetery' }, 'north.cemetery': { by: 1 } };
    for (const [picks, then] of [
      [['split:2-0'], { 'north.atlas': { by: -2 }, 'north.hand-sites': { by: 2 }, 'north.hand-spells': { by: -1 } }],
      [['split:1-1', 'zone:spellbook'], { 'north.atlas': { by: -1 }, 'north.hand-sites': { by: 1 }, 'north.spellbook': { by: -1 } }],
    ] as const) {
      const result = await runScenario(client, scene({ hand: ['subject'], when: [{ act: 'play', card: 'subject', picks: [...picks] }], then: { ...spent, ...then } }), study);
      assert.deepEqual([result.status, result.problems], ['pass', []]);
    }
  });

  it('should give south the elements that its own cards need', async () => {
    const result = await runScenario(client, scene({
      mana: 2, cards: { foe: minion({ thresholds: { ...NONE, air: 1 }, elements: ['air'] }) },
      realm: [{ name: 'foe', seat: 'south', at: 'C2' }], hand: ['subject'], refuses: [{ act: 'play', card: 'subject', at: 'A1' }],
    }), minion());
    assert.deepEqual([result.status, result.problems], ['pass', []]);
  });

  it('should call missing or refused engine data unsupported', async () => {
    assert.equal((await checkCard(start, spell, templates, undefined)).status, 'unsupported');
    assert.equal((await checkCard(start, spell, templates, { ...spark(2), inventedRule: true })).status, 'unsupported');
  });

  it('should check a minion entering play', async () => {
    const card: VerifiedCard = { name: 'Invented Ox', type: 'minion', stats: { cost: 3, attack: 1, defense: 3, threshold: NONE }, keywords: [], abilities: [] };
    const report = await checkCard(start, card, templates, minion({ manaCost: 3, summonToAnySite: false }));
    assert.deepEqual(report.results.flatMap(({ problems }) => problems), []);
    assert.equal(report.status, 'pass');
  });

  it('should let a projectile hit without asking the player to name the unit', async () => {
    const { problems, status } = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'shot', pieces: ['projectile'], variant: 'works', provenance: source, subject: 'archer',
      cards: { front: minion({ defense: 9 }), behind: minion({ defense: 9 }) }, mana: 1,
      realm: [{ name: 'archer', seat: 'north', at: 'C4' }, { name: 'front', seat: 'south', at: 'C3' }, { name: 'behind', seat: 'south', at: 'C2' }],
      when: [{ act: 'activate', card: 'archer', picks: ['direction:south'] }],
      then: { 'archer.tapped': { to: true }, 'front.damage': { to: 2 } },
    }), minion({ tapToShootProjectileDamage: 2 }));
    assert.deepEqual(problems, []);
    assert.equal(status, 'pass');
  });

  it('should catch a wrong attack or defense that playing the card would not show', async () => {
    const card: VerifiedCard = { name: 'Invented Ox', type: 'minion', stats: { cost: 1, attack: 2, defense: 2, threshold: NONE }, keywords: [], abilities: [] };
    const report = await checkCard(start, card, templates, minion({ attack: 2, defense: 3, manaCost: 1 }));
    assert.equal(report.status, 'fail');
    assert.deepEqual(report.results.filter(({ status }) => status === 'fail').map(({ variant }) => variant), ['numbers']);
  });

  it('should reach a board with named home sites and a deep enemy position', async () => {
    const site = (element: string): Json => ({ cardType: 'site', elements: [element] });
    const { problems, status } = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'wide', pieces: ['none'], variant: 'works', provenance: source, mana: 3,
      cards: { spring: site('water'), one: site('fire'), two: site('fire'), three: site('fire'), a: minion(), b: minion(), c: minion(), d: minion() },
      realm: [
        { name: 'spring', seat: 'north', at: 'C4' }, { name: 'one', seat: 'south', at: 'C1' }, { name: 'two', seat: 'south', at: 'C2' },
        { name: 'three', seat: 'south', at: 'B2' }, { name: 'a', seat: 'south', at: 'C2' }, { name: 'b', seat: 'south', at: 'B2' },
        { name: 'c', seat: 'north', at: 'C4' }, { name: 'd', seat: 'north', at: 'C3' },
      ],
      when: [{ act: 'end-turn' }], then: { 'game.turn': { to: 'south' } },
    }));
    assert.deepEqual(problems.filter((problem) => !problem.includes('mana')), []);
    assert.notEqual(status, 'not-checked');
  });

  it('should not treat declining an impossible attack as a choice', async () => {
    const { problems, status } = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'dive', pieces: ['submerge'], variant: 'works', provenance: source, subject: 'eel', mana: 3, affinity: { water: 1 },
      cards: { spring: { cardType: 'site', elements: ['water'] } },
      realm: [{ name: 'spring', seat: 'north', at: 'C4' }, { name: 'eel', seat: 'north', at: 'C4' }],
      when: [{ act: 'move', card: 'eel', at: 'C4', picks: ['C4:underwater'] }],
      then: { 'eel.region': { to: 'underwater' }, 'eel.tapped': { to: true } },
    }), minion({ submerge: true, manaCost: 3 }));
    assert.deepEqual(problems, []);
    assert.equal(status, 'pass');
  });

  it('should never count a board it cannot reach as a pass', async () => {
    const { status } = await runScenario(client, scenarioSchema.parse({
      version: 1, id: 'crowded', pieces: ['none'], variant: 'works', provenance: source, cards: { far: { cardType: 'site', elements: [] }, near: { cardType: 'site', elements: [] } },
      mana: 1, realm: [{ name: 'near', seat: 'north', at: 'C4' }, { name: 'far', seat: 'north', at: 'C3' }], when: [{ act: 'end-turn' }], then: { 'game.turn': { to: 'south' } },
    }));
    assert.equal(status, 'not-checked');
  });
});
