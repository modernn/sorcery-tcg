import assert from 'node:assert/strict';
import test from 'node:test';
import { createGameManifest, validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const query = { area: { realm: {} }, excludeCaster: true };
const damage = (recipients: unknown, amount: unknown = 1) => ({ op: 'damage', recipients, amount });
const placements = (cohort: object) => [
  { effects: [damage({ query: cohort })] },
  { effects: [{ op: 'bind-unit-set', id: 0, query: cohort }, damage({ bound: 0 })] },
  { effects: [damage({ query: { area: { realm: {} } } }, { count: cohort })] },
  { effects: [{ op: 'if', condition: { exists: { atLeast: 1, query: cohort } }, then: 1 }, { op: 'draw-card' }] },
  ...['untap', 'tap', 'skip-next-untap', 'banish', 'destroy', 'give-stealth', 'disable', 'grant'].map((op) => ({
    effects: [{ op, recipients: { query: { ...cohort, kind: 'minion' } },
      ...(op === 'disable' || op === 'grant' ? { duration: 'until-your-next-turn' } : {}),
      ...(op === 'grant' ? { modifier: 'power', amount: 1 } : {}) }],
  })),
  { effects: [{ op: 'heal-units', amount: 1, recipients: { query: { ...cohort, kind: 'minion' } } }] },
  { effects: [{ op: 'choose-unit', kind: 'minion', relation: 'anywhere' },
    { op: 'strike', striker: 'chosen', recipients: { query: { ...cohort, kind: 'minion' } } }] },
];
const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');
const magic = (effectProgram: unknown) => ({ ...base, cardType: 'magic', effectProgram });
const minion = (extra: object) => ({ ...base, cardType: 'minion', attack: 1, defense: 3, ...extra });

test('caster exclusion is accepted in each shared Magic query position', () => {
  for (const program of placements(query)) assert.doesNotThrow(() => validate(magic(program)));
  assert.doesNotThrow(() => validate(magic({
    selection: { kind: 'location', relation: 'anywhere' },
    effects: [damage({ query: { area: 'location', excludeCaster: true } })],
  })));
});

test('every entry without a spellcaster refuses the flag', () => {
  for (const program of placements(query)) {
    assert.throws(() => validate({ cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false,
      activatedProgram: { cost: [{ cost: 'tap' }], program } }), /excludeCaster/);
    for (const field of ['genesisProgram', 'deathriteProgram', 'atStartOfControllerTurnProgram',
      'atEndOfControllerTurnProgram', 'activatedProgram']) {
      const value = field === 'activatedProgram' ? { cost: [{ cost: 'tap' }], program } : program;
      assert.throws(() => validate(minion({ [field]: value })), /excludeCaster/);
      assert.throws(() => validate({ ...base, cardType: 'artifact', [field]: value }));
    }
  }
  for (const effect of [
    { op: 'mod-power', amount: 1, recipients: query },
    { op: 'mod-power', amount: 1, recipients: 'self', per: { count: query } },
    { op: 'grant-keyword', keyword: 'airborne', recipients: { ...query, kind: 'minion' } },
  ]) assert.throws(() => validate(minion({ staticProgram: { effects: [effect] } })), /excludeCaster/);
});

test('all query positions enforce strict caster booleans and incompatible exclusions', () => {
  for (const excludeCaster of [null, undefined, 0, 1, 'true', [], {}]) {
    for (const program of placements({ ...query, excludeCaster })) {
      assert.throws(() => validate(magic(program)), /excludeCaster/);
    }
  }
  for (const program of placements({ ...query, excludeSource: true })) {
    assert.throws(() => validate(magic(program)), /excludeCaster/);
  }
  for (const excludeCaster of [false, true]) {
    assert.throws(() => validate(magic({ effects: [{ op: 'choose-unit', relation: 'anywhere', excludeCaster }] })), /excludeCaster/);
  }
});

test('the false default remains admissible without a caster', () => {
  for (const program of placements({ ...query, excludeCaster: false })) {
    assert.doesNotThrow(() => validate(minion({ genesisProgram: program })));
  }
});


test('false and absent produce the same manifest and true survives cloning', () => {
  const manifest = (excludeCaster?: boolean) => createGameManifest({
    authority: { mode: 'synthetic', revisionId: 'synthetic-caster-test',
      contentHash: `sha256:${'1'.repeat(64)}` },
    seed: 1, firstSeat: 'north',
    cards: {
      avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
      site: { cardType: 'site', elements: ['earth'] },
      spell: magic({ effects: [damage({ query: { area: { realm: {} },
        ...(excludeCaster === undefined ? {} : { excludeCaster }) } })] }) as GameCardDefinition,
    },
    decks: {
      north: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['spell', 'spell', 'spell'] },
      south: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['spell', 'spell', 'spell'] },
    },
  });
  assert.deepEqual(manifest(false), manifest());
  assert.match(JSON.stringify(manifest(true)), /"excludeCaster":true/);
  assert.doesNotMatch(JSON.stringify(manifest(false)), /excludeCaster/);
});


test('unit-counted life loss remains refused with caster exclusion', () => {
  assert.throws(() => validate(magic({ effects: [{
    op: 'lose-life', who: 'controller', amount: { count: query },
  }] })), /excludeCaster/);
});


