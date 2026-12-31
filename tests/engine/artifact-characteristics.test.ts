import assert from 'node:assert/strict';
import test from 'node:test';

import { createGameManifest, type GameCardDefinition, type GameManifestInput } from '../../src/engine/game.ts';

const authority = {
  contentHash: 'sha256:1111111111111111111111111111111111111111111111111111111111111111' as const,
  mode: 'synthetic' as const,
  revisionId: 'synthetic-artifact-characteristics-test',
};

function input(token: GameCardDefinition): GameManifestInput {
  return { authority, cards: {
    avatar: { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 },
    site: { cardType: 'site', elements: ['earth'] },
    spell: { cardType: 'magic', effectProgram: { effects: [{ count: 1, destination: 'source', op: 'conjure-token', token: 'token' }] }, manaCost: 1,
      thresholds: { air: 0, earth: 0, fire: 0, water: 0 } },
    token,
  }, decks: {
    north: { atlas: ['site', 'site', 'site'], avatar: 'avatar', spellbook: ['spell', 'spell', 'spell'] },
    south: { atlas: ['site', 'site', 'site'], avatar: 'avatar', spellbook: ['spell', 'spell', 'spell'] },
  }, firstSeat: 'north', seed: 1 };
}

test('artifact characteristics preserve absent and explicit empty arrays, with canonical clones', () => {
  const empty = createGameManifest(input({ bearerControllerChoosesExtraRandomOutcome: true, cardType: 'artifact', elements: [],
    manaCost: null, rarity: 'ordinary', subtypes: [], thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true }));
  const card = empty.cards.token as Extract<GameCardDefinition, { cardType: 'artifact' }>;
  assert.deepEqual(card.elements, []);
  assert.deepEqual(card.subtypes, []);
  const absent = createGameManifest(input({ bearerControllerChoosesExtraRandomOutcome: true, cardType: 'artifact', manaCost: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true }));
  assert.equal('elements' in absent.cards.token!, false);
  assert.equal('subtypes' in absent.cards.token!, false);
});

