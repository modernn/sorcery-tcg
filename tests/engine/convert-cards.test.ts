import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { after, before, describe, it } from 'node:test';

import type { JsonValue } from '../../src/authority/canonical-json.ts';
import { convertCard } from '../../src/commands/card-checks/convert.ts';
import { RARE_SHAPES } from '../../src/commands/card-checks/rare-shapes.ts';
import type { VerifiedCard } from '../../src/commands/card-checks/generate.ts';
import { convertCards, heldCards, readNotes, settledExtensions } from '../../src/commands/convert-cards.ts';
import { RustSessionClient } from '../../src/engine/rust-engine.ts';

type Json = Readonly<Record<string, JsonValue>>;
type Row = VerifiedCard & Readonly<{ cardId: string }>;
const you = [{ term: 'you' }];
const it1 = [{ term: 'it' }];
const water = [{ term: 'site' }, { term: 'water' }];
const damage = (n: number, recipients: JsonValue): Json => ({ op: 'damage', n, recipients });
const shot = (n: number, extra: Json = {}): Json => ({ op: 'projectile', hit: [damage(n, it1)], ...extra });
const strikeOr = (term: string): Json => ({
  control: 'if', condition: { cond: 'exists', of: [{ term: 'target' }] },
  effects: [{ op: 'strike', what: [{ term: 'target' }] }], else: [{ op: 'strike', what: [{ term }] }],
});
const things = { anyOf: [{ term: 'minion' }, { term: 'artifact' }] };
const firstHit = (n: number): Json => ({
  kind: 'replacement', trigger: [{ event: 'damaged', who: [{ term: 'self' }] }], limit: { limit: 'nth', n }, effects: [{ op: 'preventDamage' }],
});
const when = (event: string, who?: JsonValue): Json => ({ kind: 'triggered', trigger: [{ event, ...(who ? { who } : {}) }] });

function row(name: string, type: string, abilities: readonly JsonValue[], extra: Partial<Row> = {}): Row {
  const stats: Json = {
    minion: { attack: 1, cost: 2, defense: 3, elements: ['Fire'], rarity: 'Ordinary', subtypes: ['Mortal', 'Beast'], threshold: { fire: 1 } },
    magic: { cost: 2, elements: ['Fire'], threshold: { fire: 1 } },
    site: { elements: ['Water'], rarity: 'Exceptional', subtypes: [], threshold: { water: 1 } },
    aura: { cost: 2, elements: ['Water'], threshold: { water: 1 } },
    artifact: { cost: 2, elements: [], rarity: 'Elite', subtypes: [], threshold: {} },
    avatar: { attack: 1, defense: 1, elements: [], life: 20 },
  }[type]!;
  return { abilities, cardId: `invented-${name}`, keywords: [], name, notes: [], stats, type, ...extra };
}

const zone = (z: string): Json => ({ term: 'zone', z });
const knightly: Json = { anyOf: ['knight', 'sir', 'dame'].map((word) => ({ term: 'word', word })) };

/** A card that only has something going on all the time. */
const lasts = (type: string, ...effects: readonly Json[]): Row => row('x', type, [{ kind: 'static', effects }]);