test('new amount shapes and projectile positions refuse misplaced caster flags', () => {
  for (const excludeCaster of [false, true, null, undefined, 'true', 0, [], {}]) {
    for (const amount of [
      { banishedThreshold: 'earth', excludeCaster },
      { sites: { area: 'realm', controller: 'any', excludeCaster } },
    ]) {
      for (const op of ['damage', 'lose-life', 'projectile']) {
        const program = { effects: [{ op: 'choose-direction' }, { op, amount,
          ...(op === 'damage' ? { recipients: { query: { area: { realm: {} } } } } : {}),
          ...(op === 'lose-life' ? { who: 'controller' } : {}),
        }] };
        assert.throws(() => validate(magic(program)));
        for (const card of [minion({}), { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false }]) {
          assert.throws(() => validate({ ...card, activatedProgram: {
            cost: [{ cost: 'banish-dead', kind: 'minion', element: 'earth' }], program,
          } }));
        }
      }
    }
    const program = { effects: [{ op: 'choose-direction' }, { op: 'projectile',
      amount: { count: { ...query, excludeCaster } } }] };
    assert.throws(() => validate(magic(program)));
    for (const field of ['genesisProgram', 'deathriteProgram', 'atStartOfControllerTurnProgram',
      'atEndOfControllerTurnProgram', 'activatedProgram']) {
      assert.throws(() => validate(minion({ [field]: field === 'activatedProgram'
        ? { cost: [{ cost: 'tap' }], program } : program })));
    }
    assert.throws(() => validate({ cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false,
      activatedProgram: { cost: [{ cost: 'tap' }], program } }));
  }
});

test('paid damage checks recipient cohorts in minion and avatar activations', () => {
  for (const excludeCaster of [false, true]) {
    for (const card of [minion({}), { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false }]) {
      const check = () => validate({ ...card, activatedProgram: {
        cost: [{ cost: 'banish-dead', kind: 'minion', element: 'earth' }],
        program: { effects: [damage({ query: { ...query, excludeCaster } }, { banishedThreshold: 'earth' })] },
      } });
      if (excludeCaster) assert.throws(check, /excludeCaster/);
      else assert.doesNotThrow(check);
    }
  }
});

test('static recipients and per counts enforce strict booleans and accept false', () => {
  for (const excludeCaster of [false, true, null, undefined, 0, 'true', [], {}]) {
    const cohort = { ...query, kind: 'minion', excludeCaster };
    for (const effect of [
      { op: 'mod-power', amount: 1, recipients: cohort },
      { op: 'mod-power', amount: 1, recipients: 'self', per: { count: cohort } },
      { op: 'grant-keyword', keyword: 'airborne', recipients: cohort },
    ]) {
      const check = () => validate(minion({ staticProgram: { effects: [effect] } }));
      if (excludeCaster === false) assert.doesNotThrow(check);
      else assert.throws(check, /excludeCaster/);
    }
  }
});


test('false is omitted from every entry manifest, including avatar activation and static per', () => {
  const manifest = (explicitFalse: boolean) => {
    const cohort = { area: { realm: {} }, ...(explicitFalse ? { excludeCaster: false } : {}) };
    const program = { effects: [damage({ query: cohort })] };
    const activation = { cost: [{ cost: 'tap' }], program };
    const cards = {
      avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false,
        activatedProgram: activation },
      site: { cardType: 'site', elements: ['earth'] },
      body: minion({ activatedProgram: activation, genesisProgram: program,
        deathriteProgram: program, atStartOfControllerTurnProgram: program,
        atEndOfControllerTurnProgram: program, staticProgram: { effects: [
          { op: 'mod-power', amount: 1, recipients: cohort, per: { count: cohort } },
          { op: 'grant-keyword', keyword: 'airborne', recipients: { ...cohort, kind: 'minion' } },
        ] } }),
    } as Record<string, GameCardDefinition>;
    const original = structuredClone(cards);
    const result = createGameManifest({
      authority: { mode: 'synthetic', revisionId: 'synthetic-caster-default-test',
        contentHash: `sha256:${'2'.repeat(64)}` },
      seed: 1, firstSeat: 'north', cards,
      decks: {
        north: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['body', 'body', 'body'] },
        south: { avatar: 'avatar', atlas: ['site', 'site', 'site'], spellbook: ['body', 'body', 'body'] },
      },
    });
    assert.deepEqual(cards, original);
    return result;
  };
  assert.deepEqual(manifest(true), manifest(false));
  assert.doesNotMatch(JSON.stringify(manifest(true)), /excludeCaster/);
});


test('the flag is refused outside cohorts, including declaration and projectile fields', () => {
  for (const excludeCaster of [false, true, null, undefined, 0, 'true', [], {}]) {
    for (const program of [
      { selection: { kind: 'unit', relation: 'anywhere', excludeCaster }, effects: [damage('target')] },
      { effects: [damage({ query: { area: { realm: { excludeCaster } } } })] },
      { effects: [{ op: 'choose-unit', relation: 'anywhere', excludeCaster }] },
      { effects: [{ op: 'choose-direction', excludeCaster }, { op: 'projectile', amount: 1 }] },
      { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 1, excludeCaster }] },
    ]) assert.throws(() => validate(magic(program)), /excludeCaster/);
    // The recipient's own shape is refused first, so the message names the recipient.
    assert.throws(() => validate(magic({ effects: [
      damage({ query: { area: { realm: {} } }, excludeCaster }),
    ] })), /recipients is unsupported/);
  }
  assert.doesNotThrow(() => validate(magic({ effects: [
    { op: 'choose-direction' }, { op: 'projectile', amount: 1 },
  ] })));
});
