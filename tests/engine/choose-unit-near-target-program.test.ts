import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const base = { manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } };
const minion = { ...base, attack: 1, cardType: 'minion', defense: 1 };
const site = { kind: 'site', relation: 'anywhere', terrain: 'water' };
const place = { kind: 'location', relation: 'nearby' };
const choose = { op: 'choose-unit', relation: 'adjacent', from: 'target' };
const program = (selection: object | undefined, choice: object = choose) => ({
  selection, effects: [choice, { op: 'damage', amount: 1, recipients: 'chosen' }],
});
const validate = (value: unknown) => validateCardDefinition(value as GameCardDefinition, 'fixture');
const magic = (effectProgram: object) => validate({ ...base, cardType: 'magic', effectProgram });

test('Magic and activated programs may choose a unit near the declared place', () => {
  assert.doesNotThrow(() => magic(program(site)));
  assert.doesNotThrow(() => magic(program(place)));
  assert.doesNotThrow(() => validate({
    ...minion, activatedProgram: { cost: [{ cost: 'tap' }], program: program(place) },
  }));
});

test('no declared place, no distance, unknown words and other entries are refused', () => {
  const refused = /from target/;
  assert.throws(() => magic({ effects: program(site).effects }), refused);
  assert.throws(() => magic(program({ kind: 'unit', relation: 'nearby', unitKind: null })), refused);
  assert.throws(() => magic(program(site, { ...choose, relation: 'anywhere' })), refused);
  assert.throws(() => magic(program(site, { ...choose, from: 'chosen' })), refused);
  assert.throws(() => magic(program(site, { ...choose, near: 'target' })), /near is unsupported/);
  for (const field of ['genesisProgram', 'deathriteProgram', 'atEndOfControllerTurnProgram']) {
    assert.throws(() => validate({ ...minion, [field]: program(place) }));
  }
});

// The Rust loader reads the same file in choose_unit_near_target_program_rules.rs.
test('the shared Magic programs are accepted and refused as in Rust', () => {
  const { accepted, refused } = JSON.parse(readFileSync(
    new URL('./fixtures/magic-program-admission.json', import.meta.url), 'utf8',
  )) as Record<'accepted' | 'refused', Record<string, object>>;
  for (const [name, value] of Object.entries(accepted)) assert.doesNotThrow(() => magic(value), name);
  for (const [name, value] of Object.entries(refused)) assert.throws(() => magic(value), RangeError, name);
});