test('artifact characteristics compose with legacy effects and preserve canonical arrays', () => {
  const elements = ['earth', 'water'] as const;
  const subtypes = ['Relic', 'Token'] as const;
  const source = { bearerControllerChoosesExtraRandomOutcome: true as const, cardType: 'artifact' as const,
    elements, manaCost: null, rarity: 'elite' as const, subtypes,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true as const };
  const manifest = createGameManifest(input(source));
  const card = manifest.cards.token as Extract<GameCardDefinition, { cardType: 'artifact' }>;
  assert.notEqual(card.elements, source.elements);
  assert.notEqual(card.subtypes, source.subtypes);
  assert.deepEqual(card, {
    bearerControllerChoosesExtraRandomOutcome: true, cardType: 'artifact', elements: ['earth', 'water'], manaCost: null,
    rarity: 'elite', subtypes: ['Relic', 'Token'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true,
  });
});

test('artifact bearer power bonus composes with the owner-return lifecycle', () => {
  type ReturnArtifact = Extract<GameCardDefinition, {
    cardType: 'artifact';
    returnToOwnerHandAfterEachTurn: true;
  }>;
  const typedComposable: ReturnArtifact = {
    bearerPowerBonus: 1,
    cardType: 'artifact',
    manaCost: 1,
    returnToOwnerHandAfterEachTurn: true,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  };
  assert.equal(typedComposable.bearerPowerBonus, 1);

  const typedInvalid = {
    cardType: 'artifact',
    grantsBearerLethal: true,
    manaCost: 1,
    returnToOwnerHandAfterEachTurn: true,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  } as const;
  // @ts-expect-error return lifecycle effects cannot compose with another exclusive effect.
  const invalidDefinition: ReturnArtifact = typedInvalid;
  void invalidDefinition;

  const manifest = createGameManifest(input({
    bearerPowerBonus: 1,
    cardType: 'artifact',
    manaCost: null,
    returnToOwnerHandAfterEachTurn: true,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    token: true,
  }));
  assert.deepEqual(manifest.cards.token, {
    bearerPowerBonus: 1,
    cardType: 'artifact',
    manaCost: null,
    returnToOwnerHandAfterEachTurn: true,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    token: true,
  });
});

test('artifact bearer power bonus rejects out-of-range and duplicate legacy values', () => {
  const base = {
    cardType: 'artifact' as const,
    manaCost: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    token: true as const,
  };
  assert.throws(() => createGameManifest(input({ ...base, bearerPowerBonus: 0 })), /bearerPowerBonus must be/);
  assert.throws(() => createGameManifest(input({ ...base, bearerPowerBonus: 101 })), /bearerPowerBonus must be/);
  assert.throws(() => createGameManifest(input({
    ...base,
    bearerPowerBonus: 1,
    grantsBearerPower: 2,
  } as never)), /both bearerPowerBonus and grantsBearerPower/);
  assert.throws(() => createGameManifest(input({
    ...base,
    grantsBearerPower: 2,
    returnToOwnerHandAfterEachTurn: true,
  } as never)), /must define exactly one supported Artifact effect/);
  assert.throws(() => createGameManifest(input({
    ...base,
    bearerPowerBonus: 1,
    grantsBearerLethal: true,
    returnToOwnerHandAfterEachTurn: true,
  } as never)), /must define exactly one supported Artifact effect/);
});

test('artifact lifecycle facts ignore inherited fields', () => {
  const inherited = Object.assign(Object.create({ returnToOwnerHandAfterEachTurn: true }), {
    cardType: 'artifact',
    manaCost: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    token: true,
  });
  assert.throws(
    () => createGameManifest(input(inherited as never)),
    /must define exactly one supported Artifact effect/,
  );
});

test('artifact characteristics reject noncanonical arrays and unsupported rarity', () => {
  const base = { bearerControllerChoosesExtraRandomOutcome: true as const, cardType: 'artifact' as const, manaCost: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true as const };
  assert.throws(() => createGameManifest(input({ ...base, elements: ['water', 'earth'] })), /elements/);
  assert.throws(() => createGameManifest(input({ ...base, subtypes: ['Token', 'Token'] })), /subtypes/);
  assert.throws(() => createGameManifest(input({ ...base, rarity: 'mythic' } as never)), /rarity/);
  assert.throws(() => createGameManifest(input({ ...base, elements: null } as never)), /elements/);
  assert.throws(() => createGameManifest(input({ ...base, subtypes: null } as never)), /subtypes/);
  assert.throws(() => createGameManifest(input({ ...base, rarity: null } as never)), /rarity/);
});

test('restricted bearer grants compose, clone and reject malformed fields at the boundary', () => {
  const grant = ['water'] as const;
  const base = { cardType: 'artifact' as const, bearerSpellcasterElements: grant, manaCost: null,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true as const };
  for (const source of [base, { ...base, bearerPowerBonus: 1 }]) {
    const card = createGameManifest(input(source)).cards.token as Extract<GameCardDefinition, { cardType: 'artifact' }>;
    assert.deepEqual(card.bearerSpellcasterElements, grant);
    assert.notEqual(card.bearerSpellcasterElements, grant);
  }
  for (const invalid of [[], null, true, 1, ['water', 'water'], ['unknown']]) {
    assert.throws(() => createGameManifest(input({ ...base, bearerSpellcasterElements: invalid } as never)), /bearerSpellcasterElements/);
  }
});

test('positional suppression and conditional disability roundtrip as facts only', () => {
  const base = input({ bearerPowerBonus: 1, cardType: 'artifact', manaCost: null, token: true,
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 } });
  const definitions: GameCardDefinition[] = [
    { cardType: 'aura', manaCost: 1, silenceMinionsAtAffectedSites: true,
      thresholds: { air: 0, earth: 0, fire: 0, water: 1 } },
    { cardType: 'aura', manaCost: 1, silenceAffectedSitesAndArtifactsThere: true,
      thresholds: { air: 0, earth: 0, fire: 0, water: 1 } },
    { cardType: 'minion', attack: 4, defense: 4, manaCost: 4, disabledUnlessAdjacentAlliedSpellcaster: true,
      thresholds: { air: 1, earth: 0, fire: 0, water: 0 } },
  ];
  for (const spell of definitions) {
    const manifest = createGameManifest({ ...base, cards: { avatar: base.cards.avatar!, site: base.cards.site!, spell } });
    assert.deepEqual(manifest.cards.spell, spell);
  }
});

test('a cast entry is kept word for word, and only on an artifact that can be cast', () => {
  const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
  const castEntry = { chosenBy: 'opponent', region: 'underwater', site: 'controlled-water' } as const;
  const load = (extra: object) => {
    const base = input({ bearerControllerChoosesExtraRandomOutcome: true, cardType: 'artifact', manaCost: null,
      thresholds, token: true });
    return createGameManifest({ ...base, cards: { ...base.cards,
      chest: { cardType: 'artifact', castEntry, manaCost: 0, thresholds, ...extra } as GameCardDefinition },
    decks: { ...base.decks, north: { ...base.decks.north, spellbook: ['spell', 'spell', 'spell', 'chest'] } } });
  };
  const chest = load({}).cards.chest as Extract<GameCardDefinition, { cardType: 'artifact' }>;
  assert.deepEqual(chest.castEntry, castEntry);
  assert.notEqual(chest.castEntry, castEntry);
  for (const extra of [
    { castEntry: null },
    { castEntry: { ...castEntry, region: 'surface' } },
    { castEntry: { ...castEntry, chosenBy: 'caster' } },
    { castEntry: { ...castEntry, count: 1 } },
    { castEntry: { region: 'underwater', site: 'controlled-water' } },
    { manaCost: null, token: true },
  ]) assert.throws(() => load(extra), /castEntry/);
});
