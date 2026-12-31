import assert from 'node:assert/strict';
import { mkdir, mkdtemp, realpath, rm, symlink } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { main, requirePrivate } from '../../src/commands/run-move-check.ts';
import type { RustLegalAction } from '../../src/engine/rust-engine.ts';
import { editResult, movePacket, packetText, type CardInfo, type Move } from '../../src/simulator/move-check.ts';
import { PLANTED_MISTAKES, scoreAnswers, type KeyRow } from '../../src/simulator/move-check-grading.ts';
import { jevAnswers, jevRequests } from '../../src/simulator/move-check-jev.ts';
import { CHECK_RULES } from '../../src/simulator/move-check-rules.ts';

const id = (digit: string) => `sha256:${digit.repeat(64)}`;
const book = new Map<string, CardInfo>([
  ['a', { line: 'avatar', name: 'Test Avatar', text: '' }],
  ['m', { line: 'minion, cost 1, power 1/1', name: 'Test Minion', text: 'Lethal' }],
]);

function view(life: number, mana: number, units: readonly JsonValue[]): Record<string, JsonValue> {
  const player = (instance: string, own: number): JsonValue => ({
    affinity: { air: 0, earth: 1, fire: 0, water: 0 }, atlasCount: 5, spellbookCount: 5, cemetery: [], mana: own,
    avatar: { attack: 1, cardId: 'a', deathDoorTurn: null, defense: 1, instanceId: id(instance), life, location: 'C4', tapped: false },
    hand: { atlas: [], spellbook: [] },
  });
  return {
    activeSeat: 'north', decisionSeat: 'north', pendingCombat: null, phase: 'main', turnNumber: 3,
    players: { north: player('1', mana), south: player('2', 0) },
    realm: { sites: {}, units: [...units] }, terminal: { status: 'active' },
  };
}

const unit = { attack: 1, cardId: 'm', controller: 'north', damage: 0, defense: 1, instanceId: id('3'), location: 'C4', region: 'surface', tapped: false };
const action = {
  actionId: id('9'), descriptor: { cardId: 'm', cardInstanceId: id('4'), cell: 'C4', kind: 'summon-minion' }, label: '', seat: 'north', stateVersion: 1,
} as RustLegalAction;
const move: Move = {
  action, before: view(20, 2, [unit]), after: view(20, 1, [unit, { ...unit, instanceId: id('4'), summoningSickness: true }]),
  events: [{ type: 'minion-summoned', payload: { cardId: 'm', instanceId: id('4'), seat: 'north' } }], index: 7, offered: new Set(),
};

test('a packet shows the whole difference in names, never raw ids', () => {
  const packet = movePacket('m001', move, book);
  const text = packetText(packet);
  assert.doesNotMatch(text, /sha256/u);
  assert.deepEqual(packet.changes, [
    'North (player): mana was 2, now 1',
    'NEW on the board: Test Minion (#2): controller North | at C4 surface | power 1 attack, 1 defence | damage 0 | status summoning sick',
  ]);
  const rules = packet.rules.map((rule) => rule.id);
  for (const expected of ['cast-cost', 'summon', 'lethal', 'nothing-else']) assert.ok(rules.includes(expected as never), expected);
});

test('a field with no name of its own still shows when it changes', () => {
  const [before] = [{ ...unit, lastActivatedTurn: null, owner: 'north' }];
  const after = view(20, 2, [{ ...before, lastActivatedTurn: 3, owner: 'south' }]);
  const packet = movePacket('m001', { ...move, before: view(20, 2, [before]),
    after: { ...after, pendingDamageOrder: { seat: 'north' }, realm: { ...after.realm as object, immobileAreas: ['C4'] } } }, book);
  const changes = packet.changes.join('\n');
  for (const expected of [/lastActivatedTurn was none, now 3/u, /owner was North, now South/iu, /pendingDamageOrder was none/u,
    /immobileAreas was none, now .*C4/u]) assert.match(changes, expected);
});

test('an edited result changes the board and leaves the log alone', () => {
  const edited = editResult(move, 'life-lost', () => 0);
  assert.ok(edited);
  assert.ok(movePacket('m001', edited, book).changes.includes('North (player): life was 20, now 18'));
  assert.equal(edited.events, move.events);
});

test('every planted mistake names known rules', () => {
  const known = new Set<string>(CHECK_RULES.map((rule) => rule.id));
  for (const [mistake, { rules }] of Object.entries(PLANTED_MISTAKES)) {
    assert.ok(rules.length > 0 && rules.every((rule) => known.has(rule)), mistake);
  }
});

