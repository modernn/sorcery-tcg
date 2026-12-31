import assert from 'node:assert/strict';
import test from 'node:test';

import type { JsonValue } from '../../src/authority/canonical-json.ts';
import type { RustLegalAction } from '../../src/engine/rust-engine.ts';
import { editResult, movePacket, packetText, type CardInfo, type Move } from '../../src/simulator/move-check.ts';
import { PLANTED_MISTAKES, scoreAnswers, type KeyRow } from '../../src/simulator/move-check-grading.ts';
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