/** Invented cards. Each joins parts the way no printed card is known to. */
const good: readonly (readonly [Row, Json])[] = [
  [row('plain', 'minion', [], { keywords: [{ keyword: 'airborne' }, { keyword: 'spellcaster', e: 'air' }] }), {
    airborne: true, attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', spellcaster: true,
    spellcasterElements: ['air'], subtypes: ['Beast', 'Mortal'], thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
  }],
  [row('volley', 'magic', [{
    kind: 'spell', effects: [{ control: 'repeat', n: 2, effects: [shot(4, { dir: 'same' })] }, { op: 'draw', deck: 'atlas', end: 'bottom' }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: 4 }, { op: 'projectile', amount: 4 },
      { op: 'draw', zone: 'atlas', count: 1, from: 'bottom' },
    ] },
  }],
  [row('borrowed strength', 'magic', [{
    kind: 'spell', effects: [{ op: 'modPower', n: 4, recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'unit' }], duration: { until: 'thisTurn' } }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: { effects: [
      { op: 'choose-unit', relation: 'anywhere', alliedOnly: true },
      { op: 'grant', amount: 4, modifier: 'power', recipients: 'chosen', duration: 'this-turn' },
    ] },
  }],
  [row('long rest', 'magic', [{ kind: 'spell', effects: [{ op: 'heal', n: 5 }] }]), {
    cardType: 'magic', elements: ['fire'], healController: 5, manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
  }],
  [row('fading ray', 'magic', [{
    kind: 'spell', effects: [{
      op: 'projectile', piercing: true, hit: [{
        control: 'if', condition: { cond: 'compare', op: 'le', a: { quantity: 'step' }, b: 1 },
        effects: [{
          op: 'damage', n: { quantity: 'sub', a: 6, b: { quantity: 'step' } },
          recipients: [{ term: 'other', than: [{ term: 'caster' }] }, { term: 'it' }, { term: 'upTo', n: 1 }],
        }],
      }],
    }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: [6, 5], piercing: true, optionalDamage: true },
    ] },
  }],
  [row('burst', 'magic', [{
    kind: 'spell', target: [[{ term: 'location' }, { term: 'within', n: 3, of: [{ term: 'caster' }] }]],
    effects: [damage(2, [{ term: 'enemy' }, { term: 'minion' }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    effectProgram: {
      effects: [{ op: 'damage', amount: 2, recipients: { query: { area: 'location', controller: 'enemy', kind: 'minion' } } }],
      selection: { kind: 'location', relation: { measured: 3 } },
    },
  }],
  [row('pool guard', 'minion', [
    { kind: 'static', effects: [{ op: 'modPower', n: 2, per: { quantity: 'count', of: [{ term: 'connected', via: water }, ...water] } }] },
    { ...when('endTurn', you), effects: [damage(1, [{ term: 'nearby' }, { term: 'other' }, { term: 'minion' }])] },
    { ...when('genesis'), effects: [{ op: 'draw', n: 1 }] },
    { kind: 'activated', cost: [{ cost: 'tap' }], effects: [shot(1)] },
  ]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    staticProgram: { effects: [{ op: 'mod-power', amount: 2, recipients: 'self', per: { bodyOfWater: 'source' } }] },
    atEndOfControllerTurnProgram: {
      effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'source', excludeSource: true, kind: 'minion', relation: 'nearby' } } }],
    },
    genesisProgram: { effects: [{ op: 'draw-card' }] },
    activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 1 }] } },
  }],
  [row('pond dweller', 'minion', [], {
    keywords: [{ keyword: 'waterbound' }],
    stats: { attack: 1, cost: 2, defense: 3, defenseInferred: true, elements: ['Water'], rarity: 'Elite', subtypes: ['Beast'] },
  }), {
    attack: 1, cardType: 'minion', rarity: 'elite', defense: 3, elements: ['water'], manaCost: 2, subtypes: ['Beast'],
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, waterbound: true,
  }],
  [row('rich lake', 'site', [], { stats: { elements: ['Water'], rarity: 'Unique', subtypes: ['Pond', 'Marsh'], threshold: { water: 2 } } }), {
    cardType: 'site', subtypes: ['Marsh', 'Pond'], elements: ['water'], siteAffinity: { air: 0, earth: 0, fire: 0, water: 2 }, uniqueOrLegendary: true,
  }],
  [row('quake', 'site', [{
    ...when('genesis'), target: [[{ term: 'site' }, { term: 'adjacent' }]],
    effects: [damage(3, [{ term: 'enemy' }, { term: 'minion' }, { term: 'atop', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'site', elements: ['water'], subtypes: [], genesisProgram: {
      effects: [{ op: 'damage', amount: 3, recipients: { query: { area: 'location', controller: 'enemy', kind: 'minion' } } }],
      selection: { kind: 'site', relation: 'adjacent' },
    },
  }],
  [row('spreading root', 'minion', [{ kind: 'static', effects: [{
    op: 'modPower', n: 1, per: { quantity: 'count', of: [{ term: 'site' }, { term: 'land' }, { term: 'connected', via: [{ term: 'site' }, { term: 'land' }] }] },
  }] }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    staticProgram: { effects: [{ op: 'mod-power', amount: 1, recipients: 'self', per: { connectedLand: 'source' } }] },
  }],
  [row('cold snap', 'minion', [{
    ...when('genesis'), target: [[{ term: 'unit' }, { term: 'adjacent' }]],
    effects: [{ op: 'disable', duration: { until: 'untilYourNextTurn' }, recipients: [{ term: 'target' }] }],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, genesisProgram: {
      effects: [{ op: 'disable', recipients: 'target', duration: 'until-your-next-turn' }],
      selection: { kind: 'unit', relation: 'adjacent' },
    },
  }],
  [row('reed caller', 'minion', [{
    kind: 'activated', cost: [{ cost: 'tap' }], effects: [
      { op: 'setTerrain', t: 'flooded', duration: { until: 'thisTurn' }, recipients: [
        { term: 'n', n: 1 }, { term: 'nearby', of: [{ term: 'connected', via: water }, { term: 'site' }] }, { term: 'site' }] },
      { op: 'tap', recipients: [{ term: 'minion' }, { term: 'at', of: it1 }, { term: 'kw', kw: 'submerge', not: true }] },
    ],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
      { op: 'choose-site', area: 'near-source-body-of-water' }, { op: 'flood-site', site: 'chosen', duration: 'this-turn' },
      { op: 'bind-unit-set', id: 0, query: { area: 'chosen-site', kind: 'minion', withoutKeyword: 'submerge' } }, { op: 'tap', recipients: { bound: 0 } },
    ] } },
  }],
  [row('sluice', 'site', [{
    kind: 'activated', condition: { cond: 'turnOf', who: you }, limit: { limit: 'oncePerTurn' }, effects: [
      { op: 'setTerrain', t: 'flooded', duration: { until: 'thisTurn' }, recipients: [{ term: 'site' }, { term: 'nearby', of: [...water.slice(0, 1), { term: 'connected', via: water }] }, { term: 'n', n: 1 }] }],
  }]), {
    cardType: 'site', elements: ['water'], subtypes: [], activatedProgram: { limit: 'once-per-turn', program: { effects: [
      { op: 'choose-site', area: 'near-source-body-of-water' }, { op: 'flood-site', site: 'chosen', duration: 'this-turn' }] } },
  }],
  [row('tide', 'aura', [{ kind: 'static', effects: [{ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'site' }, { term: 'affected' }] }] }]), {
    affectedSitesAreFlooded: true, cardType: 'aura', elements: ['water'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 0, water: 1 },
  }],
  [row('balm', 'magic', [{
    kind: 'spell', effects: [{ control: 'foreach', of: [{ term: 'minion' }, { term: 'enemy' }], effects: [{
      op: 'heal', recipients: it1, n: { quantity: 'count', of: [...water, { term: 'connected', via: water, of: it1 }] },
    }] }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: { effects: [{
      op: 'heal-units', amount: { bodyOfWater: 'recipient' }, recipients: { query: { area: { realm: {} }, controller: 'enemy', kind: 'minion' } },
    }] },
  }],
  [row('ring', 'magic', [{
    kind: 'spell', target: [[{ term: 'within', n: 2, of: [{ term: 'caster' }] }, { term: 'location' }]],
    effects: [damage(1, [{ term: 'unit' }, { term: 'other', than: [{ term: 'caster' }] }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'location', excludeCaster: true } } }],
      selection: { kind: 'location', relation: { measured: 2 } },
    },
  }],
  [row('sparring partner', 'minion', [{
    ...when('startTurn', you), target: [[{ term: 'minion' }, { term: 'nearby' }, { term: 'other' }, { term: 'upTo', n: 1 }]],
    effects: [strikeOr('self')],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, atStartOfControllerTurnProgram: {
      effects: [
        { op: 'if', condition: { 'target-declared': true }, then: 1 }, { op: 'strike', striker: 'source', recipients: 'target' },
        { op: 'if', condition: { 'target-declared': false }, then: 1 }, { op: 'strike', striker: 'source', recipients: 'source' },
      ],
      optionalSelection: true, selection: { kind: 'unit', excludeSource: true, relation: 'nearby', unitKind: 'minion' },
    },
  }],
  [row('regrower', 'minion', [{
    ...when('damaged', [{ term: 'self' }]), condition: { cond: 'exists', of: [{ term: 'self' }, { term: 'diedThisTurn', not: true }] },
    effects: [{ op: 'heal', n: 99, recipients: [{ term: 'self' }] }],
  }], { keywords: [{ keyword: 'movement', n: 2 }, { keyword: 'landbound' }] }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], landbound: true, manaCost: 2, movementBonus: 2, ordinary: true, rarity: 'ordinary',
    subtypes: ['Beast', 'Mortal'], thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    afterSurvivingDamageProgram: { effects: [{ op: 'heal-units', recipients: 'source', amount: { damage: 'recipient' } }] },
  }],
  [row('river proof', 'minion', [{ kind: 'replacement', effects: [{ op: 'preventDamage', from: [{ term: 'sub', type: 'river' }] }] }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    staticProgram: { effects: [{ op: 'prevent-damage', recipients: 'self', from: { site: { subtype: 'River' } } }] },
  }],
  [row('thick skin', 'minion', [firstHit(1)], { keywords: [{ keyword: 'charge' }] }), {
    attack: 1, cardType: 'minion', charge: true, defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
    staticProgram: { effects: [{ op: 'prevent-damage', recipients: 'self', limit: 'first-each-turn' }] },
  }],
  [row('sly eddy', 'magic', [{
    kind: 'spell', target: [[{ term: 'within', n: 1, of: [{ term: 'caster' }] }, { term: 'location' }]],
    effects: [{ op: 'submerge', recipients: [{ term: 'at', of: [{ term: 'target' }] }, things] }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'submerge', recipients: { query: { area: 'location', kind: 'minion-or-artifact' } } }],
      selection: { kind: 'location', relation: { measured: 1 } },
    },
  }],
  [row('deluge', 'magic', [{ kind: 'spell', effects: [{ op: 'submerge', recipients: [things, { term: 'atop', of: water }] }, { op: 'draw' }] }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'submerge', recipients: { query: { area: 'realm', kind: 'minion-or-artifact' } } }, { op: 'draw-card' }],
    },
  }],
  [row('wide tide', 'magic', [{ kind: 'spell', effects: [
    { op: 'setTerrain', t: 'flooded', duration: { until: 'thisTurn' }, recipients: [{ term: 'site' }, { term: 'adjacent', of: water }] }, { op: 'draw' }] }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'flood-sites', sites: { query: { area: 'realm', controller: 'any', adjacentTo: 'water' } }, duration: 'this-turn' }, { op: 'draw-card' }],
    },
  }],
  [row('anchor', 'magic', [{ kind: 'spell', target: [[things]], effects: [{ op: 'submerge', recipients: [{ term: 'target' }] }, { op: 'draw' }] }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'submerge', recipients: 'target' }, { op: 'draw-card' }], selection: { kind: 'minion-or-artifact', relation: 'anywhere' },
    },
  }],
  [row('pacifist', 'minion', [{
    kind: 'static', condition: { cond: 'exists', of: [{ term: 'self' }, { term: 'defending' }] }, effects: [{ op: 'cant', act: 'strikeBack' }],
  }], { keywords: [{ keyword: 'ward' }] }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, ward: true,
    staticProgram: { effects: [{ op: 'cannot', act: 'strike-back', recipients: 'self' }] },
  }],
  [row('press gang', 'minion', [{
    ...when('startTurn', you), target: [[{ term: 'power', op: 'lt', n: { quantity: 'power' } }, { term: 'minion' }, { term: 'nearby' }]],
    effects: [{ control: 'may', effects: [{ op: 'teleport', to: [{ term: 'here' }], recipients: [{ term: 'target' }] }] }, { op: 'draw' }],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, atStartOfControllerTurnProgram: {
      effects: [{ op: 'may', then: 1 }, { op: 'teleport', recipients: 'target', destination: 'source' }, { op: 'draw-card' }],
      selection: { kind: 'unit', power: 'less-than-source', relation: 'nearby', unitKind: 'minion' },
    },
  }],
  [row('duel', 'minion', [{ ...when('genesis'), target: [[{ term: 'unit' }, { term: 'adjacent' }]], effects: [{ op: 'strike', what: [{ term: 'target' }] }] }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, genesisProgram: {
      effects: [{ op: 'strike', striker: 'source', recipients: 'target' }], selection: { kind: 'unit', relation: 'adjacent' },
    },
  }],
  [row('whirlpool', 'magic', [{
    kind: 'spell', target: [[{ term: 'water' }, { term: 'site' }]],
    effects: [{ op: 'submerge', recipients: [things, { term: 'at', of: [{ term: 'target' }] }] }, { op: 'draw' }],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'submerge', recipients: { query: { area: 'location', kind: 'minion-or-artifact' } } }, { op: 'draw-card' }],
      selection: { kind: 'site', relation: 'anywhere', terrain: 'water' },
    },
  }],
  [row('geyser', 'site', [{
    kind: 'activated', cost: [{ cost: 'sacrifice' }], condition: { cond: 'threshold', e: 'water', n: 2 },
    effects: [damage(1, [{ term: 'minion' }, { term: 'at', of: [{ term: 'site' }, { term: 'nearby' }] }])],
  }]), {
    cardType: 'site', elements: ['water'], subtypes: [], activatedProgram: {
      cost: [{ cost: 'sacrifice-self' }], requires: { affinity: 'water', atLeast: 2 },
      program: { effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'sites-near-source', kind: 'minion' } } }] },
    },
  }],
  [row('spring bearer', 'minion', [
    { kind: 'static', effects: [{ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'site' }, { term: 'here' }] }] },
    { ...when('genesis'), effects: [{ op: 'draw' }] },
  ]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], genesisProgram: { effects: [{ op: 'draw-card' }] }, manaCost: 2, ordinary: true, rarity: 'ordinary',
    staticProgram: { effects: [{ op: 'flood', site: 'source' }] }, subtypes: ['Beast', 'Mortal'], thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
  }],
  [row('hook', 'magic', [{
    kind: 'spell', target: [[{ term: 'water' }, { term: 'site' }]], effects: [
      { op: 'draw', deck: 'spellbook' },
      { op: 'drag', to: [{ term: 'target' }], recipients: [{ term: 'minion' }, { term: 'region', r: 'surface' }, { term: 'adjacent', of: [{ term: 'target' }] }, { term: 'n', n: 1 }] },
    ],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [
        { op: 'draw', count: 1, zone: 'spellbook' }, { op: 'choose-unit', from: 'target', kind: 'minion', relation: 'adjacent' },
        { op: 'pull', recipients: 'chosen', through: 'region', toward: 'target' },
      ],
      selection: { kind: 'site', relation: 'anywhere', terrain: 'water' },
    },
  }],
  [row('current', 'site', [{
    ...when('genesis'), target: [[{ term: 'unit' }, { term: 'at', of: [{ term: 'site' }, { term: 'connected', via: water }] }]],
    effects: [{ op: 'move', n: 1, to: [{ term: 'site' }, { term: 'connected', via: water }], recipients: [{ term: 'target' }] }],
  }], { stats: { elements: ['Water', 'Air'], subtypes: [], threshold: { air: 1, water: 1 } } }), {
    cardType: 'site', elements: ['water', 'air'], subtypes: [], genesisProgram: {
      effects: [{ op: 'step', layer: 'same', recipients: 'target', within: 'body-of-water' }], selection: { kind: 'unit', relation: 'source-body-of-water' },
    },
  }],
  [row('pack mother', 'minion', [
    { kind: 'static', effects: [{ op: 'modPower', n: 2, recipients: [{ term: 'sub', type: 'beast' }, { term: 'other' }] }] },
    { kind: 'static', effects: [{ op: 'gainControl', recipients: [{ term: 'sub', type: 'beast' }] }] },
  ]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, staticProgram: { effects: [
      { op: 'mod-power', amount: 2, recipients: { area: { realm: {} }, excludeSource: true, kind: 'minion', subtype: 'Beast' } },
      { op: 'gain-control', recipients: { area: { realm: {} }, kind: 'minion', subtype: 'Beast' } },
    ] },
  }],
  [row('drill troll', 'minion', [{
    kind: 'static', effects: [{ op: 'modPower', n: 1, recipients: [{ term: 'unit' }, { term: 'nearby' }, { term: 'sub', type: 'troll' }, { term: 'ally' }, { term: 'other' }] }],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, staticProgram: { effects: [
      { op: 'mod-power', amount: 1, recipients: { area: 'source', controller: 'allied', excludeSource: true, kind: 'minion', relation: 'nearby', subtype: 'Troll' } },
    ] },
  }],
  [row('study', 'magic', [{ kind: 'spell', effects: [{ op: 'draw', n: 3 }] }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: { effects: [{ op: 'draw-card', count: 3 }] },
  }],
  [row('drake fire', 'magic', [{
    kind: 'spell', target: [[{ term: 'location' }, {
      anyOf: [{ term: 'nearby', of: [{ term: 'caster' }] }, { term: 'nearby', of: [{ term: 'sub', type: 'dragon' }, { term: 'ally' }] }],
    }]], effects: [damage(2, [{ term: 'minion' }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), {
    cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, effectProgram: {
      effects: [{ op: 'damage', amount: 2, recipients: { query: { area: 'location', kind: 'minion' } } }],
      selection: { kind: 'location', relation: 'nearby', orNear: { kind: 'minion', controller: 'allied', subtype: 'Dragon' } },
    },
  }],
  [row('breacher', 'minion', [{
    kind: 'activated', cost: [{ cost: 'tap' }], effects: [
      { op: 'surface', recipients: [{ term: 'self' }, { term: 'region', r: 'underwater' }] },
      { control: 'ifdo', effects: [{ control: 'foreach', of: [{ term: 'enemy' }, { term: 'minion' }, { term: 'adjacent' }], effects: [{ op: 'strike', what: it1 }] }] },
      { op: 'draw' },
    ],
  }], { keywords: [{ keyword: 'submerge' }] }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', submerge: true, subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
      { op: 'surface', recipients: 'source' }, { op: 'if', condition: { 'source-surfaced': true }, then: 1 },
      { op: 'strike', striker: 'source', recipients: { query: { area: 'source', controller: 'enemy', kind: 'minion', relation: 'adjacent' } } },
      { op: 'draw-card' },
    ] } },
  }],
  [row('fuelled', 'minion', [{
    kind: 'replacement', trigger: [{ event: 'damaged', who: [{ term: 'self' }], by: [{ term: 'element', e: 'water' }] }],
    effects: [{ op: 'instead', do: [{ op: 'modPower', n: 3, duration: { until: 'thisTurn' } }] }],
  }]), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
    thresholds: { air: 0, earth: 0, fire: 1, water: 0 }, staticProgram: { effects: [{
      op: 'replace-damage', recipients: 'self', from: { element: 'water' }, with: { gain: 'power', amount: 3, duration: 'this-turn' },
    }] },
  }],
  [row('host', 'avatar', [{
    kind: 'activated', cost: [{ cost: 'tap' }], effects: [{ control: 'choose', n: 1, modes: [[{ op: 'draw', deck: 'atlas' }], [
      { op: 'playSite', recipients: [{ term: 'n', n: 1 }, { term: 'mine' }, { term: 'site' }, { term: 'zone', z: 'hand' }] },
    ]] }],
  }]), { attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20 }],
];

const fire = { air: 0, earth: 0, fire: 1, water: 0 };
const spell = (name: string, body: Json, facts: Json): readonly [Row, Json] => [
  row(name, 'magic', [{ kind: 'spell', ...body }]), { cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: fire, ...facts },
];
const minion = (name: string, ability: Json, facts: Json): readonly [Row, Json] => [
  row(name, 'minion', [ability]),
  { attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'], thresholds: fire, ...facts },
];
const caster = [{ term: 'caster' }];
const atTarget = { term: 'at', of: [{ term: 'target' }] };
const disabledUntil = (event: string): Json => ({
  ...when('genesis'), effects: [{ op: 'disable', duration: { until: 'untilEvent', ability: { ...when(event, [{ term: 'self' }]), effects: [] } } }],
});
const doomed = (rarity: string): Json[] => [
  { kind: 'static', effects: [{ op: 'restrictPlacement', to: [{ term: 'site' }, { anyOf: [{ term: 'rarity', r: 'ordinary' }, { term: 'rarity', r: rarity }] }] }] },
  { ...when('startTurn', you), effects: [
    { op: 'destroy', recipients: [{ term: 'minion' }, { term: 'atop', of: [{ term: 'site' }, { term: 'here' }] }] },
    { op: 'destroy', recipients: [{ term: 'site' }, { term: 'here' }] }, { op: 'destroy' },
  ] },
];
const r1 = [{ term: 'ref', label: 'r1' }];
const rolls = (n: number): Json[] => [
  { kind: 'static', effects: [{ op: 'select', as: 'r1' }] },
  { kind: 'static', effects: [{ op: 'grantAbility', recipients: [{ term: 'unit' }, { term: 'here' }], ability: {
    kind: 'activated', cost: [{ cost: 'tap' }], effects: [
      { op: 'push', n: 99, dir: 'cardinal', recipients: r1 },
      { op: 'damage', n, by: r1, recipients: [{ term: 'unit' }, { term: 'other' }, { term: 'path', of: r1 }] },
    ],
  } }] },
];

/** Older engine facts: one ability, or one whole card, each. */
const older: readonly (readonly [Row, Json])[] = [
  spell('close hit', { target: [[{ term: 'unit' }, { term: 'nearby', of: caster }]], effects: [damage(6, [{ term: 'target' }])] },
    { effectProgram: { effects: [{ op: 'damage', amount: 6, recipients: 'target' }], selection: { kind: 'unit', relation: 'nearby' } } }),
  spell('emptied pool', {
    target: [[{ term: 'water' }, { term: 'site' }, { term: 'within', n: 2, of: caster }]], effects: [{ op: 'destroy', recipients: [{ term: 'minion' }, atTarget] }],
  }, { destroyMinionsAtWaterSiteWithinTwoSteps: true }),
  spell('dug in', { target: [[things]], effects: [{ op: 'burrow', recipients: [{ term: 'target' }] }] }, { burrowTargetMinionOrArtifact: true }),
  spell('cleared away', {
    target: [[{ term: 'location' }, { term: 'within', n: 2, of: caster }]],
    effects: [{ op: 'destroy', recipients: [atTarget, { anyOf: [{ term: 'aura' }, { term: 'artifact' }] }] }],
  }, { destroyArtifactsAndAurasAtLocationWithinTwoSteps: true }),
  spell('stray spark', {
    target: [[{ term: 'location' }]], effects: [damage(7, [{ term: 'unit' }, { term: 'random' }, atTarget, { term: 'n', n: 1 }])],
  }, { damageRandomUnitAtLocation: 7 }),
  spell('new ground', { effects: [{ op: 'draw', deck: 'atlas' }, { control: 'may', effects: [{
    op: 'playSite', recipients: [{ term: 'site' }, { term: 'land' }, { term: 'mine' }, { term: 'n', n: 1 }, { term: 'zone', z: 'hand' }],
  }] }] }, { drawSiteThenMayPlayLandSite: true }),
  spell('sharp haste', { effects: [
    { op: 'grantKw', kw: 'charge', recipients: [{ term: 'ally' }, { term: 'minion' }, { term: 'n', n: 1 }], duration: { until: 'thisTurn' } },
    { op: 'draw', deck: 'atlas' },
  ] }, { effectProgram: { effects: [
    { op: 'choose-unit', relation: 'anywhere', alliedOnly: true, kind: 'minion' },
    { op: 'grant', recipients: 'chosen', modifier: 'charge', duration: 'this-turn', amount: 1 }, { op: 'draw', count: 1, zone: 'atlas' },
  ] } }),
  minion('sleeper', disabledUntil('damaged'), { genesisDisableSelfUntilDamaged: true }),
  minion('free shot', { kind: 'activated', limit: { limit: 'oncePerTurn' }, condition: { cond: 'turnOf', who: you }, effects: [shot(2)] },
    { activatedProgram: { limit: 'once-per-turn', program: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 2 }] } } }),
  [row('dropper', 'minion', [
    { kind: 'static', effects: [{ op: 'allow', act: 'summon', at: [{ term: 'site' }] }, { op: 'cantBe', act: 'damaged', by: [{ term: 'magic' }] }] },
  ], { keywords: [{ keyword: 'ranged' }] }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', preventsDamageFrom: 'magic', ranged: true,
    subtypes: ['Beast', 'Mortal'], summonToAnySite: true, thresholds: fire,
  }],
  [row('two schools', 'minion', [], { keywords: [{ keyword: 'spellcaster', e: 'air/fire' }] }), {
    attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', spellcaster: true,
    spellcasterElements: ['fire', 'air'], subtypes: ['Beast', 'Mortal'], thresholds: fire,
  }],
  [row('gatehouse', 'site', [{
    kind: 'static', condition: { cond: 'exists', of: [{ term: 'minion' }, { term: 'atop' }] },
    effects: [{ op: 'cant', act: 'enter', at: [{ term: 'here' }], recipients: [{ term: 'minion' }, { term: 'grounded' }] }],
  }, { kind: 'activated', cost: [{ cost: 'sacrifice' }], effects: [{ op: 'destroy', recipients: [{ term: 'site' }, { term: 'nearby' }, { term: 'n', n: 1 }] }] }],
  { stats: { elements: ['Water'], rarity: 'Elite', subtypes: [], threshold: { water: 1 } } }), {
    blocksGroundMinionEntryWhileMinionAtop: true, cardType: 'site', elements: ['water'], sacrificeToDestroyNearbySite: true, subtypes: [], uniqueOrLegendary: true,
  }],
  [row('doom', 'aura', doomed('exceptional')), {
    atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf: true, cardType: 'aura', elements: ['water'], manaCost: 2,
    thresholds: { air: 0, earth: 0, fire: 0, water: 1 },
  }],
  [row('log', 'artifact', rolls(4)), {
    cardType: 'artifact', elements: [], manaCost: 2, rarity: 'elite', subtypes: [], thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath: 4,
  }],
];

/** The engine has this as one fact with a fixed number, so there is nothing to vary. */
const wanders = (n: number): Json[] => [
  { kind: 'static', effects: [{ op: 'restrictCast', to: [{ term: 'site' }, { term: 'n', n: 1 }, { term: 'nearby', of: [{ term: 'caster' }] }] }] },
  { ...when('endTurn', [{ term: 'player' }]), effects: [damage(n, [{ term: 'unit' }, { term: 'here' }]), {
    control: 'if', condition: { cond: 'exists', of: [{ term: 'location' }, { term: 'adjacent' }, { term: 'visited', not: true }] },
    effects: [{ op: 'move', to: [{ term: 'adjacent' }, { term: 'visited', not: true }] }], else: [{ op: 'destroy' }],
  }] },
];

const MINION: Json = {
  attack: 1, cardType: 'minion', defense: 3, elements: ['fire'], manaCost: 2, ordinary: true, rarity: 'ordinary', subtypes: ['Beast', 'Mortal'],
  thresholds: { air: 0, earth: 0, fire: 1, water: 0 },
};
const MAGIC: Json = { cardType: 'magic', elements: ['fire'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 1, water: 0 } };
const nap = { until: 'untilYourNextTurn' };
const disables = 'until-your-next-turn';
const broken = [{ anyOf: [{ term: 'disabled' }, { term: 'artifact' }] }, things];
const target = [{ term: 'target' }];
const breaking = { kind: 'activated', cost: [{ cost: 'breakKw', kw: 'stealth' }] };
const eachTurn = { kind: 'activated', limit: { limit: 'oncePerTurn' }, condition: { cond: 'turnOf', who: you } };
const away = [{ term: 'location' }, { term: 'nearby', of: [{ term: 'unit' }, { term: 'ally' }], not: true }];
const origin = [{ term: 'caster' }];
const next = [{ term: 'ref', label: 'ahead' }];
const anySquare = { anyOf: [{ term: 'void' }, { term: 'site' }] };
const aheadOf = (word: string): Json => ({
  op: 'select', as: 'ahead', recipients: [{ term: 'n', n: 1 }, anySquare, { term: 'adjacent', of: origin }, { term: word, of: origin, not: true }],
});
const siteHit = (n: number, ...where: readonly JsonValue[]): Json =>
  damage(n, [{ term: 'unit' }, { term: 'other', than: origin }, { term: 'at', of: [{ term: 'site' }, ...where] }]);
const gush = (n: number): Json[] => [
  aheadOf('at'), siteHit(n, { term: 'at', of: origin }), siteHit(7, { term: 'at', of: next }),
  siteHit(6, { term: 'adjacent', of: next }, { term: 'nearby', of: origin, not: true }),
];
const sameRegion = { term: 'same', prop: 'region', as: origin };
const fan = [anySquare, { term: 'adjacent', of: next }, { term: 'place', of: origin, not: true }];
const puff = (until: string): Json[] => [
  aheadOf('place'), damage(7, [sameRegion, { term: 'unit' }, { term: 'at', of: next }]),
  damage(5, [sameRegion, { term: 'unit' }, { term: 'at', of: [...fan, { term: 'other', than: next }] }]),
  { op: 'disable', duration: { until }, recipients: [sameRegion, { term: 'unit' }, { term: 'at', of: fan }] },
];
const coldShot = (of: string): Json => ({ op: 'projectile', hit: [
  damage(5, it1), { op: 'disable', duration: nap, recipients: [{ term: 'unit' }, { term: 'adjacent', of: [{ term: of }] }] },
] });
const summoned = (term: string): Json => ({ control: 'may', effects: [
  { op: 'toZone', z: 'hand', recipients: [{ term: 'minion' }, { term, ...(term === 'n' ? { n: 1 } : {}) }, { term: 'here' }] },
] });
const corner = (period: string): Json => ({
  ...when('enters', [{ term: 'self' }]), trigger: [{ event: 'enters', who: [{ term: 'self' }], at: [{ term: 'corner' }] }],
  limit: { limit: 'nth', n: 1, period, per: 'corner' }, effects: [{ op: 'draw', n: 2 }],
});
const eddy = (z: string): Json => ({
  kind: 'triggered', trigger: [{ event: 'enters', who: [{ term: 'minion' }], at: [{ term: 'water' }, { term: 'site' }, { term: 'affected' }] }],
  effects: [{ op: 'submerge', recipients: [{ term: 'ev' }] }, { op: 'toZone', z }],
});
const offered = (...effects: readonly JsonValue[]): Json => ({ kind: 'spell', effects });
const given = (n: number, deck: string): Json[] => [
  { op: 'sacrifice', recipients: [{ term: 'site' }, { term: 'ally' }, { term: 'n', n: 1 }] },
  { control: 'if', condition: { cond: 'done' }, effects: [{ op: 'draw', n, deck }] },
];
const rallied = (term: string): Json => ({
  kind: 'spell', target: [[{ term: 'water' }, { term: 'site' }]], effects: [
    { op: 'move', n: 1, toward: target, recipients: [{ term: 'minion' }, { term, of: target }] },
    { op: 'submerge', recipients: [{ term: 'minion' }, { term: 'at', of: target }] },
  ],
});
const chill = (who: string): Json => ({
  ...when('genesis'), target: [[{ term: 'location' }, { term: 'adjacent' }]], effects: [
    damage(4, [{ term: 'minion' }, { term: 'at', of: target }]),
    { op: 'disable', duration: nap, recipients: [{ term: who }, { term: 'at', of: target }] },
  ],
});
const beckon = (whose: string): Json => ({
  ...eachTurn, target: [[{ term: 'unit' }, { term: whose }, { term: 'nearby' }]], effects: [
    { op: 'move', n: 1, toward: [{ term: 'here' }], recipients: target },
    { control: 'if', condition: { cond: 'exists', of: [{ term: 'target' }, { term: 'tapped', not: true }] }, effects: [{ op: 'tap', recipients: target }] },
  ],
});
const lit = (kw: string): Json => ({
  kind: 'static', condition: { cond: 'exists', of: [{ term: 'self' }, { term: 'kw', kw: 'stealth' }] }, effects: [{ op: 'grantKw', kw }],
});
const buried = (extra: readonly JsonValue[]): Json => ({
  kind: 'activated', cost: [{ cost: 'banish', of: [{ term: 'minion' }, { term: 'n', n: 1 }, { term: 'zone', z: 'cemetery' }, ...extra] }, { cost: 'tap' }],
  target: [[{ term: 'location' }, { term: 'within', n: 2 }]], effects: [damage(4, [{ term: 'unit' }, { term: 'at', of: target }])],
});

const connects = (edge: string, ...movers: readonly JsonValue[]): Json => ({ kind: 'static', effects: [{ op: 'connectEdges', edge, movers }] });
const ownShots = [{ term: 'createdBy' }, { term: 'projectile' }];
const stilled = (word: string): Json => ({
  kind: 'static', effects: [{ op: 'disable', recipients: [things, { term: word, of: [{ term: 'affected' }, { term: 'site' }] }] }],
});
const roused = (n: number): Json => ({ ...when('damaged', [{ term: 'self' }]), limit: { limit: 'nth', n }, effects: [{ op: 'untap' }] });
const unharmed = (act: string): Json => ({
  kind: 'replacement', condition: { cond: 'exists', of: [{ term: act }, { term: 'self' }] }, effects: [{ op: 'preventDamage' }],
});
const raised = (op: string, e: string, one: string, two: string): Json => {
  const held = (element: string): Json => ({ quantity: 'threshold', e: element, of: you });
  const [a, b] = [held(one), held(two)];
  return { kind: 'static', condition: { cond: 'compare', op, a, b }, effects: [{ op: 'gainAffinity', e, n: { quantity: 'absDiff', a, b } }] };
};
const plain = { stats: { elements: ['None'], subtypes: [], threshold: {} } };

const whileHere = { until: 'while', c: { cond: 'exists', of: [{ term: 'self' }] } };
const gone = (...at: readonly JsonValue[]): Json => ({ until: 'untilEvent', ability: {
  kind: 'triggered', trigger: [{ event: 'leaves', who: [{ term: 'self' }], ...(at.length > 0 ? { at } : {}) }], effects: [],
} });
const hushed = (until: string): Json => ({
  ...when('genesis'), effects: [{ op: 'silence', recipients: [{ term: 'nearby' }, { term: 'site' }], duration: { until } }],
});
const dulled = (...more: readonly JsonValue[]): Json => ({
  ...when('genesis'), target: [[{ term: 'adjacent' }, { term: 'site' }]], effects: [{ op: 'silence', recipients: target, duration: whileHere }, ...more],
});
const barren = (r: string): Json => ({ op: 'provideNone', r, recipients: target, duration: whileHere });
const gripped = (duration: Json): Json => ({ ...when('endTurn', you), effects: [
  { op: 'disable', recipients: [{ term: 'here' }, { term: 'minion' }, { term: 'other' }], duration },
  { op: 'disable', recipients: [{ term: 'here' }, { term: 'site' }], duration },
] });
const drawOrPlay = (deck: string): Json => ({ ...when('genesis'), effects: [{ control: 'choose', n: 1, modes: [
  [{ op: 'draw', deck }], [{ op: 'playSite', recipients: [{ term: 'n', n: 1 }, { term: 'mine' }, { term: 'site' }, { term: 'zone', z: 'hand' }] }],
] }] });
const worse = (near: string): Json => ({ ...when('genesis'), effects: [{ op: 'grantAbility', duration: { until: 'thisTurn' }, ability: {
  kind: 'replacement', trigger: [{ event: 'damaged', who: [{ term: near }, { term: 'unit' }] }], effects: [{ op: 'addAmount', n: 3 }],
} }] });
const scorched = (place: string): Json => ({
  kind: 'triggered', trigger: [{ event: 'leaves', who: [{ term: 'self' }], at: [{ term: place }] }],
  effects: [damage(4, [{ term: 'at', of: [{ term: 'evObject' }] }, { term: 'unit' }])],
});
/** A tail swung to one side, for each way it can face. The first way may be written down wrong. */
const swing = (first = 3): Json => {
  const ways = ['north', 'east', 'south', 'west'];
  const beside = (dir: string, of?: JsonValue): JsonValue => [
    anySquare, { term: 'inDirection', dir, ...(of ? { of } : {}) }, { term: 'adjacent', ...(of ? { of } : {}) }];
  const hit = (n: number, of: JsonValue): Json => damage(n, [{ term: 'at', of }, { term: 'same', prop: 'region' }, { term: 'unit' }]);
  return { kind: 'activated', cost: [{ cost: 'tap' }], effects: [{ control: 'choose', n: 1, modes: ways.map((dir, index) => {
    const left = beside(ways[(index + (index === 0 ? first : 3)) % 4]!);
    const right = beside(ways[(index + 1) % 4]!);
    return [hit(6, left), hit(5, beside(dir, left)), hit(3, beside(dir)), hit(2, beside(dir, right))];
  }) }] };
};
const refuses = (act: string): Json => ({ kind: 'static', effects: [{ op: 'cantBe', act }] });
const automaton = { stats: { attack: 2, cost: 3, defense: 4, elements: ['None'], rarity: 'Elite', subtypes: ['Automaton'], threshold: {} } };
const ownDraw = (who: string): Json => ({ ...when('genesis'), effects: [
  { op: 'draw', deck: 'spellbook', to: 'separateHand' }, { op: 'onlyCastBy', who: [{ term: who }], recipients: it1 }] });
const column = (dir: string): Json => {
  const named = (index: number): Json[] => [{ term: 'ref', label: `q${index}` }];
  return offered(
    ...[0, 1, 2, 3].map((index) => ({ op: 'select', as: `q${index}`, recipients: index === 0
      ? [{ term: 'backRow' }, anySquare, { term: 'same', prop: 'column', as: origin }]
      : [anySquare, { term: 'adjacent', of: named(index - 1) }, { term: 'inDirection', dir, of: named(index - 1) }] })),
    ...[0, 1, 2, 3].map((index) => {
      const site = [{ term: 'site' }, { term: 'at', of: named(index) }];
      const who = [{ term: 'controller', of: site }];
      return { op: 'playSite', by: who, replace: site, recipients: [{ term: 'ownedBy', who }, { term: 'top', deck: 'atlas' }] };
    }),
  );
};

/** A Trap, face down until mana springs it once. */
const snare = (effects: readonly JsonValue[], more: Json = {}, extra: object = {}): Row =>
  row('snare', 'site', [{ kind: 'activated', cost: [{ cost: 'mana', n: 2 }], effects: [...effects], ...more }], {
    keywords: [{ keyword: 'trap' }], stats: { elements: ['Earth'], rarity: 'Ordinary', subtypes: [], threshold: { earth: 1 } }, ...extra,
  });
const sprung = (program: Json, requires: Json = {}): Json => ({
  cardType: 'site', elements: ['earth'], ordinary: true, subtypes: [], trap: true,
  activatedProgram: { limit: 'once-per-game', cost: [{ cost: 'mana', amount: 2 }], ...requires, program },
});
const beside: Json = { term: 'adjacent' };
const minions: Json = { term: 'minion' };
const held = [minions, { term: 'at', of: it1 }];
const stuck = { anyOf: [{ term: 'disabled' }, { term: 'kw', kw: 'immobile' }] };
const drift = (word: string, ...who: readonly Json[]): Json[] => [
  { op: 'select', recipients: [{ term: 'site' }, { term: 'n', n: 1 }, beside] }, { op: word, recipients: held }, { op: 'skipUntap', recipients: [...held, ...who] },
];
const toss = (term: string, by = 'flying'): Json => ({
  op: 'move', by, to: [{ term: 'site' }, { term: 'nearby' }], recipients: [{ term }, { term: 'atop' }, { term: 'n', n: 1 }] });
const burst = (n: number, last = 4): Json => ({ control: 'choose', n, modes: ['west', 'north', 'east', 'south'].map((dir) =>
  [{ op: 'projectile', dir, hit: [damage(dir === 'south' ? last : 4, it1)] }]) });
const trade = (...where: readonly Json[]): Json => ({ op: 'swap', with: [{ term: 'site' }, { term: 'other' }, { term: 'n', n: 1 }, ...where] });
const slip = (dir: string): Json => ({ op: 'flow', dir, carry: [{ term: 'unit' }, { term: 'region', r: 'surface' }], effects: [
  { op: 'disable', recipients: it1, duration: { until: 'untilYourNextTurn' } }] });
const everyTurn: Json = { kind: 'activated', limit: { limit: 'oncePerTurn' }, condition: { cond: 'turnOf', who: [{ term: 'you' }] } };
const flood = (...extra: readonly Json[]): Json => damagePlace({ term: 'connected', via: [{ term: 'water' }, { term: 'site' }] }, { term: 'site' }, { term: 'water' }, ...extra);
function damagePlace(...of: readonly Json[]): Json { return { term: 'at', of: [...of] }; }
const tide = (n = 1): Json => ({ op: 'move', n, by: 'forced', toward: [{ term: 'here' }], recipients: [minions, flood()] });
const thaw = (op = 'ge'): Json => ({
  ...when('endTurn', [{ term: 'you' }]), condition: { cond: 'compare', op, b: 7, a: { quantity: 'total', prop: 'power', of: [minions, { term: 'atop' }] } },
  effects: [{ op: 'submerge', recipients: [minions, { term: 'atop' }] }] });
const col = (label: string, not = false): Json => ({ term: 'same', prop: 'column', as: [{ term: 'ref', label }], ...(not ? { not: true } : {}) });
const rolling = (start = 'edgeColumn'): Json => offered(
  { op: 'select', as: 'a', recipients: [{ term: start }, { term: 'n', n: 1 }, anySquare] },
  { op: 'select', as: 'b', recipients: [{ term: 'adjacent', of: [{ term: 'ref', label: 'a' }] }, col('a', true), anySquare] },
  { op: 'select', as: 'c', recipients: [{ term: 'adjacent', of: [{ term: 'ref', label: 'b' }] }, col('b', true), col('a', true), anySquare] },
  ...[['a', 6], ['b', 4], ['c', 2]].map(([label, n]) => damage(Number(n), [{ term: 'unit' }, { term: 'atop', of: [{ term: 'site' }, col(String(label))] }])));
const quit = (condition: Json, ...who: readonly Json[]): Json => ({ ...when('genesis'), effects: [
  { op: 'sacrifice', recipients: [{ term: 'site' }, { term: 'here' }] },
  { control: 'if', condition, effects: [
    damage(4, [{ term: 'unit' }, ...who, damagePlace({ term: 'site' }, { term: 'here' })]),
    damage(2, [{ term: 'unit' }, ...who, damagePlace({ term: 'site' }, { term: 'nearby' }, { term: 'here', not: true })]),
  ] }] });
const stamp = (...spared: readonly Json[]): Json => offered(
  { op: 'select', recipients: [{ term: 'unit' }, { term: 'ally' }, { term: 'n', n: 1 }] },
  { op: 'strike', what: [{ term: 'site' }, damagePlace(...it1)], recipients: it1 },
  damage(3, [{ term: 'unit' }, ...spared, damagePlace({ term: 'site' }, { term: 'nearby', of: it1 })]));
const skid = (n = 99, ...rest: readonly Json[]): Json => offered({ op: 'move', n, by: 'forced', dir: 'cardinal', recipients: [
  { term: 'unit' }, { term: 'n', n: 1 }, { anyOf: [{ term: 'enemy' }, { term: 'ally' }] }, { anyOf: [{ term: 'disabled' }, { term: 'ally' }] }] }, ...rest);
const nudge = (word: string): Json => ({ op: 'push', recipients: [minions, { term: 'n', n: 1 }, damagePlace(
  { term: 'site' }, { term: 'connected', via: [{ term: 'word', word }, { term: 'site' }] })] });
const lies = (...of: readonly Json[]): Json => ({ kind: 'static', condition: { any: of.map((what) => (
  { cond: 'exists', of: [{ term: 'zone', z: 'cemetery' }, what, { term: 'mine' }] })) }, effects: [{ op: 'grantKw', kw: 'charge' }] });
const calm = (...acts: readonly string[]): Json[] => [
  { ...when('startTurn', [{ term: 'you' }]), effects: [{ op: 'destroy' }] },
  ...acts.flatMap((act) => [[{ term: 'site' }, { term: 'affected' }], [{ term: 'unit' }, { term: 'atop', of: [{ term: 'site' }, { term: 'affected' }] }]]
    .map((recipients) => ({ kind: 'static', effects: [{ op: 'cantBe', act, recipients }] }))),
];
const fuse = (who: string, to: Json): Json[] => [
  { kind: 'static', effects: [{ op: 'restrictPlacement', to: [to] }] },
  { ...when('startTurn', [{ term: who }]), effects: [
    damage(6, [{ term: 'unit' }, damagePlace({ term: 'site' }, { term: 'here' })]),
    damage(4, [{ term: 'unit' }, damagePlace({ term: 'site' }, { term: 'adjacent' }, { term: 'here', not: true })]),
    damage(2, [{ term: 'unit' }, damagePlace({ term: 'site' }, { term: 'nearby' }, { term: 'adjacent', not: true })]),
    { op: 'destroy', recipients: [damagePlace({ term: 'site' }, { term: 'here' }), { anyOf: [{ term: 'site' }, { term: 'object' }] }] },
  ] },
];
const shuffle = (w: number, label = 'a'): Json => offered(
  { op: 'select', as: 'a', recipients: [{ term: 'site' }, { term: 'block', w, h: 2 }] },
  { control: 'may', effects: [{ op: 'rearrange', recipients: [{ term: 'ref', label: 'a' }] }] },
  { op: 'burrow', recipients: [damagePlace({ term: 'ref', label }), { anyOf: [{ term: 'minion' }, { term: 'artifact' }] }] });
const WET_AURA: Json = { cardType: 'aura', elements: ['water'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 0, water: 1 } };
const need = (e: string, n: number): Json => ({ cond: 'threshold', e, n });
const encase = (second: string): Json => ({
  kind: 'activated', cost: [{ cost: 'mana', n: 3 }], limit: { limit: 'oncePerTurn' },
  condition: { all: [need('earth', 1), need(second, 2), { cond: 'turnOf', who: [{ term: 'you' }] }] }, target: [[{ term: 'nearby' }, { term: 'minion' }]],
  effects: [
    { op: 'disable', recipients: [{ term: 'target' }], duration: { until: 'untilYourNextTurn' } },
    { op: 'preventDamage', recipients: [{ term: 'target' }], duration: { until: 'untilYourNextTurn' } },
  ],
});
const AVATAR = { stats: { attack: 1, defense: 1, elements: ['None'], life: 20, subtypes: [] } };
const bequest = (zone: string): Json => ({
  kind: 'activated', cost: [{ cost: 'mana', n: 2 }, { cost: 'banish', of: [{ term: 'self' }, { term: 'mine' }, { term: 'zone', z: zone }] }], effects: [
    { op: 'grantKw', kw: 'stealth', recipients: [{ term: 'unit' }, { term: 'ally' }, { term: 'n', n: 1 }] },
    { op: 'grantAbility', recipients: it1, ability: { kind: 'static', effects: [{ op: 'cantBe', act: 'disabled' }] } },
  ] });
const scorch = (burner: string): Json => {
  const [who, duration, marked] = [[{ term: 'ref', label: 'b' }], { until: 'thisTurn' }, [{ term: 'marked' }, { term: 'location' }]];
  const later = (event: Json, ...effects: readonly Json[]): Json =>
    ({ op: 'grantAbility', recipients: [{ term: 'you' }], duration, ability: { kind: 'triggered', trigger: [event], effects: [...effects] } });
  return offered(
    { op: 'select', as: 'a' }, { op: 'select', as: 'b', recipients: [{ term: 'unit' }, { term: 'ally' }, { term: 'n', n: 1 }] },
    { op: 'grantKw', kw: 'movement', n: 3, recipients: who, duration }, { op: 'cantBe', act: 'intercepted', recipients: who, duration },
    later({ event: 'leaves', who, at: [{ term: 'location' }] }, { op: 'mark', recipients: [{ term: 'evObject' }] }),
    later({ event: 'stops', who }, { op: 'damage', n: 4, by: [{ term: 'ref', label: burner }], recipients: [{ term: 'unit' }, { term: 'at', of: marked }] },
      { op: 'endEffect', recipients: marked }));
};
const skew = (dir: string): Json => {
  const [aimed, out] = [[{ term: 'target' }], { anyOf: [{ term: 'region', r: 'void' }, { term: 'region', r: 'surface' }] }];
  const corner = [{ term: 'nearby', of: aimed }, { term: 'inDirection', dir, of: aimed }];
  return { kind: 'spell', target: [[{ anyOf: [{ term: 'minion' }, { term: 'aura' }, { term: 'artifact' }] }]], effects: [{
    control: 'if', condition: { cond: 'exists', of: [{ term: 'target' }, { term: 'aura' }, { term: 'minion', not: true }, out] },
    effects: [{ op: 'teleport', recipients: aimed, to: [{ term: 'at', of: [...corner, anySquare] }, out] }], else: [{ op: 'teleport', recipients: aimed, to: corner }],
  }] };
};
// The engine takes no rarity beside the outer squares yet.
const RING = { attack: 4, cost: 2, defense: 4, elements: ['Water'], subtypes: ['Monster'], threshold: { air: 0, earth: 0, fire: 0, water: 0 } };
const edges = [{ term: 'location' }, { anyOf: [{ term: 'edgeRow' }, { term: 'edgeColumn' }] }];
const ring = (act: string): Json[] => [
  { op: 'restrictPlacement', to: edges }, { op: 'ignore', s: 'regionSurvival' }, { op: 'extendFootprint', recipients: edges }, { op: 'cantBe', act },
].map((effect) => ({ kind: 'static', effects: [effect] }));
const lurk = (r: string): Json => ({
  kind: 'triggered', trigger: [{ event: 'enters', who: [{ term: 'unit' }, { term: 'enemy' }], at: [
    { term: 'location' }, { term: 'atop', of: [{ term: 'site' }, { term: 'nearby' }, { term: 'ally' }] }] }],
  condition: { cond: 'exists', of: [{ term: 'self' }, { term: 'region', r }] },
  effects: [{ control: 'may', effects: [{ op: 'move', to: [{ term: 'evObject' }] }] }],
});
const me = [{ term: 'self' }];
const untilGone = { until: 'untilEvent', ability: { kind: 'triggered', trigger: [{ event: 'leaves', who: me }], effects: [] } };
const whileCarried = { until: 'while', c: { cond: 'exists', of: [{ term: 'target' }, { term: 'carriedBy', who: me }] } };
const NEAR_ALLIES = [{ term: 'unit' }, { term: 'ally' }, { term: 'nearby' }];
const stir = (type: string): Json => ({ ...when('genesis'), effects: [{ op: 'retrigger', event: 'genesis', recipients: [
  { term: 'site' }, { term: 'sub', type }, { term: 'nearby' }, { term: 'ally' }] }] });
const hatch = (power = 5, type = 'monster'): Json => ({ kind: 'activated', condition: { cond: 'threshold', e: 'water', n: 6 }, effects: [
  { op: 'becomeMinion', power, type }, { op: 'token', name: 'rubble', at: [{ term: 'here' }] },
  { op: 'setTerrain', t: 'flooded', recipients: [{ term: 'it' }] }] });
const NEST = { attack: 5, defense: 5, elements: ['Water'], rarity: 'Exceptional', subtypes: [], threshold: { water: 1 } };
const kept = (...which: readonly Json[]): Json[] => [{ term: 'zone', z: 'collection' }, { term: 'mine' }, ...which, { term: 'n', n: 1 }];
const chest = (rarity: string): Json => {
  const bearer = [{ term: 'bearer' }];
  const recipients = kept({ term: 'spell' }, { term: 'rarity', r: rarity });
  return { kind: 'activated', cost: [{ cost: 'sacrifice' }], effects: [{ control: 'may', of: bearer, effects: [{ op: 'cast', by: bearer, free: false, recipients }] }] };
};
const hitThere = damage(3, [{ term: 'unit' }, { term: 'at', of: [{ term: 'target' }] }]);

/** Shapes the engine got for one card at a time. */
const single: readonly (readonly [Row, Json])[] = [
  [row('dozing fog', 'minion', [{ ...breaking, effects: [
    { op: 'disable', duration: nap, recipients: [{ term: 'other' }, { term: 'nearby' }, { term: 'minion' }] }] }], { keywords: [{ keyword: 'stealth' }] }), {
    ...MINION, stealth: true, activatedProgram: { cost: [{ cost: 'break-stealth' }], program: { effects: [{
      op: 'disable', duration: disables, recipients: { query: { area: 'source', relation: 'nearby', kind: 'minion', excludeSource: true } },
    }] } },
  }],
  [row('scrap sweep', 'minion', [{ ...breaking, effects: [{ op: 'destroy', recipients: [{ term: 'nearby' }, ...broken] }] }], { keywords: [{ keyword: 'stealth' }] }), {
    ...MINION, stealth: true, activatedProgram: { cost: [{ cost: 'break-stealth' }], program: { effects: [
      { op: 'destroy-cards', recipients: { query: { area: 'near-source', kind: 'artifact-or-disabled-minion' } } }] } },
  }],
  [row('hammer tap', 'magic', [{ kind: 'spell', target: [[{ term: 'nearby', of: origin }, ...broken]], effects: [{ op: 'destroy', recipients: target }] }]), {
    ...MAGIC, effectProgram: {
      effects: [{ op: 'destroy-cards', recipients: 'target' }], selection: { kind: 'minion-or-artifact', relation: 'nearby', disabled: true },
    },
  }],
  [row('one stone', 'minion', [{ kind: 'activated', limit: { limit: 'oncePerGame' }, effects: [shot(4)] }]), {
    ...MINION, activatedProgram: { limit: 'once-per-game', program: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 4 }] } },
  }],
  [row('usher', 'minion', [{ ...when('genesis'), effects: [summoned('n')] }]), {
    ...MINION, genesisProgram: { effects: [
      { op: 'choose-unit', relation: 'here', kind: 'minion', optional: true }, { op: 'return-to-hand', recipients: 'chosen' }] },
  }],
  [row('mason', 'minion', [{ ...when('genesis'), effects: [{
    op: 'playSite', to: [{ term: 'adjacent' }, { term: 'name', name: 'rubble' }], recipients: [{ term: 'site' }, { term: 'mine' }, { term: 'top', deck: 'atlas' }],
  }] }]), {
    ...MINION, genesisProgram: { effects: [{ op: 'choose-site', area: 'adjacent-rubble' }, { op: 'play-top-site', site: 'chosen' }] },
  }],
  [row('trade land', 'magic', [offered(...given(2, 'atlas'))]), {
    ...MAGIC, effectProgram: { effects: [
      { op: 'choose-site', area: 'allied' }, { op: 'if', condition: { 'site-chosen': true }, then: 2 },
      { op: 'sacrifice-site', site: 'chosen' }, { op: 'draw', zone: 'atlas', count: 2 }] },
  }],
  [row('shaded archer', 'minion', [lit('lethal')], { keywords: [{ keyword: 'ranged', n: 2 }] }), {
    ...MINION, ranged: true, rangedSteps: 2, staticProgram: {
      condition: 'source-has-stealth', effects: [{ op: 'grant-keyword', keyword: 'lethal', recipients: 'self' }] },
  }],
  [row('rim dweller', 'minion', [], { keywords: [{ keyword: 'outerbound' }] }), { ...MINION, outerbound: true }],
  [row('cold landing', 'minion', [chill('minion')]), {
    ...MINION, genesisProgram: {
      effects: [{ op: 'damage', amount: 4, recipients: { query: { area: 'location', kind: 'minion' } }, disables }],
      selection: { kind: 'location', relation: 'adjacent' },
    },
  }],
  [row('numbing shot', 'magic', [offered(coldShot('projectile'))]), {
    ...MAGIC, effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: 5 },
      { op: 'disable', duration: disables, recipients: { query: { area: 'impact', relation: 'adjacent' } } }] },
  }],
  [row('short darts', 'magic', [offered({ control: 'repeat', n: 2, effects: [shot(4, { range: 3 })] })]), {
    ...MAGIC, effectProgram: { effects: [
      { op: 'choose-direction' }, { op: 'projectile', amount: 4, range: 3 }, { op: 'choose-direction' }, { op: 'projectile', amount: 4, range: 3 }] },
  }],
  [row('long gush', 'magic', [offered(...gush(9))]), {
    ...MAGIC, effectProgram: { effects: [{ op: 'choose-direction' }, {
      op: 'damage-grid', anchor: 'shot-origin', atSites: true, excludeCaster: true,
      squares: [{ amount: 9, forward: 0, side: 0 }, { amount: 7, forward: 1, side: 0 }, { amount: 6, forward: 2, side: 0 }],
    }] },
  }],
  [row('wide puff', 'magic', [
    { kind: 'static', effects: [{ op: 'allow', act: 'cast', what: [{ term: 'self' }], recipients: [{ anyOf: [{ term: 'sub', type: 'troll' }, { term: 'sub', type: 'giant' }] }] }] },
    offered(...puff('untilYourNextTurn')),
  ]), {
    ...MAGIC, alsoCastBy: ['Giant', 'Troll'], effectProgram: { effects: [{ op: 'choose-direction' }, {
      op: 'damage-grid', anchor: 'shot-origin', disables, squares: [
        { amount: 5, forward: 1, side: -1 }, { amount: 7, forward: 1, side: 0 }, { amount: 5, forward: 1, side: 1 }, { amount: 5, forward: 2, side: 0 }],
    }] },
  }],
  [row('beckoner', 'minion', [beckon('enemy')]), {
    ...MINION, activatedProgram: { limit: 'once-per-turn', program: {
      effects: [{ op: 'step', recipients: 'target', within: 'closer-to-source', layer: 'same' }, { op: 'tap', recipients: 'target' }],
      selection: { kind: 'unit', relation: 'nearby', controller: 'enemy' },
    } },
  }],
  [row('raft', 'minion', [{ ...eachTurn, effects: [{ op: 'move', to: [{ term: 'water' }, { term: 'site' }, { term: 'adjacent' }] }] }]), {
    ...MINION, activatedProgram: { limit: 'once-per-turn', program: {
      effects: [{ op: 'step', recipients: 'source', within: 'adjacent-water-site', layer: 'any' }] } },
  }],
  [row('blank stare', 'minion', [{ kind: 'static', effects: [{ op: 'cantBe', act: 'targeted', by: [{ term: 'magic' }] }] }]), {
    ...MINION, cannotBeTargetedByMagic: true,
  }],
  [row('hermit', 'minion', [
    { kind: 'static', effects: [{ op: 'restrictCast', to: away }] }, { kind: 'static', effects: [{ op: 'allow', act: 'cast', at: away }] },
  ]), { ...MINION, mustBeCastAwayFromAllies: true, summonToAnySite: true }],
  [row('grave tar', 'minion', [buried([])]), {
    ...MINION, activatedProgram: { cost: [{ cost: 'tap' }, { cost: 'banish-one-dead', kind: 'minion' }], program: {
      effects: [{ op: 'damage', amount: 4, recipients: { query: { area: 'location' } } }], selection: { kind: 'location', relation: { measured: 2 } },
    } },
  }],
  [row('rising call', 'magic', [rallied('adjacent')]), {
    ...MAGIC, effectProgram: {
      effects: [
        { op: 'step', within: 'onto-target', layer: 'same', recipients: { query: { area: 'location', relation: 'adjacent', kind: 'minion' } } },
        { op: 'submerge', recipients: { query: { area: 'location', kind: 'minion' } } },
      ],
      selection: { kind: 'site', relation: 'anywhere', terrain: 'water' },
    },
  }],
  [row('corner scout', 'minion', [corner('game')]), {
    ...MINION, atEntersPlaceProgram: { who: 'self', place: 'corner', limit: 'first-per-place', program: { effects: [{ op: 'draw-card', count: 2 }] } },
  }],
  [row('sly eddy', 'aura', [eddy('hand')]), {
    cardType: 'aura', elements: ['water'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 0, water: 1 }, atEntersPlaceProgram: {
      who: 'minion', place: 'affected-water-site', limit: 'every-time',
      program: { effects: [{ op: 'submerge', recipients: 'entered' }, { op: 'return-source-to-hand' }] },
    },
  }],
  [row('rim shooter', 'minion', [connects('topBottom', ...ownShots)], { keywords: [{ keyword: 'ranged' }] }), {
    ...MINION, ranged: true, projectilesConnectTopBottom: true,
  }],
  [row('world walker', 'minion', [connects('all', { term: 'self' })]), { ...MINION, connectsSides: true, connectsTopBottom: true }],
  [row('hard frost', 'aura', [stilled('atop')]), {
    cardType: 'aura', elements: ['water'], manaCost: 2, thresholds: { air: 0, earth: 0, fire: 0, water: 1 }, disableMinionsAndArtifactsAtopAffectedSites: true,
  }],
  [row('light sleeper', 'minion', [roused(1)]), { ...MINION, untapsAtFirstDamageEachTurn: true }],
  [row('headlong', 'minion', [unharmed('attacking')]), {
    ...MINION, staticProgram: { condition: 'source-attacking', effects: [{ op: 'prevent-damage', recipients: 'self' }] },
  }],
  [row('level ground', 'site', [raised('gt', 'fire', 'earth', 'fire'), raised('lt', 'earth', 'earth', 'fire')], plain), {
    cardType: 'site', elements: [], subtypes: [], evensAffinity: ['earth', 'fire'],
  }],
  [row('hush bringer', 'minion', [hushed('untilYourNextTurn')]), { ...MINION, genesisProgram: { effects: [
    { op: 'suppress-sites', sites: 'near-source', how: 'silenced', duration: disables }] } }],
  [row('field blight', 'minion', [dulled(barren('threshold'))]), { ...MINION, genesisProgram: {
    effects: [{ op: 'suppress-sites', sites: 'target', how: 'silenced-without-affinity', duration: 'while-source-in-realm' }],
    selection: { kind: 'site', relation: 'adjacent' },
  } }],
  [row('cold grip', 'minion', [gripped(gone())]), { ...MINION, atEndOfControllerTurnProgram: { effects: [
    { op: 'disable', recipients: { query: { area: 'source', kind: 'minion', excludeSource: true } }, duration: 'while-source-in-realm' },
    { op: 'suppress-sites', sites: 'source', how: 'disabled', duration: 'while-source-in-realm' }] } }],
  [row('land clerk', 'minion', [drawOrPlay('atlas')]), { ...MINION, genesisProgram: { effects: [{ op: 'draw-or-play-site' }] } }],
  [row('sore spot', 'site', [worse('nearby')], plain), {
    cardType: 'site', elements: [], subtypes: [], genesisProgram: { effects: [{ op: 'raise-damage-nearby', amount: 3 }] },
  }],
  [row('hot trail', 'minion', [scorched('site')]), { ...MINION, atLeavesSiteDamageEachUnitThere: 4 }],
  [row('tail sweep', 'minion', [swing()]), { ...MINION, activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [
    { op: 'choose-direction' }, { op: 'damage-grid', anchor: 'shot-origin', oneSided: true, squares: [
      { amount: 6, forward: 0, side: -1 }, { amount: 5, forward: 1, side: -1 }, { amount: 3, forward: 1, side: 0 }, { amount: 2, forward: 1, side: 1 }] }] } } }],
  [row('own pages', 'minion', [ownDraw('self')], { keywords: [{ keyword: 'spellcaster' }] }), {
    ...MINION, spellcaster: true, genesisProgram: { effects: [{ op: 'draw-held-spell' }] },
  }],
  [row('new ground', 'magic', [column('forward')]), { ...MAGIC, effectProgram: { effects: [{ op: 'replace-sites', sites: 'column-forward' }] } }],
  [row('anchor engine', 'artifact', [refuses('disabled'), refuses('forciblyMoved')], automaton), {
    alsoArtifact: true, attack: 2, cannotBeDisabled: true, cannotBeForciblyMoved: true, cardType: 'minion', rarity: 'elite', defense: 4, elements: [], manaCost: 3,
    subtypes: ['Automaton'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
  }],
  [snare([damage(5, [minions, { term: 'region', r: 'surface' }])], { condition: { cond: 'threshold', e: 'earth', n: 2 } }), sprung(
    { effects: [{ op: 'damage', amount: 5, recipients: { query: { area: { realm: { region: 'surface' } }, kind: 'minion' } } }] },
    { requires: { affinity: 'earth', atLeast: 2 } })],
  [snare(drift('tap')), sprung({ effects: [
    { op: 'choose-site', area: 'adjacent-to-source' },
    { op: 'tap', recipients: { query: { area: 'chosen-site', kind: 'minion' } } },
    { op: 'skip-next-untap', recipients: { query: { area: 'chosen-site', kind: 'minion' } } }] })],
  [snare([damage(2, [{ term: 'unit' }, { term: 'here' }, { term: 'n', n: 1 }])]), sprung({ effects: [
    { op: 'choose-unit', relation: 'source-site' }, { op: 'damage', amount: 2, recipients: 'chosen' }] })],
  [snare([damage(2, [minions, beside])], {}, { stats: { elements: ['Earth'], rarity: 'Unique', subtypes: ['Pond'], threshold: { earth: 1 } } }), {
    cardType: 'site', elements: ['earth'], subtypes: ['Pond'], trap: true, uniqueOrLegendary: true,
    activatedProgram: sprung({ effects: [{ op: 'damage', amount: 2, recipients: { query: { area: 'source', kind: 'minion', relation: 'adjacent-sites' } } }] }).activatedProgram!,
  }],
  [snare([toss('unit')]), sprung({ effects: [
    { op: 'choose-unit', relation: 'here' }, { op: 'choose-site', area: 'near-source' }, { op: 'throw', recipients: 'chosen', site: 'chosen' }] })],
  [snare([burst(2)]), sprung({ effects: [
    { op: 'choose-direction' }, { op: 'projectile', amount: 4 }, { op: 'choose-direction', another: true }, { op: 'projectile', amount: 4 }] })],
  [snare([trade(beside)]), sprung({ effects: [{ op: 'choose-site', area: 'bordering-source' }, { op: 'swap-sites', site: 'chosen' }] })],
  [snare([slip('forward')]), sprung({ effects: [{ op: 'carry-forward', disables: 'until-your-next-turn' }] })],
  [row('slow eddy', 'site', [{ ...when('startTurn', [{ term: 'you' }]), effects: [{ control: 'may', effects: [tide()] }] }]), {
    cardType: 'site', elements: ['water'], subtypes: [], atStartOfControllerTurnProgram: { effects: [{ op: 'may', then: 1 },
      { op: 'pull', toward: 'source', through: 'region', recipients: { query: { area: 'source-body-of-water', kind: 'minion' } } }] },
  }],
  [row('soft ground', 'site', [thaw()]), {
    cardType: 'site', elements: ['water'], subtypes: [], atEndOfControllerTurnProgram: { effects: [
      { op: 'if', condition: { 'total-power': { query: { area: 'source', kind: 'minion' }, atLeast: 7 } }, then: 1 },
      { op: 'submerge', recipients: { query: { area: 'source-site', kind: 'minion' } } }] },
  }],
  [row('Invented River', 'site', [{ ...everyTurn, effects: [nudge('river')] }]), {
    cardType: 'site', elements: ['water'], isRiver: true, subtypes: [], activatedProgram: { limit: 'once-per-turn', program: { effects: [
      { op: 'choose-unit', relation: 'source-rivers', kind: 'minion', optional: true }, { op: 'push', recipients: 'chosen' }] } },
  }],
  [row('Invented Riverbank', 'site', []), { cardType: 'site', elements: ['water'], subtypes: [] }],
  [row('rolling heat', 'magic', [rolling()]), { ...MAGIC, effectProgram: { effects: [
    { op: 'choose-direction', sideways: true }, { op: 'damage-wave', amounts: [6, 4, 2] }] } }],
  [row('ground breaker', 'minion', [quit({ cond: 'done' }, { term: 'other' })]), { ...MINION, genesisProgram: { effects: [
    { op: 'sacrifice-site', site: 'source' }, { op: 'if', condition: { 'site-sacrificed': true }, then: 1 },
    { op: 'damage-grid', anchor: 'source', atSites: true, squares: [
      { amount: 2, forward: -1, side: -1 }, { amount: 2, forward: -1, side: 0 }, { amount: 2, forward: -1, side: 1 },
      { amount: 2, forward: 0, side: -1 }, { amount: 4, forward: 0, side: 0 }, { amount: 2, forward: 0, side: 1 },
      { amount: 2, forward: 1, side: -1 }, { amount: 2, forward: 1, side: 0 }, { amount: 2, forward: 1, side: 1 }] }] } }],
  [row('hard landing', 'magic', [stamp({ term: 'other', than: it1 })]), { ...MAGIC, effectProgram: { effects: [
    { op: 'choose-unit', relation: 'anywhere', alliedOnly: true }, { op: 'strike-own-site', striker: 'chosen' },
    { op: 'damage', amount: 3, recipients: { query: { area: 'others-near-chosen' } } }] } }],
  [row('long skid', 'magic', [skid(99, { op: 'draw', deck: 'atlas' })]), { ...MAGIC, effectProgram: { effects: [
    { op: 'choose-unit', relation: 'anywhere', alliedOnly: true, orDisabledEnemy: true }, { op: 'choose-direction' },
    { op: 'slide', recipients: 'chosen' }, { op: 'draw', zone: 'atlas', count: 1 }] } }],
  [row('grave runner', 'minion', [lies({ term: 'word', word: 'bear' }, { term: 'site' })]), { ...MINION, staticProgram: {
    condition: 'cemetery-has-site-or-bear', effects: [{ op: 'grant-keyword', keyword: 'charge', recipients: 'self' }] } }],
  [row('Invented Bear', 'minion', []), { ...MINION, isBear: true }],
  [row('Invented Bears', 'minion', []), { ...MINION, isBear: true }],
  [row('Invented Beard', 'minion', []), MINION],
  [row('white calm', 'aura', calm('intercepted', 'attacked')), { ...WET_AURA, shelterAffectedSitesUntilControllerTurn: true }],
  [row('slow fuse', 'aura', fuse('you', { term: 'site' })), { ...WET_AURA, atStartOfControllerTurnErupt: [6, 4, 2] }],
  [row('shuffled ground', 'magic', [shuffle(2)]), { ...MAGIC, effectProgram: { effects: [{ op: 'rearrange-area' }, { op: 'burrow-area' }] } }],
  [row('ice host', 'avatar', [encase('fire')], AVATAR), {
    attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20, activatedProgram: {
      limit: 'once-per-turn', cost: [{ cost: 'mana', amount: 3 }], requires: [{ affinity: 'earth', atLeast: 1 }, { affinity: 'fire', atLeast: 2 }],
      program: { selection: { kind: 'unit', relation: 'nearby', unitKind: 'minion' }, effects: [
        { op: 'disable', recipients: 'target', duration: 'until-your-next-turn' },
        { op: 'grant', amount: 1, modifier: 'takes-no-damage', recipients: 'target', duration: 'until-your-next-turn' }] },
    } }],
  [row('last gift', 'minion', [bequest('cemetery')]), { ...MINION, activatedProgram: {
    cost: [{ cost: 'mana', amount: 2 }, { cost: 'banish-self-from-cemetery' }], program: { effects: [
      { op: 'choose-unit', relation: 'anywhere', kind: 'minion', alliedOnly: true }, { op: 'give-stealth', recipients: 'chosen' },
      { op: 'grant', amount: 1, modifier: 'cannot-be-disabled', recipients: 'chosen', duration: 'no-end' }] } } }],
  [row('hot heels', 'magic', [scorch('a')]), { ...MAGIC, effectProgram: { effects: [
    { op: 'choose-unit', relation: 'anywhere', alliedOnly: true },
    { op: 'grant', amount: 3, modifier: 'movement', recipients: 'chosen', duration: 'this-turn' },
    { op: 'grant', amount: 1, modifier: 'cannot-be-intercepted', recipients: 'chosen', duration: 'this-turn' },
    { op: 'fire-trail', recipients: 'chosen', amount: 4 }] } }],
  [row('side slip', 'magic', [skew('diagonal')]), { ...MAGIC, teleportTargetMinionArtifactOrAuraOneDiagonal: true }],
  [row('long ring', 'minion', ring('modified'), { stats: RING }), { attack: 4, cardType: 'minion', defense: 4, elements: ['water'], manaCost: 2,
    occupiesOuterSquares: true, subtypes: ['Monster'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 } }],
  [row('deep lurker', 'minion', [lurk('underground')], { keywords: [{ keyword: 'burrowing' }] }), { ...MINION, burrowing: true, atEntersPlaceProgram: {
    who: 'enemy', place: 'own-site-nearby', limit: 'every-time', program: { effects: [{ op: 'may', then: 1 }, { op: 'emerge' }] } } }],
  [row('full chest', 'artifact', [chest('ordinary')]), { cardType: 'artifact', elements: [], manaCost: 2, rarity: 'elite',
    sacrificeToCastOrdinaryFromCollection: true, subtypes: [], thresholds: { air: 0, earth: 0, fire: 0, water: 0 } }],
  [row('plain flood', 'aura', [{ kind: 'static', effects: [{ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'affected' }, { term: 'site' }] }] }], {
    stats: { cost: 2, elements: ['Water'], rarity: 'Ordinary', threshold: { water: 1 } } }), { ...WET_AURA, affectedSitesAreFlooded: true, ordinary: true, rarity: 'ordinary' }],
  [row('plain shuffle', 'magic', [shuffle(2)], { stats: { cost: 2, elements: ['Fire'], rarity: 'Ordinary', threshold: { fire: 1 } } }), {
    ...MAGIC, ordinary: true, rarity: 'ordinary', effectProgram: { effects: [{ op: 'rearrange-area' }, { op: 'burrow-area' }] } }],
  [row('late bloomer', 'minion', [{ kind: 'activated', from: 'hand', condition: { cond: 'threshold', e: 'earth', n: 3 }, cost: [{ cost: 'mana', n: {
    quantity: 'sub', a: { quantity: 'manaCost' }, b: { quantity: 'manaCost', of: [
      { term: 'minion' }, { term: 'n', n: 1 }, { anyOf: [{ term: 'word', word: 'bear' }, { term: 'sub', type: 'goblin' }] }] } } }],
  effects: [{ op: 'transform', into: me, recipients: it1 }, { op: 'untap', recipients: it1 }] }]), {
    ...MINION, turnsFromHand: { subtypes: ['Bear', 'Goblin'], thresholds: { air: 0, earth: 3, fire: 0, water: 0 } } }],
  [row('wall keeper', 'minion', [{ kind: 'static', effects: ['connect', 'traverse', 'shift'].map((act) => ({ op: 'cant', act, what: [{ term: 'edge' }] })) }]), {
    ...MINION, sealsRealmEdges: true }],
  [row('wide mouth', 'minion', [{ ...when('genesis'), target: [[{ term: 'minion' }, { term: 'other' }, { term: 'here' }]], effects: [
    { op: 'allow', act: 'carry', what: [{ term: 'target' }], duration: untilGone }, { op: 'attach', to: me, recipients: [{ term: 'target' }] },
    { op: 'disable', recipients: [{ term: 'target' }], duration: whileCarried }, { op: 'cant', act: 'drop', what: [{ term: 'target' }], duration: untilGone },
    { op: 'cant', act: 'forciblyMoved', except: 'teleport', what: [{ term: 'target' }], duration: whileCarried }] }]), { ...MINION, genesisProgram: {
    effects: [{ op: 'disable', recipients: 'target', duration: 'while-source-in-realm', swallows: true }],
    selection: { kind: 'unit', unitKind: 'minion', relation: 'here', excludeSource: true } } }],
  [row('cold stare', 'minion', [{ kind: 'static', effects: [{ op: 'disable', recipients: [
    { term: 'minion' }, { term: 'other' }, { term: 'atRest' }, { term: 'within', n: 1 }, { anyOf: [{ term: 'here' }, { term: 'inDirection', dir: 'forward' }] }] }] }]), {
    ...MINION, disablesRestingMinionsHereAndAhead: true }],
  [row('heavy foot', 'minion', [{ kind: 'triggered', trigger: [{ event: 'dealsDamage', who: me, during: 'attacking' }], effects: [
    { op: 'damage', n: { quantity: 'excessDamage' }, by: me, recipients: [{ term: 'site' }, { term: 'at', of: me }] }] }]), {
    ...MINION, excessAttackDamageHitsSite: true }],
  [row('land splitter', 'avatar', [{ kind: 'activated', cost: [{ cost: 'mana', n: 2 }], condition: { all: [need('air', 1), need('water', 3)] }, effects: [
    { op: 'pullApart', line: ['row', 'column'], opens: 'void' }, { op: 'token', name: 'rubble', at: [{ term: 'void' }, { term: 'it' }] },
    { op: 'damage', n: 2, by: it1, recipients: [{ term: 'minion' }, { term: 'nearby', of: it1 }] }] }]), {
    attack: 1, cardType: 'avatar', defense: 1, drawSpell: false, life: 20, activatedProgram: { cost: [{ cost: 'mana', amount: 2 }],
      requires: [{ affinity: 'air', atLeast: 1 }, { affinity: 'water', atLeast: 3 }], program: { effects: [{ op: 'pull-apart', rubbleDamage: 2 }] } } }],
  [row('low sun', 'aura', [{ ...when('endTurn'), trigger: [{ event: 'endTurn', who: [{ term: 'player' }] }], effects: [
    { op: 'damage', n: 20, recipients: [{ term: 'minion' }, { term: 'here' }, { term: 'region', r: 'surface' }] },
    { op: 'damage', n: 1, recipients: [{ term: 'minion' }, { term: 'region', r: 'surface' }, { term: 'here', not: true }] },
    { op: 'move', n: 1, dir: 'west' }, { control: 'if', condition: { cond: 'done', not: true }, effects: [{ op: 'destroy' }] },
  ] }], { stats: { cost: 2, elements: ['Water'], rarity: 'Unique', threshold: { water: 1 } } }), { ...WET_AURA, rarity: 'unique', atEndOfEachTurnScorchThenMoveWest: [20, 1] }],
  [row('path finder', 'minion', [{ kind: 'static', effects: [{ op: 'protect', from: [{ term: 'site' }], recipients: NEAR_ALLIES }] }]), {
    ...MINION, nearbyAlliesUnaffectedBySites: true }],
  [row('quiet knoll', 'site', [{ ...when('genesis'), effects: [{ op: 'protect', from: [{ term: 'unit', not: true }], recipients: NEAR_ALLIES, duration: nap }] }]), {
    cardType: 'site', elements: ['water'], subtypes: [], genesisProgram: { effects: [{ op: 'shield-nearby' }] } }],
  [row('sliding land', 'magic', [{ kind: 'spell', effects: [{ control: 'choose', n: 1, modes: [
    [{ op: 'shiftRealm', dir: 'south', wrap: true }], [{ op: 'shiftRealm', dir: 'north', wrap: true }]] }, { op: 'draw', deck: 'spellbook' }] }]), {
    ...MAGIC, effectProgram: { effects: [{ op: 'choose-direction', lengthways: true }, { op: 'shift-rows' }, { op: 'draw', count: 1, zone: 'spellbook' }] } }],
  [row('rolling lump', 'magic', [{ kind: 'spell', effects: [{ op: 'projectile', piercing: true, hit: [], gather: [{ term: 'caster', not: true }, { term: 'unit' }],
    atStop: [{ op: 'damage', n: { quantity: 'count', of: [{ term: 'gathered' }] }, recipients: [{ term: 'gathered' }] }] }] }]), {
    ...MAGIC, effectProgram: { effects: [{ op: 'choose-direction' }, { op: 'snowball' }] } }],
  [row('wide slip', 'magic', [{ kind: 'spell', effects: [
    { op: 'select', recipients: [{ term: 'site' }, { term: 'upTo', n: 99 }, { term: 'ally' }] },
    { op: 'flow', from: it1, dir: 'forward', carry: [{ term: 'unit' }, { term: 'region', r: 'surface' }], effects: [
      { op: 'damage', n: 2, recipients: it1 }, { op: 'disable', recipients: it1, duration: nap }] }] }]), {
    ...MAGIC, effectProgram: { effects: [{ op: 'snowfall', amount: 2, disables }] } }],
  [row('scuffler', 'minion', [{ kind: 'triggered', trigger: [{ event: 'endTurn', who: [{ term: 'you' }] }], target: [[{ term: 'minion' }, { term: 'adjacent' }]],
    effects: [{ op: 'strike', what: [{ term: 'target' }], amount: { quantity: 'dieRoll', sides: 8 } }] }]), { ...MINION, atEndOfControllerTurnProgram: {
    effects: [{ op: 'strike', striker: 'source', recipients: 'target', die: 8 }], selection: { kind: 'unit', relation: 'adjacent', unitKind: 'minion' } } }],
  [row('old lair', 'site', [{ ...when('genesis'), effects: [{ control: 'may', effects: [{ op: 'retrigger', event: 'activated', payLess: 2, recipients: [
    { term: 'kw', kw: 'trap' }, { term: 'site' }, { term: 'adjacent' }, { term: 'n', n: 1 }] }] }] }]), {
    cardType: 'site', elements: ['water'], subtypes: [], genesisProgram: { effects: [{ op: 'use-trap-again', discount: 2 }] } }],
  [row('sunk chest', 'artifact', [
    { kind: 'replacement', trigger: [{ event: 'enters', how: 'cast', who: [{ term: 'self' }] }], effects: [{ op: 'instead', do: [{ op: 'deploy', to: [
      { term: 'region', r: 'underwater' },
      { term: 'at', of: [{ term: 'water' }, { term: 'site' }, { term: 'ally' }, { term: 'n', n: 1 }, { term: 'chosenBy', who: [{ term: 'opponent' }] }] },
    ] }] }] },
    { kind: 'triggered', condition: { cond: 'exists', of: [{ term: 'bearer' }] }, trigger: [{ event: 'enters', who: [{ term: 'self' }],
      at: [{ term: 'location' }, { term: 'region', r: 'surface' }], from: [{ term: 'location' }, { term: 'region', r: 'surface', not: true }] }], effects: [
      { op: 'select', as: 'r1', recipients: [{ term: 'controller', of: [{ term: 'self' }] }] }, { op: 'sacrifice' },
      { op: 'draw', n: 2, recipients: [{ term: 'ref', label: 'r1' }] }] },
  ]), { cardType: 'artifact', castEntry: { chosenBy: 'opponent', region: 'underwater', site: 'controlled-water' }, elements: [], manaCost: 2,
    rarity: 'elite', subtypes: [], surfacedSacrificeToDraw: 2, thresholds: { air: 0, earth: 0, fire: 0, water: 0 } }],
  [row('hard rime', 'site', [{ kind: 'static', effects: [{ op: 'holdDuration', of: 'disable', endsWhen: 'leaves', recipients: [{ term: 'minion' }, { term: 'here' }] }] }]), {
    cardType: 'site', elements: ['water'], subtypes: [], disabledHereUntilLeaving: true }],
  [row('restless dune', 'site', [stir('desert')]), {
    cardType: 'site', elements: ['water'], subtypes: [], genesisProgram: { effects: [{ op: 'reactivate-genesis', subtype: 'Desert' }] } }],
  [row('gusty hill', 'site', [{ ...everyTurn, effects: [toss('minion')] }]), {
    cardType: 'site', elements: ['water'], subtypes: [], activatedProgram: { limit: 'once-per-turn', program: { effects: [
      { op: 'choose-unit', relation: 'here', kind: 'minion' }, { op: 'choose-site', area: 'near-source' },
      { op: 'throw', recipients: 'chosen', site: 'chosen' }] } },
  }],
  [snare([{ op: 'destroy', recipients: [{ term: 'target' }] }], { target: [[minions, beside, stuck]] }), sprung({
    selection: { kind: 'unit', unitKind: 'minion', relation: 'adjacent-sites', disabled: true, orImmobile: true },
    effects: [{ op: 'destroy', recipients: 'target' }] })],
  [snare([hitThere], { target: [[{ term: 'location' }, beside, { term: 'here', not: true }]] }), sprung({
    selection: { kind: 'location', relation: 'bordering-sites' }, effects: [{ op: 'damage', amount: 3, recipients: { query: { area: 'location' } } }] })],
  [row('open tarn', 'site', [raised('lt', 'air', 'air', 'water'), raised('gt', 'water', 'air', 'water')], plain), {
    cardType: 'site', elements: [], subtypes: [], evensAffinity: ['water', 'air'],
  }],
  // Forms that follow the engine's general programs: who, where and for how long.
  [row('gravekeeper', 'minion', [
    { kind: 'static', effects: [{ op: 'modPower', n: 1, per: { quantity: 'count', of: [{ term: 'mine' }, { term: 'sub', type: 'undead' }, { term: 'zone', z: 'cemetery' }] } }] },
    { ...when('genesis'), effects: [{ op: 'loseLife', n: 2 }] },
    { ...when('deathrite'), effects: [{ op: 'loseLife', n: 1, recipients: [{ term: 'opponent' }] }] },
    { kind: 'activated', cost: [{ cost: 'mana', n: 2 }], effects: [{ op: 'discard', recipients: [{ term: 'top', deck: 'atlas', n: 3 }, { term: 'mine' }] }] },
  ]), { ...MINION,
    staticProgram: { effects: [{ op: 'mod-power', amount: 1, recipients: 'self', per: { cemetery: { subtype: 'Undead' } } }] },
    genesisProgram: { effects: [{ op: 'lose-life', who: 'controller', amount: 2 }] },
    deathriteProgram: { effects: [{ op: 'lose-life', who: 'opponent', amount: 1 }] },
    activatedProgram: { cost: [{ cost: 'mana', amount: 2 }], program: { effects: [{ op: 'mill', who: 'controller', zone: 'atlas', count: 3 }] } },
  }],
  [row('warded pair', 'minion', [{ kind: 'static', condition: { cond: 'exists', of: [{ term: 'kw', kw: 'ward' }, { term: 'self' }] },
    effects: [{ op: 'grantKw', kw: 'lethal' }, { op: 'modPower', n: 3 }] }], { keywords: [{ keyword: 'ward' }] }), { ...MINION, ward: true,
    staticProgram: { condition: 'source-has-ward', effects: [
      { op: 'grant-keyword', keyword: 'lethal', recipients: 'self' }, { op: 'mod-power', amount: 3, recipients: 'self' }] } }],
  [row('pack caller', 'minion', [{ kind: 'static', effects: [{ op: 'grantKw', kw: 'airborne', recipients: [
    { anyOf: [{ term: 'sub', type: 'beast' }, { term: 'sub', type: 'giant' }] }, { term: 'nearby' }, { term: 'other' }] }] }]), { ...MINION,
    staticProgram: { effects: [{ op: 'grant-keyword', keyword: 'airborne', recipients: {
      area: 'source', excludeSource: true, kind: 'minion', orSubtype: 'Giant', relation: 'nearby', subtype: 'Beast' } }] } }],
  [row('quiet guard', 'minion', [
    { ...when('startTurn', you), target: [[{ term: 'enemy' }, { term: 'unit' }, { term: 'nearby' }]], effects: [{ op: 'tap', recipients: [{ term: 'target' }] }] },
    { ...when('endTurn', you), effects: [{ op: 'untap', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'nearby' }, { term: 'other' }] }] },
  ]), { ...MINION,
    atStartOfControllerTurnProgram: { effects: [{ op: 'tap', recipients: 'target' }], selection: { kind: 'unit', relation: 'nearby', controller: 'enemy' } },
    atEndOfControllerTurnProgram: { effects: [
      { op: 'choose-unit', relation: 'nearby', alliedOnly: true, excludeSource: true }, { op: 'untap', recipients: 'chosen' }] } }],
  [row('headsman', 'minion', [{ ...when('genesis'), target: [[{ term: 'minion' }, { term: 'here' }]],
    effects: [{ control: 'may', effects: [{ op: 'destroy', recipients: [{ term: 'target' }] }] }] }]), { ...MINION,
    genesisProgram: { effects: [{ op: 'may', then: 1 }, { op: 'destroy', recipients: 'target' }], selection: { kind: 'unit', relation: 'here', unitKind: 'minion' } } }],
  [row('deep breath', 'magic', [{ kind: 'spell', effects: [{ op: 'heal', n: 2 }, { op: 'draw' }] }]), { ...MAGIC, effectProgram: {
    effects: [{ op: 'heal', who: 'controller', amount: 2 }, { op: 'draw-card' }] } }],
  [row('culling', 'magic', [{ kind: 'spell', effects: [{ op: 'destroy', recipients: [{ term: 'sub', type: 'beast' }] }] }]), {
    ...MAGIC, effectProgram: { effects: [{ op: 'destroy', recipients: { query: { area: { realm: {} }, kind: 'minion', subtype: 'Beast' } } }] } }],
  [row('bright charm', 'artifact', [{ kind: 'static', effects: [
    { op: 'modPower', n: 2, recipients: [{ term: 'bearer' }] }, { op: 'grantKw', kw: 'spellcaster', e: 'fire', recipients: [{ term: 'bearer' }] }] }]), {
    cardType: 'artifact', bearerPowerBonus: 2, bearerSpellcasterElements: ['fire'], elements: [], manaCost: 2, rarity: 'elite', subtypes: [],
    thresholds: { air: 0, earth: 0, fire: 0, water: 0 } }],
];

