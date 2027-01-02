import assert from 'node:assert/strict';
import test from 'node:test';

import { validateCardDefinition, type GameCardDefinition } from '../../src/engine/game.ts';

const minion = (extra: object): unknown => ({
  attack: 1, cardType: 'minion', defense: 1, manaCost: 0,
  thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...extra,
});
const spell = (cardType: string, extra: object): unknown => ({
  cardType, manaCost: 0, thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, ...extra,
});
const site = (extra: object): unknown => ({ cardType: 'site', elements: ['earth'], ...extra });
const magic = (program: object): unknown => spell('magic', { effectProgram: program });
const check = (card: unknown): void => validateCardDefinition(card as GameCardDefinition, 'card');
const special = (what: string) => ({ op: 'special', what });
const unit = { kind: 'unit', relation: 'anywhere', unitKind: 'minion' };

test('pushes, slides, pulls and steps that a card or two ask for', () => {
  check(magic({ effects: [{ op: 'choose-direction' }, special('push-all')] }));
  check(site({ genesisProgram: { effects: [{ op: 'choose-direction', sideways: true }, special('slide-column')] } }));
  check(magic({ effects: [
    { alliedOnly: true, kind: 'minion', only: 'elsewhere', op: 'choose-unit', optional: true, relation: 'anywhere' },
    special('recall-chosen'), { op: 'draw-card' }] }));
  check(minion({ genesisProgram: { effects: [special('haul-target')],
    selection: { ...unit, power: 'less-than-source', relation: 'adjacent' } } }));
  check(minion({ genesisProgram: { effects: [special('face-forward'), ...[1, 2].flatMap(() => [
    special('advance'), { excludeSource: true, op: 'choose-unit', relation: 'here' },
    { op: 'strike', recipients: 'chosen', striker: 'source' }])] } }));
  check(minion({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'choose-direction' },
    ...[1, 2, 3].flatMap(() => [special('advance'), { op: 'strike',
      recipients: { query: { area: 'source', excludeSource: true, untapped: true } }, striker: 'source' }])] } } }));
  check(minion({ atEndOfControllerTurnProgram: { effects: [{ op: 'may', then: 1 }, special('burrow-source')] } }));
  check(minion({ atEndOfControllerTurnProgram: { effects: [{ op: 'may', then: 1 },
    { op: 'submerge', recipients: { query: { area: 'source-site', kind: 'minion' } } }] } }));
  check(site({ activatedProgram: { limit: 'once-per-turn', program: { effects: [
    { area: 'empty-in-own-back-row', op: 'choose-site' }, { op: 'swap-sites', site: 'chosen' }] } } }));
  check(minion({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
    { area: 'empty-near-source', op: 'choose-site' }, special('hold-site'),
    { area: 'empty-near-source', op: 'choose-site' }, special('swap-held-site')] } } }));
  check(minion({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
    { kind: 'minion', only: 'wounded', op: 'choose-unit', relation: 'anywhere' },
    { layer: 'any', op: 'step', recipients: 'source', within: 'fly-to-target' }] } } }));
  check(magic({ selection: unit, effects: [
    { alliedOnly: true, kind: 'minion', only: 'stronger-than-target', op: 'choose-unit', relation: 'anywhere' },
    { layer: 'any', op: 'step', recipients: 'chosen', within: 'fly-to-target' },
    { op: 'strike', recipients: 'target', striker: 'chosen' }] }));
  check(minion({ genesisProgram: { effects: [
    { alliedOnly: true, excludeSource: true, kind: 'minion', only: 'weaker-than-source', op: 'choose-unit', relation: 'here' },
    { area: 'near-source', op: 'choose-site' }, { op: 'throw', recipients: 'chosen', site: 'chosen' }] } }));
  check(site({ genesisProgram: { selection: { kind: 'site', relation: 'source-body-of-water' },
    effects: [{ amount: 1, op: 'damage', recipients: { query: { area: 'location', kind: 'minion' } } }] } }));
  check(spell('artifact', { staticProgram: { effects: [{ amount: 1, op: 'mod-power',
    recipients: { area: 'source', controller: 'allied', kind: 'minion', relation: 'nearby' } }] } }));
});

test('a condition may skip a whole offer and nothing else', () => {
  const program = (then: number, inner: number): unknown => minion({ genesisProgram: { effects: [
    { condition: { 'fewer-sites-than-opponent': true }, op: 'if', then }, { op: 'may', then: inner },
    { amount: 1, op: 'heal', who: 'controller' }, { amount: 2, op: 'heal', who: 'controller' }] } });
  check(program(2, 1));
  check(program(3, 2));
  assert.throws(() => check(program(2, 2)), RangeError);
});

test('what is out of place is refused', () => {
  for (const effects of [
    [special('advance')], [special('haul-target')], [special('burrow-source')], [special('fly-away')],
    [{ op: 'choose-direction' }, special('push-all')],
    [{ only: 'stronger-than-target', op: 'choose-unit', relation: 'anywhere' }],
  ]) {
    assert.throws(() => check(minion({ genesisProgram: { effects } })), RangeError, JSON.stringify(effects));
  }
});
