import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const drain = { effects: [{ amount: 1, op: 'lose-life', who: 'opponent' }] };
const card = (whenProgram: unknown, cardType = 'minion'): GameCardDefinition => ({
  cardType,
  manaCost: 0,
  thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  ...(cardType === 'minion' ? { attack: 1, defense: 1 } : {}),
  whenProgram,
}) as unknown as GameCardDefinition;
const check = (definition: GameCardDefinition): void => validateCardDefinition(definition, 'card');

test('a card may trigger when something happens elsewhere', () => {
  check(card({ program: drain, when: { 'minion-dies-nearby': { enemy: true } } }));
  check(card({ program: drain, when: { 'minion-dies-nearby': {} } }, 'artifact'));
  check(card({ program: drain, when: { 'player-draws': { opponent: true } } }));
  check(card({
    program: { effects: [{ op: 'give-ward', recipients: 'chosen' }] },
    when: { 'bearer-casts-magic-on-ally': {} },
  }, 'artifact'));
});

test('what the trigger does not give or is not worked out is refused', () => {
  for (const [whenProgram, kind] of [
    [{ program: drain, when: { 'minion-dies-nearby': { ally: true } } }, 'minion'],
    [{ program: drain, when: { 'source-damaged': {} } }, 'artifact'],
    [{ program: { effects: [{ op: 'give-ward', recipients: 'chosen' }] }, when: { 'source-damaged': {} } }, 'minion'],
    [{ program: { effects: [{ op: 'untap', recipients: 'source' }] }, when: { 'source-damaged': {} } }, 'minion'],
  ] as const) {
    assert.throws(() => check(card(whenProgram, kind)), RangeError, JSON.stringify(whenProgram));
  }
});