const bad: readonly (readonly [string, Row, RegExp])[] = [
  ['a silence for this turn only', row('x', 'minion', [hushed('thisTurn')]), /"silence"/u],
  ['a silence that lasts and takes nothing more', row('x', 'minion', [dulled()]), /"silence"/u],
  ['a silence that takes the mana too', row('x', 'minion', [dulled(barren('mana'))]), /"provideNone"/u],
  ['a grip that ends when it walks away', row('x', 'minion', [gripped(gone({ term: 'site' }))]), /"disable"/u],
  ['a spell or a site from hand', row('x', 'minion', [drawOrPlay('spellbook')]), /"choose"/u],
  ['more damage only beside a site', row('x', 'site', [worse('adjacent')], plain), /"grantAbility"/u],
  ['a trail left in any place', row('x', 'minion', [scorched('location')]), /how a minion/u],
  ['a mana ability on a site that is no Trap', snare([damage(2, [minions, beside])], {}, { keywords: [] }), /how a site's activated ability starts/u],
  ['a Trap of two elements', snare([damage(2, [minions, beside])], {}, {
    stats: { elements: ['Air', 'Earth'], rarity: 'Ordinary', subtypes: [], threshold: { air: 1, earth: 1 } } }), /exactly one element/u],
  ['a Trap that is sprung by tapping', snare([damage(2, [minions, beside])], { cost: [{ cost: 'tap' }] }), /how a Trap is sprung/u],
  ['a Trap that says how often', snare([damage(2, [minions, beside])], { limit: { limit: 'oncePerTurn' } }), /how a Trap is sprung/u],
  ['a Trap with a second keyword', snare([damage(2, [minions, beside])], {}, { keywords: [{ keyword: 'trap' }, { keyword: 'ward' }] }), /one ability/u],
  ['a Trap that hits units nearby', snare([damage(2, [minions, { term: 'nearby' }])]), /another effect/u],
  ['a Trap that holds only some of them', snare(drift('tap', { term: 'enemy' })), /another effect/u],
  ['a Trap that wakes them', snare(drift('untap')), /another effect/u],
  ['a Trap for what is only disabled', snare([{ op: 'destroy', recipients: [{ term: 'target' }] }], { target: [[minions, beside, { term: 'disabled' }]] }), /another effect/u],
  ['a Trap that can hit its own square', snare([hitThere], { target: [[{ term: 'location' }, beside]] }), /another effect/u],
  ['an eddy that pulls two steps', row('x', 'site', [{ ...when('startTurn', [{ term: 'you' }]), effects: [tide(2)] }]), /starts/u],
  ['an eddy on everyone\'s turn', row('x', 'site', [{ ...when('startTurn', [{ term: 'player' }]), effects: [tide()] }]), /starts/u],
  ['ground that gives way to the light', row('x', 'site', [thaw('le')]), /starts/u],
  ['a push along another word', row('x', 'site', [{ ...everyTurn, effects: [nudge('tower')] }]), /"push"/u],
  ['a wave from the back', row('x', 'magic', [rolling('backRow')]), /"select"/u],
  ['a breaker that hurts itself', row('x', 'minion', [quit({ cond: 'done' })]), /"sacrifice"/u],
  ['a landing that hurts the one who lands', row('x', 'magic', [stamp()]), /"select"/u],
  ['a skid of two steps', row('x', 'magic', [skid(2)]), /move/u],
  ['Charge from a buried site alone', row('x', 'minion', [lies({ term: 'site' })]), /its condition/u],
  ['Charge from another buried word', row('x', 'minion', [lies({ term: 'site' }, { term: 'word', word: 'wolf' })]), /its condition/u],
  ['a calm that allows interception', row('x', 'aura', calm('attacked')), /"cantBe"/u],
  ['a fuse on every turn', row('x', 'aura', fuse('player', { term: 'site' })), /starts/u],
  ['a fuse on ordinary sites only', row('x', 'aura', fuse('you', { term: 'rarity', r: 'ordinary' })), /starts/u],
  ['a shuffle of a wider area', row('x', 'magic', [shuffle(3)]), /"select"/u],
  ['a shuffle that buries another area', row('x', 'magic', [shuffle(2, 'b')]), /"select"/u],
  ['a host that needs one element twice', row('x', 'avatar', [encase('earth')], AVATAR), /starts/u],
  ['a gift from the hand', row('x', 'minion', [bequest('hand')]), /starts/u],
  ['heels that do the burning themselves', row('x', 'magic', [scorch('b')]), /"select"/u],
  ['a slip straight ahead', row('x', 'magic', [skew('cardinal')]), /"if"/u],
  ['a ring that can be changed', row('x', 'minion', ring('disabled')), /"extendFootprint"/u],
  ['a lurker in the water', row('x', 'minion', [lurk('underwater')], { keywords: [{ keyword: 'burrowing' }] }), /starts/u],
  ['a mark that is not stated', row('x', 'minion', [], { stats: { attack: 1, cost: 1, defense: 1, elements: [], marked: 'yes', subtypes: [] } }), /a mark/u],
  ['a site that stirs sites of an unknown kind', row('x', 'site', [stir('swamp')]), /sites of that kind/u],
  ['a site that stirs its own kind', row('x', 'site', [stir('desert')], { stats: { ...NEST, attack: null, defense: null, subtypes: ['Desert'] } }), /sites of that kind/u],
  ['a site whose power nothing reads', row('x', 'site', [], { stats: NEST }), /site with power/u],
  ['a minion form with another power', row('nest', 'site', [hatch(4)], { stats: NEST }), /not the printed one/u],
  ['a minion form of another kind', row('nest', 'site', [hatch(5, 'snail')], { stats: NEST }), /another kind/u],
  ['a chest of rare spells', row('x', 'artifact', [chest('unique')]), /starts/u],
  ['a Trap that walks a unit away', snare([toss('unit', 'forced')]), /another effect/u],
  ['a Trap with one shot unlike the others', snare([burst(2, 5)]), /another effect/u],
  ['a Trap with more shots than directions', snare([burst(5)]), /more directions/u],
  ['a Trap that swaps with any site nearby', snare([trade({ term: 'nearby' })]), /another effect/u],
  ['a Trap that flows sideways', snare([slip('sideways')]), /another effect/u],
  ['a Trap that does nothing yet', snare([]), /another effect/u],
  ['a hill that targets what it flings', row('x', 'site', [{ ...everyTurn, target: [[{ term: 'atop' }, { term: 'minion' }]], effects: [toss('minion')] }]), /target/u],
  ['a minion that is a Trap', row('x', 'minion', [], { keywords: [{ keyword: 'trap' }] }), /keyword trap on a minion/u],
  ['a swing that is not the same each way', row('x', 'minion', [swing(1)]), /"choose"/u],
  ['a spell of its own that others may cast', row('x', 'minion', [ownDraw('ally')]), /draw with to/u],
  ['a column replaced from the far side', row('x', 'magic', [column('north')]), /"select"/u],
  ['an Automaton with no power', row('x', 'artifact', [refuses('forciblyMoved')], { stats: { ...automaton.stats, attack: null } }), /attack is blank/u],
  ['a relic that stays put', row('x', 'artifact', [refuses('forciblyMoved')], { stats: { ...automaton.stats, subtypes: ['Relic'] } }), /"cantBe"/u],
  ['shots of everyone over the edges', row('x', 'minion', [connects('topBottom', { term: 'projectile' })]), /joined edges/u],
  ['its own shots over every edge', row('x', 'minion', [connects('all', ...ownShots)]), /"connectEdges"/u],
  ['an Aura that disables below ground too', row('x', 'aura', [stilled('at')]), /"disable"/u],
  ['an untap at the second damage', row('x', 'minion', [roused(2)]), /how a minion/u],
  ['no damage while defending', row('x', 'minion', [unharmed('defending')]), /replacement/u],
  ['one affinity raised and never the other', row('x', 'site', [raised('gt', 'fire', 'earth', 'fire')], plain), /its condition/u],
  ['the higher affinity raised', row('x', 'site', [raised('gt', 'earth', 'earth', 'fire'), raised('lt', 'fire', 'earth', 'fire')], plain), /its condition/u],
  ['a shot that disables around the unit it hit', row('x', 'magic', [offered(coldShot('it'))]), /not around the impact/u],
  ['a shot with its range and a falling amount', row('x', 'magic', [offered({ op: 'projectile', range: 2, hit: [{
    control: 'if', condition: { cond: 'compare', op: 'le', a: { quantity: 'step' }, b: 1 },
    effects: [damage(1, it1)].map((hit) => ({ ...hit, n: { quantity: 'sub', a: 6, b: { quantity: 'step' } } })),
  }] })]), /range beside/u],
  ['a gush of too much', row('x', 'magic', [offered(...gush(99))]), /not a plain number/u],
  ['a puff that disables for this turn only', row('x', 'magic', [offered(...puff('thisTurn'))]), /"disable"/u],
  ['damage to some and a disable of others', row('x', 'minion', [chill('unit')]), /"disable": whom/u],
  ['a lure of any unit', row('x', 'minion', [beckon('ally')]), /"if"/u],
  ['a keyword other than Lethal under Stealth', row('x', 'minion', [lit('charge')]), /its condition/u],
  ['Stealth broken by a site', row('x', 'site', [{ ...breaking, effects: [{ op: 'draw' }] }]), /how a site/u],
  ['a dead minion of a named owner', row('x', 'minion', [buried([{ term: 'mine' }])]), /how a minion/u],
  ['every minion returned', row('x', 'minion', [{ ...when('genesis'), effects: [summoned('ally')] }]), /"toZone"/u],
  ['a site traded for spells', row('x', 'magic', [offered(...given(2, 'spellbook'))]), /"sacrifice"/u],
  ['a call to minions from further off', row('x', 'magic', [rallied('nearby')]), /move: whom/u],
  ['a corner once each turn', row('x', 'minion', [corner('turn')]), /how a minion/u],
  ['an eddy that leaves for the cemetery', row('x', 'aura', [eddy('cemetery')]), /how an aura/u],
  ['a cast anywhere away from allies, with no limit', row('x', 'minion', [{ kind: 'static', effects: [{ op: 'allow', act: 'cast', at: away }] }]), /all the time/u],
  ['a cast by an unknown kind', row('x', 'magic', [
    { kind: 'static', effects: [{ op: 'allow', act: 'cast', what: [{ term: 'self' }], recipients: [{ anyOf: [{ term: 'sub', type: 'snail' }] }] }] }, offered({ op: 'draw' }),
  ]), /who else casts it/u],
  ['a note', row('x', 'minion', [], { notes: ['read me'] }), /note/u],
  ['open points', row('x', 'minion', [], { provenance: { openPoints: ['?'] } }), /open points/u],
  ['an unknown row field', { ...row('x', 'minion', []), lost: 'text' } as Row, /unknown field/u],
  ['an unknown keyword', row('x', 'minion', [], { keywords: [{ keyword: 'sparkling' }] }), /keyword sparkling/u],
  ['a blank number', row('x', 'magic', [], { stats: { cost: null, threshold: {} } }), /cost is blank/u],
  ['an unknown effect', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'draw' }, { op: 'sing' }] }]), /"sing"/u],
  ['every one written as 99', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'draw', n: 99 }] }]), /not a plain number/u],
  ['a target nothing uses', row('x', 'magic', [{ kind: 'spell', target: [[{ term: 'minion' }]], effects: [{ op: 'draw' }] }]), /do not use/u],
  ['two targets at once', row('x', 'magic', [
    { kind: 'spell', target: [[{ term: 'n', n: 2 }, { term: 'minion' }]], effects: [damage(1, [{ term: 'target' }])] }]), /whose unit/u],
  ['a trigger a site has no program for', row('x', 'site', [{ ...when('endTurn', you), effects: [{ op: 'draw' }] }]), /how a site/u],
  ['units at a targeted site, which may be under it', row('x', 'site', [{
    ...when('genesis'), target: [[{ term: 'site' }, { term: 'nearby' }]],
    effects: [damage(1, [{ term: 'minion' }, { term: 'at', of: [{ term: 'target' }] }])],
  }]), /where its target is/u],
  ['two abilities for one place', row('x', 'minion', [
    { ...when('genesis'), effects: [{ op: 'draw' }] }, { ...when('genesis'), effects: [shot(1)] }]), /a second genesisProgram/u],
  ['an unsettled extension', row('x', 'avatar', [{ kind: 'extension', shape: 'later', file: 'f' }]), /extension later/u],
  ['a skipped untap that follows nothing', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'skipUntap', recipients: it1 }] }]), /whose/u],
  ['a strike on another unit when none is picked', row('x', 'minion', [{
    ...when('endTurn', you), target: [[{ term: 'unit' }, { term: 'nearby' }, { term: 'upTo', n: 1 }]], effects: [strikeOr('caster')] }]), /"if"/u],
  ['a strike whose target must be picked', row('x', 'minion', [{
    ...when('endTurn', you), target: [[{ term: 'unit' }, { term: 'nearby' }]], effects: [strikeOr('self')] }]), /must be picked/u],
  ['a caster left out where nothing was cast', row('x', 'minion', [{
    ...when('genesis'), effects: [damage(1, [{ term: 'nearby' }, { term: 'unit' }, { term: 'other', than: [{ term: 'caster' }] }])] }]), /selector other/u],
  ['a flood around nothing in particular', row('x', 'minion', [{ kind: 'activated', cost: [{ cost: 'tap' }], effects: [
    { op: 'setTerrain', t: 'flooded', duration: { until: 'thisTurn' }, recipients: [{ term: 'site' }, { term: 'n', n: 1 }] }] }]), /which site/u],
  ['a flood of many sites that is no spell', row('x', 'minion', [{ kind: 'activated', cost: [{ cost: 'tap' }], effects: [
    { op: 'setTerrain', t: 'flooded', duration: { until: 'thisTurn' }, recipients: [{ term: 'site' }, { term: 'adjacent', of: water }] }] }]), /outside a spell/u],
  ['a disable for this turn only', row('x', 'minion', [{ ...when('genesis'), target: [[{ term: 'unit' }, { term: 'adjacent' }]],
    effects: [{ op: 'disable', duration: { until: 'thisTurn' }, recipients: [{ term: 'target' }] }] }]), /"disable": how long/u],
  ['a site with no list of subtypes', row('x', 'site', [], { stats: { elements: ['Water'], threshold: { water: 1 } } }), /not listed/u],
  ['a site ability with no limit', row('x', 'site', [{ kind: 'activated', effects: [{ op: 'draw' }] }]), /how a site/u],
  ['an artifact that rolls for another amount', row('x', 'artifact', rolls(3)), /"select"|"grantAbility"|static/u],
  ['a doom on other sites', row('x', 'aura', doomed('elite')), /how an aura/u],
  ['a sleep that ends some other way', row('x', 'minion', [disabledUntil('healed')]), /"disable"/u],
  ['a spell that reaches three steps', row('x', 'magic', [{
    kind: 'spell', target: [[{ term: 'site' }, { term: 'water' }, { term: 'within', n: 3, of: caster }]],
    effects: [{ op: 'destroy', recipients: [{ term: 'minion' }, atTarget] }] }]), /selector site/u],
  ['a spell measured from a card that is nowhere', row('x', 'minion', [{
    ...when('genesis'), target: [[{ term: 'unit' }, { term: 'nearby', of: caster }]], effects: [damage(1, [{ term: 'target' }])] }]), /selector nearby/u],
  ['a caster of one element twice', row('x', 'minion', [], { keywords: [{ keyword: 'spellcaster', e: 'fire/fire' }] }), /keyword spellcaster/u],
  ['an artifact with no rarity', row('x', 'artifact', rolls(4), { stats: { cost: 1, elements: [], subtypes: [], threshold: {} } }), /rarity/u],
  ['a wandering aura with another number', row('x', 'aura', wanders(2)), /how an aura/u],
  ['the second hit prevented', row('x', 'minion', [firstHit(2)]), /replacement/u],
  ['damage prevented from a kind that minions have', row('x', 'minion', [
    { kind: 'replacement', effects: [{ op: 'preventDamage', from: [{ term: 'sub', type: 'Dragon' }] }] }]), /preventDamage/u],
  ['damage to a target that may be an artifact', row('x', 'magic', [
    { kind: 'spell', target: [[things]], effects: [damage(1, [{ term: 'target' }])] }]), /never picks/u],
  ['submerging where nothing was picked', row('x', 'magic', [
    { kind: 'spell', effects: [{ op: 'submerge', recipients: [things, { term: 'at', of: [{ term: 'target' }] }] }] }]), /submerge: what/u],
  ['a strike by a spell, which has no power', row('x', 'magic', [
    { kind: 'spell', target: [[{ term: 'minion' }]], effects: [{ op: 'strike', what: [{ term: 'target' }] }] }]), /strike: whom/u],
  ['a unit with less power that may be an avatar', row('x', 'minion', [{
    ...when('genesis'), target: [[{ term: 'unit' }, { term: 'power', op: 'lt', n: { quantity: 'power' } }]], effects: [damage(1, [{ term: 'target' }])] }]), /whose power/u],
  ['a site sacrificed without any affinity', row('x', 'site', [{
    kind: 'activated', cost: [{ cost: 'sacrifice' }], effects: [damage(1, [{ term: 'unit' }, { term: 'at', of: [{ term: 'site' }, { term: 'nearby' }] }])] }]), /how a site/u],
  ['several cards from the bottom of no deck', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'draw', n: 2, end: 'bottom' }] }]), /end of no deck/u],
  ['a pull of two units', row('x', 'magic', [{
    kind: 'spell', target: [[{ term: 'water' }, { term: 'site' }]], effects: [{ op: 'drag', to: [{ term: 'target' }],
      recipients: [{ term: 'unit' }, { term: 'region', r: 'surface' }, { term: 'adjacent', of: [{ term: 'target' }] }, { term: 'n', n: 2 }] }] }]), /drag: whom/u],
  ['damage to everyone in its body of water', row('x', 'minion', [{
    ...when('genesis'), effects: [damage(1, [{ term: 'unit' }, { term: 'at', of: [{ term: 'site' }, { term: 'connected', via: water }] }])] }]), /no place/u],
  ['control of all minions with little power', row('x', 'minion', [{
    kind: 'static', effects: [{ op: 'gainControl', recipients: [{ term: 'minion' }, { term: 'power', op: 'le', n: 2 }] }] }]), /of which subtype/u],
  ['power for a kind of artifact', row('x', 'minion', [{
    kind: 'static', effects: [{ op: 'modPower', n: 1, recipients: [{ term: 'sub', type: 'weapon' }] }] }]), /a weapon/u],
  ['more power for an enemy', row('x', 'magic', [{ kind: 'spell', effects: [{
    op: 'modPower', n: 2, recipients: [{ term: 'n', n: 1 }, { term: 'enemy' }, { term: 'unit' }], duration: { until: 'thisTurn' } }] }]), /who gets it/u],
  ['more power that stays', row('x', 'magic', [{ kind: 'spell', effects: [{
    op: 'modPower', n: 2, recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'unit' }] }] }]), /how long/u],
  ['healing by a number', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'heal', n: 2, recipients: [{ term: 'self' }] }] }]), /how much/u],
  ['a follow-up to something other than surfacing', row('x', 'magic', [
    { kind: 'spell', effects: [{ op: 'draw' }, { control: 'ifdo', effects: [{ op: 'draw' }] }] }]), /after anything but/u],
  ['a place near an ally of a kind it does not know', row('x', 'magic', [{
    kind: 'spell', target: [[{ term: 'location' }, {
      anyOf: [{ term: 'nearby', of: [{ term: 'caster' }] }, { term: 'nearby', of: [{ term: 'sub', type: 'snail' }, { term: 'ally' }] }],
    }]], effects: [damage(2, [{ term: 'unit' }, { term: 'at', of: [{ term: 'target' }] }])] }]), /near a snail/u],
  ['a minion with no list of subtypes', row('x', 'minion', [], { stats: { attack: 1, cost: 1, defense: 1, elements: ['Fire'] } }), /subtypes are not listed/u],
  ['a card with no list of elements', row('x', 'magic', [], { stats: { cost: 1 } }), /elements are not listed/u],
  ['an avatar with a subtype', row('x', 'avatar', [], { stats: { attack: 1, defense: 1, elements: ['None'], life: 20, subtypes: ['Dragon'] } }), /avatar with a subtype/u],
  ['a target of a kind it does not know', row('x', 'minion', [{ ...when('genesis'), target: [[{ term: 'enemy' }, { term: 'sub', type: 'robot' }, { term: 'nearby' }]],
    effects: [{ op: 'destroy', recipients: [{ term: 'target' }] }] }]), /a robot/u],
  ['an enemy picked for a mark', row('x', 'minion', [{ ...when('genesis'), effects: [
    { op: 'grantKw', kw: 'ward', recipients: [{ term: 'n', n: 1 }, { term: 'enemy' }, { term: 'minion' }] }] }]), /who gets it/u],
  ['a mark for this turn', row('x', 'minion', [{ ...when('genesis'), effects: [
    { op: 'grantKw', kw: 'ward', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'minion' }], duration: { until: 'thisTurn' } }] }]), /grant of ward/u],
  ['power of its own that stays', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'modPower', n: 1 }] }]), /how long/u],
  ['a token for nobody in particular', row('x', 'minion', [{ ...when('genesis'), effects: [
    { op: 'token', name: 'bones', at: [{ term: 'here' }], recipients: [{ term: 'enemy' }] }] }]), /has no row|whose/u],
  ['dead minions banished', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'banish', recipients: [{ term: 'n', n: 1 }, { term: 'minion' }, { term: 'zone', z: 'cemetery' }] }] }]),
    /selector zone/u],
  ['a lone kind of thing that is silenced, Avatars among them', lasts('minion', { op: 'silence', recipients: [{ term: 'enemy' }, { term: 'unit' }, { term: 'nearby' }] }), /an Avatar among them/u],
  ['minions atop sites near a minion that lose Charge', lasts('minion', { op: 'loseKw', kw: 'charge', recipients: [{ term: 'atop', of: [{ term: 'nearby' }, { term: 'site' }] }, { term: 'minion' }] }), /selector atop/u],
  ['a keyword lost that the engine keeps', lasts('minion', { op: 'loseKw', kw: 'submerge', recipients: [{ term: 'minion' }, { term: 'nearby' }] }), /"loseKw"/u],
  ['mana from a site for its own side', lasts('site', { op: 'provide', r: 'mana', v: '1' }), /for whom/u],
  ['a site that gives everyone what it lacks', lasts('site', { op: 'provide', r: 'threshold', v: 'f', recipients: [{ term: 'player' }] }), /other than the site/u],
  ['an unheard of threshold', lasts('artifact', { op: 'provide', r: 'threshold', v: 'ex' }), /thresholds: which/u],
  ['cheaper beasts', lasts('site', { op: 'modCost', n: -1, recipients: [{ term: 'sub', type: 'beast' }] }), /cost: selector sub/u],
  ['free steps over any ground', lasts('minion', { op: 'freeMove', where: [{ term: 'land' }] }), /"freeMove"/u],
  ['edges joined for everything', lasts('artifact', { op: 'connectEdges', edge: 'all' }), /"connectEdges"/u],
  ['a flight to a wounded minion', row('x', 'minion', [{ kind: 'triggered', trigger: [{ event: 'genesis' }], effects: [{ op: 'move', by: 'flying', to: [{ term: 'minion' }, { term: 'wounded' }] }] }]), /move: whom/u],
  ['a step beside something else', row('x', 'minion', [{ kind: 'triggered', trigger: [{ event: 'genesis' }], effects: [{ op: 'move', n: 2 }] }]), /move: whom/u],
  ['minions near it that only cannot dive', lasts('site', { op: 'cant', act: 'submerge', recipients: [{ term: 'minion' }, { term: 'nearby' }] }), /"cant" all the time/u],
  ['a border behind it', lasts('site', { op: 'cant', act: 'traverse', what: [{ term: 'border', side: 'back' }], recipients: [{ term: 'grounded' }, { term: 'unit' }] }), /"cant"/u],
  ['a border that stops fliers', lasts('site', { op: 'cant', act: 'traverse', what: [{ term: 'border', side: 'forward' }], recipients: [{ term: 'unit' }] }), /"cant"/u],
  ['minions that cannot leave from further off', lasts('minion', { op: 'cant', act: 'leave', at: [{ term: 'location' }, { term: 'nearby' }], recipients: [{ term: 'minion' }] }), /another place/u],
  ['a base power other than none', lasts('site', { op: 'setPower', n: 1, recipients: [{ term: 'here' }, { term: 'minion' }] }), /"setPower"/u],
  ['a minion that makes Spellcasters', lasts('minion', { op: 'grantKw', kw: 'spellcaster', recipients: [{ term: 'here' }, { term: 'minion' }] }), /"grantKw"/u],
  ['a site with power of its own', lasts('site', { op: 'cantBe', act: 'hitByProjectile' }), /projectiles: whom/u],
  ['power for each thing it cannot count', lasts('minion', { op: 'modPower', n: 1, per: { quantity: 'count', of: [{ term: 'nearby' }, { term: 'artifact' }] } }), /"modPower"/u],
  ['an Aura that strengthens', lasts('aura', { op: 'modPower', n: 1, recipients: [{ term: 'here' }, { term: 'minion' }] }), /"modPower"/u],
  ['a card thrown away from hand', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'discard', recipients: [{ term: 'mine' }, { term: 'n', n: 1 }] }] }]), /which cards/u],
  ['every unit in the realm destroyed', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'destroy', recipients: [{ term: 'ally' }] }] }]), /everyone in the realm/u],
  ['two allies untapped', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'untap', recipients: [{ term: 'n', n: 2 }, { term: 'ally' }, { term: 'nearby' }] }] }]), /untap: who/u],
  ['a lasting keyword it does not know', row('x', 'minion', [{ kind: 'static', effects: [
    { op: 'grantKw', kw: 'stealth', recipients: [{ term: 'sub', type: 'beast' }, { term: 'nearby' }] }] }]), /"grantKw" all the time/u],
  ['power while it has another keyword', row('x', 'minion', [{ kind: 'static', condition: { cond: 'exists', of: [{ term: 'kw', kw: 'stealth' }, { term: 'self' }] },
    effects: [{ op: 'modPower', n: 1 }] }]), /its condition/u],
  ['a token at every site near it', row('x', 'minion', [{ ...when('genesis'), effects: [{ control: 'foreach',
    of: [{ term: 'here', not: true }, { term: 'nearby' }, { term: 'site' }], effects: [{ op: 'token', name: 'bones', at: it1 }] }] }]), /"foreach"/u],
  ['cards returned from either cemetery', row('x', 'magic', [{ kind: 'spell', effects: [
    { op: 'select', as: 'r1', recipients: [{ term: 'upTo', n: 3 }, { term: 'allSame', prop: 'zone' }, { term: 'zone', z: 'cemetery' }] },
    { op: 'toZone', z: 'spellbook', place: 'bottom', recipients: [{ term: 'ref', label: 'r1' }] }, { op: 'draw', deck: 'spellbook' }] }]), /"select"/u],
  ['life lost by nobody in particular', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'loseLife', n: 1, recipients: [{ term: 'enemy' }] }] }]), /loseLife: whose/u],
];

