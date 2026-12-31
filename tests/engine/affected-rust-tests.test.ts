import assert from 'node:assert/strict';
import { test } from 'node:test';

import { cargoArguments, enclosingContext, parseDiff, selectAffectedTests } from '../../src/commands/run-affected-rust-tests.ts';

const GAME = 'crates/sorcery-engine/src/game/magic.rs';
const SOURCE = [
  'impl Game {',
  '    fn apply_cast_magic_action(&mut self) {',
  '        match effect {',
  '            MagicEffect::HealMinion => {',
  '                self.heal(1);',
  '            }',
  '        }',
  '    }',
  '}',
].join('\n');
const TESTS = new Map([
  ['heal_rules', 'json!({ "effect": "healMinion" })'],
  ['tap_rules', '#[path = "common/marked_death.rs"]\nmod marked_death;'],
  ['other_rules', 'fn unrelated_case() {}'],
]);

function select(path: string, line: string, position: number) {
  const diff = `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -${position} +${position} @@\n+${line}`;
  return selectAffectedTests(parseDiff(diff), TESTS, () => SOURCE);
}

test('a changed match arm selects the tests that name its effect', () => {
  assert.match(enclosingContext(SOURCE.split('\n'), 5), /HealMinion/u);
  assert.deepEqual(select(GAME, 'self.heal(1);', 5).tests, ['heal_rules']);
});

test('a change below a multi-line signature finds the function and matches test file names', () => {
  const source = ['impl Game {', '    fn apply_tap_minion(', '        &mut self,', '    ) -> bool {', '        true', '    }', '}'];
  assert.match(enclosingContext(source, 5), /apply_tap_minion/u);
  const diff = `diff --git a/${GAME} b/${GAME}\n@@ -5 +5 @@\n+true`;
  const affected = selectAffectedTests(parseDiff(diff), new Map([['tapping_rules', ''], ['minion_rules', '']]), () => source.join('\n'));
  assert.deepEqual(affected.tests, ['minion_rules']);
});

test('changed test files and shared helpers select their users', () => {
  assert.deepEqual(select('crates/sorcery-engine/tests/other_rules.rs', '', 1).tests, ['other_rules']);
  assert.deepEqual(select('crates/sorcery-engine/tests/common/marked_death.rs', '', 1).tests, ['tap_rules']);
});

test('a dependency change asks for the full suite', () => {
  assert.match(select('Cargo.lock', '', 1).fullSuiteReason ?? '', /Cargo\.lock changed/u);
});

test('an identifier used by most test files does not select them all', () => {
  const many = new Map(Array.from({ length: 30 }, (_, index) => [`rules_${index}`, 'heal_minion']));
  const diff = `diff --git a/${GAME} b/${GAME}\n@@ -5 +5 @@\n+self.heal(1);`;
  const affected = selectAffectedTests(parseDiff(diff), many, () => SOURCE);
  assert.deepEqual(affected.tests, []);
  assert.ok(affected.tooCommon.includes('heal_minion'));
});

test('a brace or where clause on its own line does not hide the function', () => {
  const source = ['impl Game {', '    fn break_lance<T>(', '    ) -> bool', '    where', '        T: Copy,', '    {', '        true', '    }', '}'];
  assert.match(enclosingContext(source, 7), /break_lance/u);
});

test('words shared by too many test files are reported, not dropped silently', () => {
  const many = new Map(Array.from({ length: 13 }, (_, index) => [`magic_${index}`, '']));
  const diff = `diff --git a/${GAME} b/${GAME}\n@@ -1 +1 @@\n+magic`;
  const affected = selectAffectedTests(parseDiff(diff), many, () => '');
  assert.deepEqual(affected.tests, []);
  assert.ok(affected.tooCommon.includes('magic'));
});

test('unusual paths parse, and an unreadable diff header is an error', () => {
  const path = 'crates/sorcery-engine/src/a b/café.rs';
  assert.equal(parseDiff(`diff --git a/${path} b/${path}`)[0]?.path, path);
  assert.throws(() => parseDiff(`diff --git i/${GAME} w/${GAME}`), /cannot read the path/u);
});

test('unit tests in the library and the binaries always run', () => {
  assert.deepEqual(cargoArguments(['tap_rules']).slice(-4), ['--lib', '--bins', '--test', 'tap_rules']);
});