test('scoring separates catches, right rules, false alarms and silence', () => {
  const row = (name: string, expected: 'ok' | 'broken', level: KeyRow['level']): KeyRow => ({
    actionKind: 'draw', expected, game: 'g', id: name, level, mistake: null, move: 1, ruleListed: true,
    rules: expected === 'ok' ? [] : ['draw'], source: expected === 'ok' ? 'random' : 'planted', turn: 1,
  });
  const key = [row('a', 'broken', 'subtle'), row('b', 'broken', 'obvious'), row('c', 'ok', null), row('d', 'ok', null)];
  const score = scoreAnswers(key, [
    { id: 'a', rule: 'fight', verdict: 'broken' }, { id: 'b', rule: null, verdict: 'unsure' }, { id: 'c', rule: 'draw', verdict: 'broken' },
  ]);
  assert.deepEqual([score.caught, score.rightRule, score.falseAlarms, score.unsure, score.unanswered], [1, 0, 1, 1, 1]);
  assert.deepEqual(score.missed, ['b']);
  assert.throws(() => scoreAnswers(key, [{ id: 'z', rule: null, verdict: 'ok' }]), /no graded move/u);
});

test('causes name the card step behind a change', () => {
  const step = { ability: 'genesis', cardId: 'm', instanceId: id('4'), operation: 'damage', position: 0 };
  const packet = movePacket('m001', { ...move, causes: { events: [], changes: [
    { path: ['players', 'north', 'mana'], before: 2, after: 1 },
    { path: ['realm', 'units', id('3'), 'damage'], before: 0, after: 1, step },
    { path: ['players', 'north', 'spellbook', id('8')], before: { cardId: 'm' } },
    { path: ['players', 'north', 'hand', 'spellbook', id('8')], after: { cardId: 'm' } },
    { path: ['players', 'north', 'hand', 'spellbook'], order: [id('8')] },
    { path: ['engine', 'prng', 'counter'], before: 1, after: 2 },
  ] } }, book);
  assert.deepEqual(packet.causes, [
    'The chosen move: north mana 2 -> 1; north hand spellbook an unseen card appeared',
    "Test Minion (#2)'s genesis ability, step 1 (damage): Test Minion (#1) damage 0 -> 1",
  ]);
  assert.match(packetText(packet), /What made each change:/u);
});

test('two copies of a card stay two causes', () => {
  const step = (digit: string) => ({ ability: 'genesis', cardId: 'm', instanceId: id(digit), operation: 'damage', position: 0 });
  const packet = movePacket('m001', { ...move, causes: { events: [], changes: ['7', '8'].map((digit) => (
    { path: ['realm', 'units', id('3'), 'damage'], before: 0, after: 1, step: step(digit) })) } }, book);
  assert.equal(packet.causes?.length, 2);
});

test('answers outside the agreed form are refused', () => {
  assert.throws(() => scoreAnswers([], [{ id: 'a', rule: null, verdict: 'fine' as never }]), /verdict/u);
  assert.throws(() => scoreAnswers([], [{ id: 'a', rule: 'made-up' as never, verdict: 'broken' }]), /unknown rule/u);
  for (const score of [NaN, 2, '1' as never]) {
    assert.throws(() => jevAnswers([{ id: 'a', scores: { summon: score } }], 0.5), /from 0 to 1/u);
  }
});

test('the command refuses counts that would never finish and folders already in use', async () => {
  const folder = await mkdtemp(join(tmpdir(), 'move-check-'));
  try {
    const build = (...extra: string[]) => main(['build', '--out', folder, '--manifest', 'none', '--engine', 'none', '--per-mistake', '0', ...extra]);
    await assert.rejects(build('--batch', '0'), /--batch must be a whole number, at least 1/u);
    await assert.rejects(build('--workers', '0'), /--workers/u);
    await mkdir(join(folder, 'prompts'));
    await assert.rejects(build(), /new or empty folder/u);
  } finally { await rm(folder, { force: true, recursive: true }); }
});

test('card text is only written inside the private folder, whatever the links say', async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'move-check-')));
  try {
    const authority = join(root, '.local', 'authority');
    await mkdir(authority, { recursive: true });
    await mkdir(join(root, 'public'));
    await symlink(join(root, 'public'), join(authority, 'way-out'));
    await symlink(join(root, 'nowhere'), join(authority, 'dangling'));
    await requirePrivate(join(authority, 'new', 'set'), root);
    for (const out of [join(root, 'public', 'set'), authority, join(authority, 'way-out', 'set'), join(authority, 'dangling'),
      join(root, '.local', 'authority-other')]) {
      await assert.rejects(requirePrivate(out, root), /only be written inside/u, out);
    }
  } finally { await rm(root, { force: true, recursive: true }); }
});

test('Jev gets one question per listed rule and its highest score names the rule', () => {
  const packet = movePacket('m001', move, book);
  const [request] = jevRequests([packet], 'How to read a move.');
  assert.deepEqual(Object.keys(request!.body.questions), packet.rules.map((rule) => rule.id));
  assert.deepEqual(jevAnswers([{ id: 'm001', scores: { summon: 0.2, 'cast-cost': 0.8 } }], 0.5),
    [{ id: 'm001', rule: 'cast-cost', verdict: 'broken' }]);
  assert.equal(jevAnswers([{ id: 'm001', scores: { summon: 0.2 } }], 0.5)[0]!.verdict, 'ok');
});