/** Lasting rules, marks and picked units, by what each adds to an otherwise plain invented card. */
const t = (...names: readonly string[]): JsonValue[] => names.map((term) => ({ term }));
const evil = { term: 'sub', type: 'evil' };
const byWater = { term: 'at', of: [{ term: 'connected', via: water }, { term: 'site' }] };
const nearSites = { term: 'at', of: t('nearby', 'site') };
const one = { term: 'n', n: 1 };
const thisTurn = { until: 'thisTurn' };
const near = { area: 'source', relation: 'nearby' };
const steady = (...effects: readonly Json[]): Json => ({ staticProgram: { effects } });
const added: readonly (readonly [string, Row, Json])[] = ([
  ['minion', [{ op: 'modPower', n: 2, recipients: [...t('ally', 'other', 'unit'), byWater] }],
    steady({ op: 'mod-power', amount: 2, recipients: { area: 'source-body-of-water', controller: 'allied', excludeSource: true } })],
  ['site', [{ op: 'modPower', n: 2, recipients: [...t('here', 'unit'), evil] }],
    steady({ op: 'mod-power', amount: 2, recipients: { area: 'source', relation: 'source-site', kind: 'minion', subtype: 'Evil' } })],
  ['site', [{ op: 'setPower', n: 0, recipients: [...t('here'), { term: 'sub', type: 'troll' }] }],
    steady({ op: 'no-power', recipients: { area: 'source', relation: 'source-site', kind: 'minion', subtype: 'Troll' } })],
  ['minion', [{ op: 'modPower', n: 3, per: { quantity: 'count', of: t('nearby', 'site') } }],
    steady({ op: 'mod-power', amount: 3, recipients: 'self', per: { sourceSites: { relation: 'nearby' } } })],
  ['avatar', [{ op: 'modPower', n: 2, per: { quantity: 'count', of: [{ term: 'element', e: 'air' }, ...t('adjacent', 'site')] } }],
    steady({ op: 'mod-power', amount: 2, recipients: 'self', per: { sourceSites: { relation: 'adjacent', element: 'air' } } })],
  ['minion', [{ op: 'modPower', n: 1, per: { quantity: 'count', of: [{ term: 'kw', kw: 'ward' }] } }],
    steady({ op: 'mod-power', amount: 1, recipients: 'self', per: { wards: 'realm' } })],
  ['minion', [{ op: 'modPower', n: 2, per: { quantity: 'count', of: [{ term: 'same', prop: 'row' }, { term: 'void' }] } }],
    steady({ op: 'mod-power', amount: 2, recipients: 'self', per: { voids: 'source-row' } })],
  ['minion', [{ op: 'grantKw', kw: 'submerge', recipients: [nearSites, ...t('ally', 'minion')] }],
    steady({ op: 'grant-keyword', keyword: 'submerge', recipients: { area: 'sites-near-source', kind: 'minion', controller: 'allied' } })],
  ['site', [{ op: 'grantKw', kw: 'burrowing', recipients: [nearSites, { term: 'sub', type: 'goblin' }, ...t('minion')], whileSummoned: true }],
    steady({ op: 'grant-keyword', keyword: 'burrowing', recipients: { area: 'sites-near-source', kind: 'minion', subtype: 'Goblin' }, whileSummoned: true })],
  ['artifact', [{ op: 'grantKw', kw: 'airborne', recipients: t('minion', 'nearby') }, { op: 'grantKw', kw: 'ranged', n: 2, recipients: t('bearer') },
    { op: 'grantKw', kw: 'movement', n: 3, recipients: t('bearer') }],
  steady({ op: 'grant-keyword', keyword: 'airborne', recipients: { ...near, kind: 'minion' } }, { op: 'grant-ranged', steps: 2, recipients: 'bearer' },
    { op: 'mod-movement', amount: 3, recipients: 'bearer' })],
  ['site', [{ op: 'grantKw', kw: 'spellcaster', recipients: t('here', 'ally', 'minion') }],
    steady({ op: 'grant-keyword', keyword: 'spellcaster', recipients: { area: 'source', relation: 'source-site', kind: 'minion', controller: 'allied' } })],
  ['minion', [{ op: 'cantBe', act: 'attacked', recipients: t('location', 'nearby') }, { op: 'cantBe', act: 'defended' },
    { op: 'cantBe', act: 'attacked', recipients: t('minion', 'adjacent', 'other') }],
  steady({ op: 'sites-cannot', act: 'be-attacked', sites: 'near-source' }, { op: 'cannot', act: 'be-defended', recipients: 'self' },
    { op: 'cannot', act: 'be-attacked', recipients: { area: 'source', relation: 'adjacent', kind: 'minion', excludeSource: true } })],
  ['site', [{ op: 'cantBe', act: 'attacked' }, { op: 'cant', act: 'traverse', what: [{ term: 'border', side: 'forward' }], recipients: t('ally', 'grounded', 'unit') }],
    steady({ op: 'sites-cannot', act: 'be-attacked', sites: 'source' }, { op: 'no-crossing', border: 'ahead-of-source', controller: 'allied' })],
  ['minion', [{ op: 'cantBe', act: 'defended', recipients: [{ term: 'attackedBy', who: t('self') }, { term: 'unit' }] },
    { op: 'cant', act: 'defendAlone', recipients: t('enemy', 'minion', 'nearby') }, { op: 'cant', act: 'untap', recipients: t('enemy', 'minion') },
    { op: 'cantBe', act: 'hitByProjectile', recipients: t('nearby', 'ally') }, { op: 'cantBe', act: 'immobilized' }],
  { cannotBeImmobilized: true, ...steady({ op: 'cannot', act: 'targets-be-defended', recipients: 'self' },
    { op: 'cannot', act: 'defend-alone', recipients: { ...near, kind: 'minion', controller: 'enemy' } },
    { op: 'cannot', act: 'untap', recipients: { area: { realm: {} }, kind: 'minion', controller: 'enemy' } },
    { op: 'cannot', act: 'be-hit-by-projectiles', recipients: { ...near, controller: 'allied' } }) }],
  ['minion', [{ op: 'cant', act: 'leave', at: t('location', 'nearby'), recipients: t('nearby', 'minion') }],
    steady({ op: 'cannot', act: 'leave', recipients: { ...near, kind: 'minion' } })],
  ['site', [{ op: 'cant', act: 'submerge', recipients: t('here', 'minion') }, { op: 'cant', act: 'surface', recipients: [...t('here', 'minion'), { term: 'region', r: 'underwater' }] }],
    steady({ op: 'cannot', act: 'submerge-or-surface', recipients: { area: 'source', relation: 'source-site', kind: 'minion' } })],
  ['artifact', [{ op: 'cantBe', act: 'targeted', by: t('magic'), recipients: t('bearer') }, { op: 'cantBe', act: 'damaged', by: t('magic'), recipients: t('bearer') }],
    steady({ op: 'cannot', act: 'be-targeted-by-magic', recipients: 'bearer' }, { op: 'cannot', act: 'be-damaged-by-magic', recipients: 'bearer' })],
  ['minion', [{ op: 'modPower', n: -2, recipients: t('minion', 'nearby', 'other') }, { op: 'loseKw', kw: 'airborne', recipients: t('minion', 'other') },
    { op: 'loseKw', kw: 'stealth', recipients: t('enemy', 'unit') }, { op: 'loseKw', kw: 'stealth', recipients: t('enemy', 'nearby'), permanent: true },
    { op: 'loseKw', kw: 'ward', recipients: [{ anyOf: t('site', 'unit') }, ...t('nearby')] }],
  steady({ op: 'lose-power', amount: 2, recipients: { ...near, kind: 'minion', excludeSource: true } },
    { op: 'lose-keyword', keyword: 'airborne', recipients: { area: { realm: {} }, kind: 'minion', excludeSource: true } },
    { op: 'lose-keyword', keyword: 'stealth', recipients: { area: { realm: {} }, kind: 'minion', controller: 'enemy' } },
    { op: 'strip-mark', mark: 'stealth', recipients: { ...near, kind: 'minion', controller: 'enemy' } },
    { op: 'strip-mark', mark: 'ward', sites: true, recipients: { ...near, kind: 'minion' } })],
  ['minion', [{ op: 'silence', recipients: t('minion', 'nearby', 'other') }], steady({ op: 'suppress', how: 'silenced', recipients: { ...near, kind: 'minion', excludeSource: true } })],
  ['artifact', [{ op: 'disable', recipients: [{ term: 'here' }, { term: 'sub', type: 'beast' }] }],
    steady({ op: 'suppress', how: 'disabled', recipients: { area: 'source', relation: 'here', kind: 'minion', subtype: 'Beast' } })],
  ['artifact', [{ op: 'disable', recipients: t('here', 'site') }], steady({ op: 'suppress-site', how: 'disabled', sites: 'source' })],
  ['site', [{ op: 'silence', recipients: [{ term: 'inDirection', dir: 'forward' }, ...t('adjacent', 'site')] }], steady({ op: 'suppress-site', how: 'silenced', sites: 'ahead-of-source' })],
  ['site', [{ op: 'loseAbility', recipients: t('nearby', 'other', 'site') }], steady({ op: 'suppress-site', how: 'silenced', sites: 'others-near-source' })],
  ['site', [{ op: 'loseKw', kw: 'charge', recipients: [{ term: 'atop', of: t('nearby', 'site') }, ...t('minion')] }],
    steady({ op: 'lose-keyword', keyword: 'charge', recipients: { ...near, kind: 'minion' } })],
  ['site', [{ op: 'connect', to: t('void'), movers: t('unit') }], steady({ op: 'linked-to-void' })],
  ['minion', [{ op: 'freeMove', where: t('location', 'water') }, { op: 'freeMove', dir: 'sideways' }, { op: 'connectEdges', edge: 'topBottom', movers: t('ally', 'here', 'unit') }],
    steady({ op: 'free-steps', between: 'water', recipients: 'self' }, { op: 'free-steps', between: 'sideways', recipients: 'self' },
      { op: 'joined-edges', edges: 'top-bottom', recipients: { area: 'source', relation: 'here', controller: 'allied' } })],
  ['minion', [{ op: 'freeMove', where: [{ term: 'occupied', by: t('other', 'unit'), not: true }, ...t('land', 'site')] }, { op: 'cant', act: 'defendAlone', recipients: t('enemy', 'unit') }],
    steady({ op: 'free-steps', between: 'empty-land', recipients: 'self' }, { op: 'cannot', act: 'defend-alone', recipients: { area: { realm: {} }, controller: 'enemy' } })],
  ['artifact', [{ op: 'cant', act: 'move', at: t('here'), recipients: t('enemy', 'grounded', 'unit') }], steady({ op: 'no-crossing', border: 'into-source', controller: 'enemy' })],
  ['artifact', [{ op: 'provide', r: 'mana', v: '2' }, { op: 'provide', r: 'threshold', v: 'ew', recipients: [{ term: 'controller', of: t('self') }] }],
    steady({ op: 'provide', mana: 2 }, { op: 'provide', elements: ['earth', 'water'] })],
  ['minion', [{ op: 'provide', r: 'mana', n: 3, per: { quantity: 'count', of: t('enemy', 'avatar', 'nearby') } }],
    steady({ op: 'provide', mana: 3, per: { count: { ...near, kind: 'avatar', controller: 'enemy' } } })],
  ['site', [{ op: 'provide', r: 'mana', v: '1', recipients: t('player') }, { op: 'provide', r: 'threshold', v: 'w', recipients: t('player') }],
    steady({ op: 'provide', mana: 1, opponent: true }, { op: 'provide', elements: ['water'], opponent: true })],
  ['site', [{ op: 'modCost', n: -2, recipients: [{ term: 'castTo', place: t('self') }, { term: 'rarity', r: 'elite' }, ...t('minion')] },
    { op: 'modCost', n: -1, recipients: [{ term: 'castTo', place: t('nearby', 'site') }, ...t('minion')] }],
  steady({ op: 'change-costs', cards: { kind: 'minion', rarity: 'elite' }, less: 2, to: 'source' }, { op: 'change-costs', cards: { kind: 'minion' }, less: 1, to: 'near-source' })],
  ['minion', [{ op: 'modCost', n: 1, recipients: [{ term: 'rarity', r: 'unique' }, ...t('spell')] }], steady({ op: 'change-costs', cards: { kind: 'spell', rarity: 'unique' }, more: 1 })],
  ['minion', [{ op: 'allow', act: 'carry', what: t('ally', 'unit'), n: 1 }, { op: 'allow', act: 'pickUp', what: [
    { term: 'manaCost', op: 'le', n: 3 }, { term: 'artifact' }, { term: 'carriedBy', who: t('unit') }] }, { op: 'allow', act: 'cast', from: 'cemetery' }],
  { mayCarry: { who: 'ally' }, picksUpCarriedArtifactsCosting: 3, castFromCemetery: true }],
  ['minion', [{ op: 'allow', act: 'carry', what: [{ term: 'power', op: 'lt', n: { quantity: 'power' } }, ...t('ally', 'minion')], n: 99 },
    { op: 'allow', act: 'cast', at: [{ anyOf: [{ term: 'region', r: 'underground' }, { term: 'region', r: 'underwater' }] }, ...t('location')] }],
  { mayCarry: { who: 'allied-minion', any: true, weaker: true }, castPlace: 'under-any-site' }],
  ['minion', [{ op: 'allow', act: 'cast', at: [{ term: 'occupied', by: t('enemy', 'unit'), not: true }, ...t('site')] }, { op: 'allow', act: 'carry', what: t('minion'), n: 1 }],
    { mayCarry: { who: 'minion' }, castPlace: 'site-without-enemies' }],
  ['minion', [{ op: 'restrictCast', to: [{ term: 'occupied', by: t('enemy', 'unit') }, ...t('ally', 'site')] },
    { op: 'allow', act: 'cast', at: t('here', 'site'), recipients: t('minion') }], { castPlace: 'own-site-with-enemy', ...steady({ op: 'open-sites', sites: 'source' }) }],
  ['aura', [{ op: 'allow', act: 'summon', at: t('affected', 'site'), recipients: t('ally', 'minion') }], steady({ op: 'open-sites', sites: 'source' })],
  ['site', [{ op: 'allow', act: 'cast', at: t('here', 'site'), recipients: [knightly, ...t('minion')], by: t('player'), ignoreThreshold: true }],
    steady({ op: 'open-sites', sites: 'source', anyone: true, cards: { subtype: 'Knight', orNameWords: ['Dame', 'Knight', 'Knights', 'Sir'] }, noThreshold: true })],
] as const).map(([type, effects, facts], index) => [`lasting rule ${index + 1}`, lasts(type, ...effects), facts]);
const marks: readonly (readonly [string, Row, Json])[] = [
  ['harm to its own site', row('x', 'minion', [{ ...when('endTurn', you), effects: [damage(3, t('here', 'site')), { op: 'heal', n: 1 }] }]),
    { atEndOfControllerTurnProgram: { effects: [{ op: 'damage-source-site', amount: 3 }, { op: 'heal', who: 'controller', amount: 1 }] } }],
  ['thresholds for a turn', row('x', 'site', [{ ...when('genesis'), effects: [{ op: 'provide', r: 'threshold', v: 'af', duration: thisTurn }] }]),
    { genesisProgram: { effects: [{ op: 'provide-affinity', elements: ['air', 'fire'] }] } }],
  ['a dear turn to come', row('x', 'minion', [{ ...when('genesis'), effects: [{
    op: 'modCost', n: 2, recipients: [{ term: 'spell' }, { term: 'castBy', who: t('opponent') }], duration: { until: 'duringTheirNextTurn' } }] }]),
  { genesisProgram: { effects: [{ op: 'raise-costs-next-turn', amount: 2 }] } }],
  ['a long nap', row('x', 'minion', [{ ...when('genesis'), target: [t('enemy', 'nearby', 'minion')], effects: [{ op: 'tap', recipients: t('target') }, { op: 'skipUntap', recipients: t('target') }] }]),
    { genesisProgram: { selection: { kind: 'unit', unitKind: 'minion', relation: 'nearby', controller: 'enemy' },
      effects: [{ op: 'tap', recipients: 'target' }, { op: 'skip-next-untap', recipients: 'target' }] } }],
  ['a last ward', row('x', 'minion', [{ ...when('deathrite'), effects: [{ control: 'may', effects: [{ op: 'grantKw', kw: 'ward', recipients: t('here', 'site') }] }] }]),
    { deathriteProgram: { effects: [{ op: 'may', then: 1 }, { op: 'ward-source-site' }] } }],
  ['a toll for each site', row('x', 'site', [{ ...when('genesis'), effects: [{ control: 'foreach', of: t('avatar', 'enemy'), effects: [
    { op: 'loseLife', n: { quantity: 'count', of: [{ term: 'controlledBy', who: it1 }, ...t('nearby', 'site')] }, recipients: it1 }] }] }]),
  { genesisProgram: { effects: [{ op: 'lose-life', who: 'opponent', amount: { sites: { area: 'near-source', controller: 'allied' } } }] } }],
  ['a step, then tapping', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'move', n: 1 }, { op: 'tap', recipients: t('here', 'other', 'unit') }] }]),
    { genesisProgram: { effects: [{ op: 'step', recipients: 'source', within: 'anywhere', layer: 'any' }, { op: 'tap', recipients: { query: { area: 'source', excludeSource: true } } }] } }],
  ['a last step it may take', row('x', 'minion', [{ ...when('endTurn', you), effects: [{ control: 'may', effects: [{ op: 'move', n: 1 }] }] }]),
    { atEndOfControllerTurnProgram: { effects: [{ op: 'step', recipients: 'source', within: 'anywhere-or-stay', layer: 'any' }] } }],
  ...([['away', t('self'), 'away-from-source', 'any'], ['toward', t('here'), 'onto-source', 'same']] as const).map(([way, from, within, layer]): [string, Row, Json] => [
    `an enemy sent ${way}`, row('x', 'minion', [{ ...when('genesis'), target: [t('adjacent', 'enemy', 'minion')], effects: [{ op: 'move', n: 1, [way]: from, recipients: t('target') }] }]),
    { genesisProgram: { selection: { kind: 'unit', unitKind: 'minion', relation: 'adjacent', controller: 'enemy' }, effects: [{ op: 'step', recipients: 'target', within, layer }] } }]),
  ['a flight to an ally', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'move', by: 'flying', to: [one, ...t('ally', 'minion')] }, { op: 'grantKw', kw: 'ward', recipients: it1 }] }]),
    { genesisProgram: { selection: { kind: 'unit', unitKind: 'minion', relation: 'anywhere', controller: 'allied' },
      effects: [{ op: 'step', recipients: 'source', within: 'fly-to-target', layer: 'any' }, { op: 'give-ward', recipients: 'target' }] } }],
  ['a leap', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'teleport', to: [{ term: 'here', not: true }, ...t('nearby')] }] }]),
    { genesisProgram: { effects: [{ op: 'teleport-source', to: 'nearby' }] } }],
  ['ground that trades places', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'swap', what: t('here', 'site'), with: [one, ...t('adjacent', 'other', 'site')], carrying: 'normalSize' }] }]),
    { genesisProgram: { effects: [{ op: 'choose-site', area: 'bordering-source' }, { op: 'swap-sites', site: 'chosen' }] } }],
  ['broken wards', row('x', 'site', [{ ...when('genesis'), effects: [{ op: 'loseKw', kw: 'ward', recipients: [{ term: 'kw', kw: 'ward' }, ...t('nearby')] }] }]),
    { genesisProgram: { effects: [{ op: 'break-wards-nearby' }] } }],
  ['two sites joined', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'connect', among: [{ term: 'n', n: 2 }, ...t('site')], movers: t('unit'), duration: thisTurn }] }]),
    { effectProgram: { selection: { kind: 'site', relation: 'anywhere' }, effects: [{ op: 'choose-site', area: 'other-than-target' }, { op: 'link-sites', sites: 'target-and-chosen' }] } }],
  ...(['water', 'land'] as const).map((ground): [string, Row, Json] => [`${ground} joined`, row('x', 'magic', [{ kind: 'spell', effects: [{
    op: 'connect', among: [{ term: 'connected', via: t('site', ground), of: [one, ...t('site', ground)] }, ...t('site')], movers: t('ally', 'unit'), duration: thisTurn }] }]),
  { effectProgram: { selection: { kind: 'site', relation: 'anywhere', ...(ground === 'water' ? { terrain: 'water' } : {}) }, effects: [{ op: 'link-sites', sites: ground, controller: 'allied' }] } }]),
  ['warded ground', row('x', 'site', [], { keywords: [{ keyword: 'ward' }] }), { ward: true }],
  ['a ward for its site', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'grantKw', kw: 'ward', recipients: t('here', 'site') }] }]),
    { genesisProgram: { effects: [{ op: 'ward-source-site' }] } }],
  ['a mark it may give', row('x', 'site', [{ ...when('genesis'), effects: [{ control: 'may', effects: [
    { op: 'grantKw', kw: 'ward', recipients: [one, ...t('ally', 'minion', 'nearby')] }] }] }]),
  { genesisProgram: { effects: [{ op: 'choose-unit', relation: 'nearby', kind: 'minion', alliedOnly: true, optional: true }, { op: 'give-ward', recipients: 'chosen' }] } }],
  ['power of its own', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'modPower', n: 2, duration: thisTurn }] }]),
    { genesisProgram: { effects: [{ op: 'grant', modifier: 'power', amount: 2, duration: 'this-turn', recipients: 'source' }] } }],
  ['a nearby kin strengthened', row('x', 'magic', [{ kind: 'spell', effects: [
    { op: 'modPower', n: 2, recipients: [one, { term: 'nearby', of: t('caster') }, { term: 'ally' }, { term: 'sub', type: 'giant' }], duration: thisTurn }] }]),
  { effectProgram: { effects: [{ op: 'choose-unit', relation: 'nearby', kind: 'minion', alliedOnly: true, subtype: 'Giant' },
    { op: 'grant', modifier: 'power', amount: 2, duration: 'this-turn', recipients: 'chosen' }] } }],
  ['evil driven off', row('x', 'magic', [{ kind: 'spell', effects: [
    { op: 'banish', recipients: [one, { term: 'nearby', of: t('caster') }, evil] }, { op: 'destroy', recipients: [{ term: 'nearby', of: t('caster') }, evil] }] }]),
  { effectProgram: { effects: [{ op: 'choose-unit', relation: 'nearby', kind: 'minion', subtype: 'Evil' }, { op: 'banish', recipients: 'chosen' },
    { op: 'destroy', recipients: { query: { ...near, kind: 'minion', subtype: 'Evil' } } }] } }],
  ['an enemy beast slain', row('x', 'minion', [{ ...when('genesis'), target: [[...t('enemy', 'adjacent'), { term: 'sub', type: 'beast' }]],
    effects: [{ op: 'destroy', recipients: t('target') }] }]),
  { genesisProgram: { selection: { kind: 'unit', unitKind: 'minion', relation: 'adjacent', controller: 'enemy', subtype: 'Beast' }, effects: [{ op: 'destroy', recipients: 'target' }] } }],
  ['a spell any ally may cast', row('x', 'magic', [{ kind: 'static', effects: [{ op: 'allow', act: 'cast', what: t('self'), recipients: t('ally', 'unit') },
    { op: 'allow', act: 'cast', what: t('self'), from: 'cemetery', thenBanish: true }] }, { kind: 'spell', effects: [shot(1)] }]),
  { alsoCastBy: ['*'], castFromCemeteryThenBanished: true, effectProgram: { effects: [{ op: 'choose-direction' }, { op: 'projectile', amount: 1 }] } }],
  ['a dead beast brought near', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'deploy', to: [{ term: 'nearby', of: t('caster') }],
    recipients: [one, { term: 'sub', type: 'beast' }, zone('cemetery')] }] }]),
  { effectProgram: { effects: [{ op: 'choose-card', from: 'any-cemetery', cards: { kind: 'minion', subtypes: ['Beast'] } }, { op: 'bring-in-card', at: 'near-source' }] } }],
  ['an old weapon it may take up', row('x', 'minion', [{ ...when('deathrite'), effects: [{ control: 'may', effects: [{ op: 'deploy', to: t('here'),
    recipients: [one, { term: 'sub', type: 'weapon' }, ...t('mine', 'artifact'), zone('cemetery')] }] }] }]),
  { deathriteProgram: { effects: [{ op: 'choose-card', from: 'own-cemetery', cards: { kind: 'artifact', subtypes: ['Weapon'] }, optional: true }, { op: 'bring-in-card', at: 'source' }] } }],
  ['anything broken', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'deploy', to: t('here'), recipients: [one, ...t('artifact'), zone('cemetery')] }] }]),
    { genesisProgram: { effects: [{ op: 'choose-card', from: 'any-cemetery', cards: { kind: 'artifact' } }, { op: 'bring-in-card', at: 'source' }] } }],
  ['townsfolk on call', row('x', 'site', [{ ...when('genesis'), effects: [{ control: 'may', effects: [{ op: 'cast', free: false, to: t('here'),
    recipients: [one, { term: 'word', word: 'townsfolk' }, ...t('mine'), zone('collection')] }] }] }]),
  { genesisProgram: { effects: [{ op: 'cast-card', from: 'collection', cards: { kind: 'minion', orNameWords: ['Townsfolk'] }, atSource: true }] } }],
  ['a dead spell to cast', row('x', 'minion', [{ ...when('genesis'), effects: [{ control: 'may', effects: [{ op: 'cast', free: false, by: t('self'),
    recipients: [one, { term: 'rarity', r: 'elite' }, ...t('magic'), zone('cemetery')], thenBanish: true }] }] }]),
  { genesisProgram: { effects: [{ op: 'cast-card', from: 'any-cemetery', cards: { kind: 'magic', rarity: 'elite' }, bySource: true, thenBanished: true }] } }],
  ['a knight beside a beast', row('x', 'magic', [{ kind: 'spell', effects: [{ control: 'if',
    condition: { cond: 'exists', of: [{ term: 'ally' }, { term: 'rarity', r: 'ordinary' }, { term: 'sub', type: 'beast' }, { term: 'minion' }] },
    effects: [{ control: 'may', effects: [{ op: 'deploy', to: [{ term: 'at', of: [one, { term: 'thoseInCondition' }] }],
      recipients: [knightly, one, ...t('minion', 'mine'), zone('hand')] }] }] }] }]),
  { effectProgram: { effects: [{ op: 'choose-unit', relation: 'anywhere', kind: 'minion', alliedOnly: true, ordinary: true, subtype: 'Beast' },
    { op: 'choose-card', from: 'hand', cards: { kind: 'minion', orNameWords: ['Dame', 'Knight', 'Knights', 'Sir'] }, optional: true }, { op: 'bring-in-card', at: 'chosen' }] } }],
  ['Sir x of the Townsfolk', row('Sir x of the Townsfolk', 'minion', []), { nameWords: ['Sir', 'Townsfolk'] }],
  ...([
    ['enemy-turn', { cond: 'turnOf', who: t('opponent') }],
    ['lost-life-this-turn', { cond: 'history', what: 'losesLife', period: 'thisTurn', of: you }],
    ['ally-died-last-enemy-turn', { cond: 'history', what: 'dies', period: 'opponentsLastTurn', of: t('ally', 'unit') }],
    ['alone-furthest-forward', { cond: 'exists', of: [{ term: 'furthestForward', of: t('ally', 'unit'), alone: true }, ...t('self')] }],
    ['no-enemy-here', { cond: 'exists', of: t('enemy', 'here', 'unit'), not: true }],
    ['no-allied-ward-adjacent', { cond: 'exists', of: [...t('adjacent', 'ally'), { term: 'kw', kw: 'ward' }], not: true }],
    [{ 'own-back-row-away-from': ['a', 'b'] }, { all: [
      { cond: 'exists', of: [{ term: 'nearby' }, { anyOf: [{ term: 'cardId', id: 'b' }, { term: 'cardId', id: 'a' }] }], not: true },
      { cond: 'exists', of: t('backRow', 'self') },
    ] }],
  ] as const).map(([condition, asked], index): [string, Row, Json] => [`strength at times ${index + 1}`, row('x', 'minion', [
    { kind: 'static', condition: asked, effects: [{ op: 'modPower', n: 2 }] }, { kind: 'static', condition: asked, effects: [{ op: 'grantKw', kw: 'charge' }] }]),
  { staticProgram: { condition: condition as JsonValue, effects: [{ op: 'mod-power', amount: 2, recipients: 'self' }, { op: 'grant-keyword', keyword: 'charge', recipients: 'self' }] } }]),
  ['a minion that bears it', row('x', 'artifact', [{ kind: 'static', condition: { cond: 'exists', of: t('bearer', 'minion') },
    effects: [{ op: 'grantKw', kw: 'movement', n: 2, recipients: t('bearer') }] }]),
  { staticProgram: { condition: 'bearer-is-minion', effects: [{ op: 'mod-movement', amount: 2, recipients: 'bearer' }] } }],
  ['a hold from below', row('x', 'minion', [{ kind: 'static', condition: { cond: 'exists', of: [{ term: 'region', r: 'underground' }, ...t('self')] },
    effects: [{ op: 'disable', recipients: t('atop', 'minion') }] }]),
  { staticProgram: { effects: [{ op: 'suppress', how: 'disabled', recipients: { area: 'above-source', kind: 'minion' } }] } }],
  ['help from a caster', row('x', 'minion', [{ kind: 'static', condition: { cond: 'exists', of: [...t('adjacent', 'ally'), { term: 'kw', kw: 'spellcaster' }], not: true }, effects: [{ op: 'disable' }] }]),
    { disabledUnlessAdjacentAlliedSpellcaster: true }],
  ['deaths nearby', row('x', 'artifact', [{ ...when('dies', t('minion', 'nearby')), effects: [{ op: 'heal', n: 2 }, { op: 'loseLife', n: 1, recipients: t('opponent') }] }]),
    { whenProgram: { when: { 'minion-dies-nearby': {} }, program: { effects: [{ op: 'heal', who: 'controller', amount: 2 }, { op: 'lose-life', who: 'opponent', amount: 1 }] } } }],
  ['a sore minion', row('x', 'minion', [{ ...when('damaged', t('self')), effects: [{ op: 'draw', deck: 'atlas' }] }]),
    { whenProgram: { when: { 'source-damaged': {} }, program: { effects: [{ op: 'draw', count: 1, zone: 'atlas' }] } } }],
  ['a jealous minion', row('x', 'minion', [{ ...when('draws', t('opponent')), condition: { cond: 'compare', op: 'gt',
    a: { quantity: 'count', of: [{ term: 'ownedBy', who: t('opponent') }, zone('hand')] }, b: { quantity: 'count', of: [...t('mine'), zone('hand')] } }, effects: [{ op: 'heal', n: 1 }] }]),
  { whenProgram: { when: { 'player-draws': { opponent: true } }, program: { effects: [{ op: 'if', condition: { 'opponent-holds-more-cards': true }, then: 1 }, { op: 'heal', who: 'controller', amount: 1 }] } } }],
  ['a kind book', row('x', 'artifact', [{ kind: 'triggered', trigger: [{ event: 'casts', who: t('bearer'), what: [{ term: 'magic' }, { term: 'choosesOnly', of: t('ally', 'minion') }] }],
    effects: [{ op: 'grantKw', kw: 'ward', recipients: t('evTarget') }] }]),
  { whenProgram: { when: { 'bearer-casts-magic-on-ally': {} }, program: { effects: [{ op: 'give-ward', recipients: 'chosen' }] } } }],
  ['a laden start', row('x', 'minion', [{ ...when('startTurn', you), condition: { cond: 'exists', of: [{ term: 'carrying', what: t('artifact') }, ...t('self')] }, effects: [{ op: 'draw' }] }]),
    { atStartOfControllerTurnProgram: { effects: [{ op: 'if', condition: { 'source-carries-artifact': true }, then: 1 }, { op: 'draw-card' }] } }],
  ['a spring for the poor', row('x', 'site', [{ ...when('genesis'), condition: { cond: 'compare', op: 'lt', a: { quantity: 'count', of: t('ally', 'site') }, b: { quantity: 'count', of: t('enemy', 'site') } },
    effects: [{ op: 'draw', n: 2, deck: 'atlas' }] }]),
  { genesisProgram: { effects: [{ op: 'if', condition: { 'fewer-sites-than-opponent': true }, then: 1 }, { op: 'draw', count: 2, zone: 'atlas' }] } }],
  ['a gale', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'push', dir: 'cardinal', recipients: [{ term: 'atop', of: t('site') }, { term: 'object' }] }] }]),
    { effectProgram: { effects: [{ op: 'choose-direction' }, { op: 'special', what: 'push-all' }] } }],
  ['a call home', row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'teleport', to: t('caster'), recipients: [{ term: 'upTo', n: 99 }, ...t('ally', 'minion')] }] }]),
    { effectProgram: { effects: [
      { op: 'choose-unit', kind: 'minion', relation: 'anywhere', alliedOnly: true, optional: true, only: 'elsewhere' }, { op: 'special', what: 'recall-chosen' }] } }],
  ['a landslide', row('x', 'site', [{ ...when('genesis'), effects: [{ op: 'push', dir: 'sideways', recipients: [{ term: 'at', of: t('column', 'site', 'land') }, { term: 'unit' }] }] }]),
    { genesisProgram: { effects: [{ op: 'choose-direction', sideways: true }, { op: 'special', what: 'slide-column' }] } }],
  ...([
    ['a site that wanders', 'site', { op: 'swap', with: [one, { term: 'occupied', not: true }, ...t('backRow', 'site')] },
      [{ op: 'choose-site', area: 'empty-in-own-back-row' }, { op: 'swap-sites', site: 'chosen' }]],
    ['two sites that trade places', 'minion', { op: 'swap', recipients: [{ term: 'n', n: 2 }, { term: 'occupied', not: true }, ...t('nearby', 'site')] }, [
      { op: 'choose-site', area: 'empty-near-source' }, { op: 'special', what: 'hold-site' },
      { op: 'choose-site', area: 'empty-near-source' }, { op: 'special', what: 'swap-held-site' }]],
    ['a throw of a weaker ally', 'minion', { op: 'move', by: 'flying', to: t('nearby'), recipients: [one, { term: 'power', op: 'lt', n: { quantity: 'power' } }, ...t('ally', 'here', 'unit')] }, [
      { op: 'choose-unit', relation: 'here', alliedOnly: true, excludeSource: true, only: 'weaker-than-source' },
      { op: 'choose-site', area: 'near-source' }, { op: 'throw', recipients: 'chosen', site: 'chosen' }]],
    ['a flight to the hurt', 'minion', { op: 'move', by: 'flying', to: t('minion', 'wounded') }, [
      { op: 'choose-unit', kind: 'minion', relation: 'anywhere', only: 'wounded' }, { op: 'step', recipients: 'source', within: 'fly-to-target', layer: 'any' }]],
  ] as const).map(([name, type, effect, effects]): [string, Row, Json] => [name, row('x', type, [
    { kind: 'activated', limit: { limit: 'oncePerTurn' }, condition: { cond: 'turnOf', who: you }, effects: [effect] }]),
  { activatedProgram: { limit: 'once-per-turn', program: { effects } } }]),
  ['a digger at dusk', row('x', 'minion', [{ ...when('endTurn', you), effects: [{ control: 'may', effects: [{ op: 'burrow' }] }] }]),
    { atEndOfControllerTurnProgram: { effects: [{ op: 'may', then: 1 }, { op: 'special', what: 'burrow-source' }] } }],
  ['a stampede', row('x', 'minion', [{ kind: 'activated', cost: [{ cost: 'tap' }], effects: [{ op: 'move', n: 2, dir: 'cardinal', atEach: [{ op: 'strike', recipients: t('untapped', 'here', 'unit') }] }] }]),
    { activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'choose-direction' }, ...[1, 2].flatMap(() => [
      { op: 'special', what: 'advance' }, { op: 'strike', striker: 'source', recipients: { query: { area: 'source', excludeSource: true, untapped: true } } }])] } } }],
  ['a roll forward', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'move', n: 2, dir: 'forward', atEach: [{ op: 'strike', recipients: [one, ...t('other', 'here', 'unit')] }] }] }]),
    { genesisProgram: { effects: [{ op: 'special', what: 'face-forward' }, ...[1, 2].flatMap(() => [
      { op: 'special', what: 'advance' }, { op: 'choose-unit', relation: 'here', excludeSource: true }, { op: 'strike', striker: 'source', recipients: 'chosen' }])] } }],
  ['a spell for a spell', row('x', 'minion', [{ ...when('genesis'), effects: [{ op: 'discard', recipients: [one, ...t('mine', 'spell'), zone('hand')] }, { op: 'draw', deck: 'spellbook' }] }]),
    { genesisProgram: { effects: [{ op: 'choose-card', from: 'hand', cards: { kind: 'spell' } }, { op: 'move-card', to: 'cemetery' }, { op: 'draw', zone: 'spellbook', count: 1 }] } }],
  ['a banner', row('x', 'artifact', [{ kind: 'static', effects: [{ op: 'modPower', n: 1, recipients: t('ally', 'nearby', 'unit') }] }]),
    { staticProgram: { effects: [{ op: 'mod-power', amount: 1, recipients: { area: 'source', relation: 'nearby', controller: 'allied' } }] } }],
];

