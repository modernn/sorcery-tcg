import assert from 'node:assert/strict';
import test from 'node:test';
import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const site = (extra: object) => () =>
  validateCardDefinition({ cardType: 'site', elements: ['water'], ...extra } as GameCardDefinition, 'fixture');
const start = (...effects: object[]) => ({ atStartOfControllerTurnProgram: { effects } });
const end = (...effects: object[]) => ({ atEndOfControllerTurnProgram: { effects } });
const may = { op: 'may', then: 1 };
const pull = { op: 'pull', toward: 'source', through: 'region',
  recipients: { query: { area: 'source-body-of-water', kind: 'minion' } } };
const heavy = { op: 'if', then: 1,
  condition: { 'total-power': { query: { area: 'source', kind: 'minion' }, atLeast: 5 } } };
const sink = { op: 'submerge', recipients: { query: { area: 'source-site', kind: 'minion' } } };

test('a site pulls as a turn starts and submerges as it ends', () => {
  for (const card of [start(may, pull), start(pull), end(heavy, sink), end(sink)]) assert.doesNotThrow(site(card));
  for (const card of [end(pull), start(sink), start({ op: 'draw', zone: 'atlas', count: 1 }),
    end({ ...heavy, condition: { 'total-power': { query: { area: 'source', kind: 'minion' }, atLeast: 0 } } }, sink),
    { genesisProgram: { effects: [sink] } }]) {
    assert.throws(site(card), RangeError, JSON.stringify(card));
  }
});