/** Every copy of a value with one unknown field added to one of its objects. */
function* spoiled(value: JsonValue): Generator<JsonValue> {
  if (typeof value !== 'object' || value === null) return;
  if (Array.isArray(value)) {
    for (const [index, item] of value.entries()) for (const next of spoiled(item as JsonValue)) yield value.with(index, next) as JsonValue;
    return;
  }
  yield { ...value, unheardOf: true };
  for (const [key, item] of Object.entries(value)) for (const next of spoiled(item)) yield { ...value, [key]: next };
}

void describe('converting checked translations to engine data', () => {
  let client: RustSessionClient;
  before(async () => { client = await RustSessionClient.start(); });
  after(async () => { await client.close(); });

  for (const [card, said] of [...good, ...older, ...single]) {
    // Every site says its rarity, which no case here is about.
    const facts = said.cardType === 'site' && card.stats.rarity !== undefined ? { ...said, rarity: String(card.stats.rarity).toLowerCase() } : said;
    void it(`converts ${card.name}, and the engine takes it`, async () => {
      assert.deepEqual(convertCard(card), { card: card.name, facts, status: 'converted' });
      assert.deepEqual(await convertCards(client, [card], {}), { cards: [{ cardId: card.cardId, facts, name: card.name }], refused: [] });
    });
    void it(`refuses ${card.name} with an unknown detail anywhere`, () => {
      for (const part of ['abilities', 'keywords'] as const) {
        for (const next of spoiled(card[part])) {
          assert.equal(convertCard({ ...card, [part]: next }).status, 'refused', JSON.stringify(next));
        }
      }
    });
  }
  for (const [what, card, facts] of [...added, ...marks]) {
    void it(`converts ${what}, adding just that, and refuses it with an unknown detail anywhere`, async () => {
      const plain = convertCard({ ...card, abilities: [], keywords: [] });
      assert.ok(plain.status === 'converted');
      assert.deepEqual(convertCard(card), { ...plain, facts: { ...plain.facts, ...facts } });
      assert.deepEqual((await convertCards(client, [card], {})).refused, []);
      for (const part of ['abilities', 'keywords'] as const) {
        for (const next of spoiled(card[part])) assert.equal(convertCard({ ...card, [part]: next }).status, 'refused', JSON.stringify(next));
      }
    });
  }
  const called = { consecratedground: 'card:holy', desecratedground: 'card:foul', footsoldier: 'card:foot', lance: 'card:lance' };
  const tokens: Readonly<Record<string, Json>> = {
    'card:foot': { attack: 1, cardType: 'minion', defense: 1, elements: [], manaCost: null, subtypes: ['Mortal'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true },
    'card:lance': {
      bearerPowerBonus: 1, cardType: 'artifact', elements: [], manaCost: null, rarity: 'ordinary', subtypes: ['Weapon'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 }, token: true,
    },
  };
  for (const [index, { abilities, facts, type }] of RARE_SHAPES.entries()) {
    const blank = row(`rare ${index}`, type, abilities);
    const card = type === 'avatar' ? blank : { ...blank, stats: { ...blank.stats, rarity: 'Elite' } };
    const added = typeof facts === 'function' ? facts((name) => called[name as keyof typeof called]) : facts;
    void it(`gives the engine's one form of rare ${type} ${index}: ${JSON.stringify(added).slice(0, 90)}`, async () => {
      const plain = convertCard({ ...card, abilities: [] });
      assert.ok(plain.status === 'converted');
      const whole = { card: card.name, facts: { ...plain.facts, ...added }, status: 'converted' };
      assert.deepEqual(convertCard(card, {}, undefined, called), whole);
      assert.deepEqual(convertCard({ ...card, abilities: abilities.toReversed() }, {}, undefined, called), whole);
      assert.deepEqual((await convertCards(client, [card], {}, undefined, undefined, { facts: tokens, ids: called })).refused, []);
      for (const next of spoiled(abilities)) {
        assert.equal(convertCard({ ...card, abilities: next as readonly JsonValue[] }, {}, undefined, called).status, 'refused', JSON.stringify(next));
      }
    });
  }
  void it('needs a row that states the printed mark before a site may ask for it', async () => {
    const den = row('old den', 'site', [{ ...when('genesis'), effects: [
      { op: 'cast', free: false, to: [{ term: 'here' }], recipients: [
        { term: 'marked' }, { term: 'zone', z: 'collection' }, { term: 'mine' }, { term: 'n', n: 1 }, { term: 'sub', type: 'beast' }] },
      { op: 'disable', recipients: it1, duration: nap }] }]);
    const plain = row('elder', 'minion', [], { cardId: 'card:elder' });
    const stats = { ...plain.stats, marked: true };
    const alone = await convertCards(client, [den, plain], {});
    assert.deepEqual(alone.refused.map(({ name, reasons }) => [name, reasons]), [['old den', ['no row says which cards carry the printed mark']]]);
    const both = await convertCards(client, [den, { ...plain, stats }], {});
    assert.deepEqual(both.refused, []);
    assert.deepEqual(both.cards[0]!.facts.genesisProgram, { effects: [{ op: 'cast-marked-from-collection', subtype: 'Beast' }] });
    assert.equal(both.cards[1]!.facts.collectionMark, true);
  });
  void it('makes a token only when a row says what the token is', async () => {
    const plain = row('bones', 'minion', [], { cardId: 'card:bones' });
    const beside = [{ term: 'adjacent' }, { term: 'site' }];
    const token = (at: JsonValue): Json => ({ op: 'token', name: 'bones', at });
    const maker = row('maker', 'minion', [
      { ...when('genesis'), effects: [{ control: 'foreach', of: beside, effects: [token(it1)] }] },
      { ...when('deathrite'), effects: [token([{ term: 'here' }])] },
    ]);
    const around = row('around', 'minion', [
      { ...when('genesis'), effects: [{ control: 'foreach', of: [{ term: 'here', not: true }, ...beside], effects: [token(it1)] }] },
      { ...when('deathrite'), effects: [{ ...token([{ term: 'here' }]), recipients: [{ term: 'opponent' }] }] },
    ]);
    const { cards: [bones] } = await convertCards(client, [plain], {});
    const named = { ids: { bones: 'card:bones' }, facts: { 'card:bones': { ...bones!.facts, token: true } } };
    const { cards, refused } = await convertCards(client, [maker], {}, undefined, undefined, named);
    assert.deepEqual(refused, []);
    assert.deepEqual(cards[0]!.facts.genesisProgram, { effects: [{ op: 'summon-token', token: 'card:bones', count: 1, destination: 'each-adjacent-to-source' }] });
    assert.deepEqual(cards[0]!.facts.deathriteProgram, { effects: [{ op: 'summon-token', token: 'card:bones', count: 1, destination: 'source' }] });
    const other = await convertCards(client, [around], {}, undefined, undefined, named);
    assert.deepEqual(other.refused, []);
    assert.deepEqual(other.cards[0]!.facts.genesisProgram, { effects: [{ op: 'summon-token', token: 'card:bones', count: 1, destination: 'each-bordering-source' }] });
    assert.deepEqual(other.cards[0]!.facts.deathriteProgram, { effects: [
      { op: 'summon-token', token: 'card:bones', count: 1, destination: 'source', controller: 'opponent' }] });
    assert.match((await convertCards(client, [maker], {})).refused[0]!.reasons[0]!, /bones/u);
    const notToken = await convertCards(client, [maker, plain], {});
    assert.match(notToken.refused[0]!.reasons[0]!, /must reference a token/u);
    const grave = convertCard(row('grave', 'site', [{ ...when('drowns', t('enemy', 'nearby')), effects: [
      { op: 'token', name: 'bones', at: [{ term: 'atop', of: t('evSite') }] }] }]), {}, undefined, { bones: 'card:bones' });
    assert.ok(grave.status === 'converted');
    assert.deepEqual(grave.facts.whenProgram, { when: { 'minion-dies-nearby': { drowned: true, enemy: true } },
      program: { effects: [{ op: 'summon-token', token: 'card:bones', count: 1, destination: 'chosen-location' }] } });
    for (const next of spoiled(maker.abilities)) {
      assert.equal(convertCard({ ...maker, abilities: next as readonly JsonValue[] }, {}, undefined, { bones: 'card:bones' }).status, 'refused', JSON.stringify(next));
    }
  });
  void it('gives a site its minion form beside it', async () => {
    const nest = row('nest', 'site', [hatch()], { stats: NEST });
    const id = `${nest.cardId}:form`;
    const { cards, refused } = await convertCards(client, [nest], {});
    assert.deepEqual(refused, []);
    assert.deepEqual(cards, [{ cardId: nest.cardId, name: 'nest',
      facts: { cardType: 'site', elements: ['water'], rarity: 'exceptional', subtypes: [], activatedProgram: { cost: [], requires: { affinity: 'water', atLeast: 6 },
        program: { effects: [{ op: 'transform-self', form: id }, { op: 'place-rubble', at: 'source', flooded: true }] } } },
      forms: { [id]: { attack: 5, cardType: 'minion', defense: 5, elements: ['water'], form: true, manaCost: null, provides: 'water',
        subtypes: ['Monster'], thresholds: { air: 0, earth: 0, fire: 0, water: 0 } } } }]);
    for (const next of spoiled(nest.abilities)) {
      assert.equal(convertCard({ ...nest, abilities: next as readonly JsonValue[] }, {}, undefined, { nest: nest.cardId }).status, 'refused', JSON.stringify(next));
    }
  });
  void it('gives a site a Demon form over dry Rubble', async () => {
    const pit = row('pit', 'site', [{ kind: 'activated', condition: { cond: 'threshold', e: 'fire', n: 6 }, effects: [
      { op: 'becomeMinion', power: 5, type: 'demon' }, { op: 'token', name: 'rubble', at: t('here') }] }],
    { stats: { ...NEST, elements: ['Fire'], threshold: { fire: 1 } } });
    const { cards, refused } = await convertCards(client, [pit], {});
    assert.deepEqual(refused, []);
    const id = `${pit.cardId}:form`;
    assert.deepEqual((cards[0]!.facts.activatedProgram as Json).program, { effects: [{ op: 'transform-self', form: id }, { op: 'place-rubble', at: 'source' }] });
    assert.deepEqual(cards[0]!.forms![id]!.subtypes, ['Demon']);
    for (const next of spoiled(pit.abilities)) {
      assert.equal(convertCard({ ...pit, abilities: next as readonly JsonValue[] }, {}, undefined, { pit: pit.cardId }).status, 'refused', JSON.stringify(next));
    }
  });
  void it('finds a card that is called by name, and refuses one that has no row', async () => {
    const called = kept({ term: 'name', name: 'inventedhound' });
    const pit = row('pit', 'site', [{ ...when('genesis'), condition: { cond: 'threshold', e: 'water', n: 3 }, effects: [
      { control: 'may', effects: [{ op: 'cast', free: false, to: [{ term: 'here' }], recipients: called }] }] }]);
    const maw = (n: number): Row => snare([{ op: 'deploy', to: [{ term: 'here' }], recipients: called }, { op: 'push', n: 99, dir: 'cardinal', recipients: it1 },
      { op: 'damage', n, by: it1, recipients: [{ term: 'unit' }, { term: 'path', of: it1 }] }]);
    const hound = row('Invented Hound', 'minion', []);
    const { cards, refused } = await convertCards(client, [pit, maw(4), hound], {});
    assert.deepEqual(refused, []);
    assert.deepEqual(cards.slice(0, 2).map(({ facts }) => facts), [
      { cardType: 'site', elements: ['water'], rarity: 'exceptional', subtypes: [], genesisProgram: { effects: [
        { op: 'cast-from-collection', card: hound.cardId, requires: { affinity: 'water', atLeast: 3 } }] } },
      { ...sprung({ effects: [{ op: 'choose-direction' }, { op: 'roll-from-collection', card: hound.cardId }] }), rarity: 'ordinary' },
    ]);
    for (const card of [pit, maw(4)]) {
      const result = convertCard(card);
      assert.ok(result.status === 'refused');
      assert.match(result.reasons.join(), /has no row/u);
    }
    assert.equal((await convertCards(client, [maw(3), hound], {})).refused.length, 1);
    await assert.rejects(convertCards(client, [hound, hound], {}), /same card/u);
  });
  for (const [what, card, reason] of bad) {
    void it(`refuses ${what}`, () => {
      const result = convertCard(card);
      assert.ok(result.status === 'refused');
      assert.match(result.reasons.join('\n'), reason);
    });
  }

  void it('reads past where a blank defense was found, and nothing else beside the numbers', () => {
    const plain = row('x', 'minion', []);
    const noted = (key: string): Row => ({ ...plain, stats: { ...plain.stats, [key]: 'printed card' } });
    assert.deepEqual(convertCard(noted('defenseFrom')), convertCard(plain));
    assert.equal(convertCard(noted('speed')).status, 'refused');
  });

  void it('names every missing part, not only the first', () => {
    const result = convertCard(row('x', 'magic', [
      { kind: 'spell', effects: [{ op: 'sing' }, { op: 'dance' }] }], { keywords: [{ keyword: 'sparkling' }] }));
    assert.ok(result.status === 'refused');
    assert.match(result.reasons.join('\n'), /sparkling[^]*"sing"[^]*"dance"/u);
  });

  void it('refuses what the engine will not load', async () => {
    const card = row('double', 'minion', [{ ...when('deathrite'), effects: [
      damage(1, [{ term: 'here' }, { term: 'unit' }]), damage(1, [{ term: 'here' }, { term: 'unit' }])] }]);
    assert.equal(convertCard(card).status, 'converted');
    const { cards, refused } = await convertCards(client, [card], {});
    assert.deepEqual(cards, []);
    assert.equal(refused[0]!.cardId, card.cardId);
    assert.match(refused[0]!.reasons[0]!, /engine refuses/u);
  });

  void it('refuses a site program the engine has not settled', async () => {
    const { refused } = await convertCards(client, [row('x', 'site', [{ ...when('genesis'), effects: [{ op: 'draw' }] }])], {});
    assert.match(refused[0]!.reasons[0]!, /engine refuses/u);
  });

  const at = (term: string): Json => ({ term: 'at', of: [{ term }] });
  const each = (of: JsonValue, n: number): Json => ({ control: 'foreach', of, effects: [damage(n, [at('it'), { term: 'unit' }])] });
  const beside = (term: string): Json[] => [{ ...at(term), not: true }, { term: 'adjacent', of: [{ term }] }, { term: 'location' }];
  const corners = (term: string): Json[] => [{ term: 'adjacent', of: [{ term }], not: true }, { term: 'nearby', of: [{ term }] }, { term: 'location' }];
  const far = [[{ term: 'within', n: 2, of: [{ term: 'caster' }] }, { term: 'location' }]];
  const NOTE = ['invented note'];
  const read = readNotes({ x: { means: 'squares-at-once', notesSha256: createHash('sha256').update(JSON.stringify(NOTE)).digest('hex') } });
  const grid = async (ability: Json, extra: Partial<Row> = {}): Promise<Json> => {
    const { cards, refused } = await convertCards(client, [row('x', 'magic', [ability], { notes: NOTE, ...extra })], {}, read);
    assert.deepEqual(refused, []);
    return cards[0]!.facts.effectProgram as Json;
  };

  void it('turns damage around a target or a hit into one grid', async () => {
    assert.deepEqual(await grid({ kind: 'spell', target: far, effects: [each(corners('target'), 7)] }), {
      effects: [{ op: 'damage-grid', anchor: 'target', squares: [
        { amount: 7, forward: -1, side: -1 }, { amount: 7, forward: -1, side: 1 },
        { amount: 7, forward: 1, side: -1 }, { amount: 7, forward: 1, side: 1 },
      ] }],
      selection: { kind: 'location', relation: { measured: 2 } },
    });
    assert.deepEqual(await grid({ kind: 'spell', effects: [{ op: 'projectile', hit: [each(beside('projectile'), 6)] }] }), {
      effects: [{ op: 'choose-direction' }, { op: 'projectile' }, { op: 'damage-grid', anchor: 'impact', squares: [
        { amount: 6, forward: -1, side: 0 }, { amount: 6, forward: 0, side: -1 },
        { amount: 6, forward: 0, side: 1 }, { amount: 6, forward: 1, side: 0 },
      ] }],
    });
  });

  const ref = (label: string): Json[] => [{ term: 'ref', label }];
  const anywhere = { anyOf: [{ term: 'site' }, { term: 'void' }] };
  /** One square ahead, and the three squares across the one after it. */
  const mode = (dir: string, across: string): Json[] => [
    { op: 'select', as: 'one', recipients: [anywhere, { term: 'inDirection', dir, of: ref('start') }, { term: 'adjacent', of: ref('start') }] },
    { op: 'select', as: 'two', recipients: [anywhere, { term: 'inDirection', dir, of: ref('one') }, { term: 'adjacent', of: ref('one') }] },
    { op: 'select', as: 'wide', recipients: [anywhere, { term: 'same', prop: across, as: ref('two') }, { term: 'nearby', of: ref('two') }] },
  ];
  const loop = (label: string, n: number): Json => ({ control: 'foreach', of: ref(label), effects: [damage(n, [{ term: 'at', of: [
    { term: 'same', prop: 'region', as: ref('start') }, { term: 'same', prop: 'column', as: it1 }, { term: 'same', prop: 'row', as: it1 }, { term: 'location' },
  ] }, { term: 'unit' }])] });
  const ahead = (modes: readonly JsonValue[]): Json => ({ kind: 'spell', effects: [
    { op: 'select', as: 'start', recipients: [{ term: 'n', n: 1 }, at('caster'), { term: 'location' }] },
    { control: 'choose', n: 1, modes }, loop('wide', 9),
  ] });
  const turned = [mode('east', 'column'), mode('north', 'row'), mode('south', 'row'), mode('west', 'column')];

  void it('turns damage ahead of the caster into one grid', async () => {
    assert.deepEqual(await grid(ahead(turned)), { effects: [{ op: 'choose-direction' }, { op: 'damage-grid', anchor: 'shot-origin', squares: [
      { amount: 9, forward: 2, side: -1 }, { amount: 9, forward: 2, side: 0 }, { amount: 9, forward: 2, side: 1 },
    ] }] });
  });

  void it('brings in one of each named card', () => {
    const feast = (...names: string[]) => row('x', 'magic', [{ kind: 'spell', effects: [{ op: 'deploy', to: [one, ...t('ally', 'site')], recipients: [
      { anyOf: names.map((name) => ({ term: 'name', name })) }, ...t('oneOfEachName', 'mine'), zone('collection'),
    ] }] }]);
    const result = convertCard(feast('first', 'second'), {}, undefined, { first: 'a', second: 'b' });
    assert.ok(result.status === 'converted');
    const bring = (card: string): Json[] => [{ op: 'choose-card', from: 'collection', cards: { kind: 'minion', card } }, { op: 'bring-in-card', at: 'chosen-site' }];
    assert.deepEqual(result.facts.effectProgram, { effects: [{ op: 'choose-site', area: 'allied' }, ...bring('a'), ...bring('b')] });
    assert.equal(convertCard(feast('first', 'first'), {}, undefined, { first: 'a' }).status, 'refused');
  });

  void it('takes a note as read only while it says the same', async () => {
    const card = row('x', 'minion', [], { notes: NOTE });
    const said = (note: readonly string[]) => readNotes({ x: { means: 'nothing-more', notesSha256: createHash('sha256').update(JSON.stringify(note)).digest('hex') } });
    assert.equal((await convertCards(client, [card], {}, said(NOTE))).cards.length, 1);
    assert.equal((await convertCards(client, [card], {}, said(['another']))).cards.length, 0);
    assert.throws(() => readNotes({ x: { means: 'whatever', notesSha256: '' } }), /unknown meaning/u);
  });

  void it('refuses a pattern that differs between directions, or that no note says lands at once', () => {
    const refusal = (ability: Json, note?: 'squares-at-once'): string => {
      const result = convertCard(row('x', 'magic', [ability]), {}, note);
      assert.ok(result.status === 'refused');
      return result.reasons.join('\n');
    };
    assert.match(refusal(ahead(turned)), /at once/u);
    refusal(ahead([mode('east', 'row'), ...turned.slice(1)]), 'squares-at-once');
    refusal(ahead(turned.slice(1)), 'squares-at-once');
    refusal({ kind: 'spell', target: far, effects: [each(corners('target'), 7), each(corners('target'), 2)] }, 'squares-at-once');
    for (const next of spoiled(ahead(turned))) refusal(next as Json, 'squares-at-once');
    assert.equal(read(row('x', 'magic', [], { notes: ['another note'] })), undefined);
    assert.match(refusal({ kind: 'spell', effects: [{ op: 'draw' }] }, 'squares-at-once'), /does not have/u);
  });

  void it('holds a card whose agreed shape has open points, even if its row converts', async () => {
    const held = heldCards({ shapes: { a: { card: 'plain', open: ['?'] }, b: { card: 'volley', open: [] } } });
    const { cards, refused } = await convertCards(client, [good[0]![0], good[1]![0]], {}, undefined, held);
    assert.deepEqual([cards.map(({ name }) => name), refused.map(({ name }) => name)], [['volley'], ['plain']]);
    assert.match(refused[0]!.reasons[0]!, /on hold/u);
  });

  void it('uses only extensions with nothing left open', () => {
    const shape = { activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'draw-card' }] } } };
    const extensions = settledExtensions({ shapes: { done: { open: [], shape }, later: { open: ['?'], shape } } });
    assert.deepEqual(extensions, { done: shape });
    const card = row('x', 'avatar', [{ kind: 'extension', shape: 'done', file: 'f' }], { provenance: { unsettledClauses: ['decided since'] } });
    const result = convertCard(card, extensions);
    assert.ok(result.status === 'converted');
    assert.deepEqual(result.facts.activatedProgram, shape.activatedProgram);
  });

  void it('adds the direction that a supplied shot leaves unsaid', async () => {
    const shape = (effects: readonly Json[]): Json => ({ activatedProgram: { cost: [{ cost: 'tap' }], program: { effects } } });
    const shoot = { op: 'projectile', amount: 1, element: 'air' };
    const card = row('x', 'avatar', [{ kind: 'extension', shape: 'aim', file: 'f' }]);
    const { cards } = await convertCards(client, [card], { aim: shape([{ op: 'draw-card' }, shoot]) });
    assert.deepEqual(cards[0]?.facts.activatedProgram,
      shape([{ op: 'draw-card' }, { op: 'choose-direction' }, shoot]).activatedProgram);
  });
});
