import type { JsonValue } from '../../authority/canonical-json.ts';

type Json = Readonly<Record<string, JsonValue>>;
/** Abilities that only a card or two have, and the engine's one form of each. */
export type RareShape = Readonly<{
  type: string;
  abilities: readonly JsonValue[];
  /** `id` finds the card a name stands for. */
  facts: Json | ((id: (name: string) => string) => Json);
}>;

const t = (...names: readonly string[]): Json[] => names.map((term) => ({ term }));
const one = { term: 'n', n: 1 };
const sub = (type: string): Json => ({ term: 'sub', type });
const zone = (z: string): Json => ({ term: 'zone', z });
const rarity = (r: string): Json => ({ term: 'rarity', r });
const region = (r: string): Json => ({ term: 'region', r });
const at = (...of: readonly Json[]): Json => ({ term: 'at', of });
const YOU = t('you');
const HERE = t('here', 'site');

const always = (...effects: readonly Json[]): Json => ({ kind: 'static', effects });
const cantBe = (act: string, rest: Json): Json => always({ op: 'cantBe', act, ...rest });
const cant = (act: string, rest: Json): Json => always({ op: 'cant', act, ...rest });
const when = (event: string, ...effects: readonly Json[]): Json => ({ kind: 'triggered', trigger: [{ event }], effects });
const turnEnd = (...effects: readonly Json[]): Json => ({ kind: 'triggered', trigger: [{ event: 'endTurn', who: YOU }], effects });
const spell = (...effects: readonly Json[]): Json => ({ kind: 'spell', effects });
const may = (...effects: readonly Json[]): Json => ({ control: 'may', effects });
const either = (...modes: readonly (readonly Json[])[]): Json => ({ control: 'choose', n: 1, modes });
const count = (...of: readonly Json[]): Json => ({ quantity: 'count', of });

const special = (what: string): Json => ({ op: 'special', what });
const rule = (what: string): Json => ({ staticProgram: { effects: [special(what)] } });
const genesis = (...effects: readonly Json[]): Json => ({ genesisProgram: { effects } });
const magic = (...effects: readonly Json[]): Json => ({ effectProgram: { effects } });
const atTurnEnd = (...effects: readonly Json[]): Json => ({ atEndOfControllerTurnProgram: { effects } });
/** Skips this many steps when its controller doesn't want them. */
const offer = (then: number): Json => ({ op: 'may', then });
const pick = (from: string, cards: Json, extra: Json = {}): Json => ({ op: 'choose-card', from, cards, ...extra });
const send = (to: string): Json => ({ op: 'move-card', to });
const OPTIONAL = { optional: true };

/** Three cards, all from the cemetery the first one was in. */
const fromOneCemetery = (extra: Json): Json[] =>
  ['any-cemetery', 'same-cemetery', 'same-cemetery'].flatMap((from) => [pick(from, {}, extra), send('banished')]);
/** An ally does something to its site, which may then become another one. */
const remade = (ally: Json, deed: Json, ground: string) => (id: (name: string) => string): Json => magic(
  { op: 'choose-unit', relation: 'anywhere', alliedOnly: true, ...ally }, deed,
  pick('collection', { kind: 'site', card: id(ground) }, OPTIONAL), special('transform-chosen-site'),
);
const becomes = (name: string): Json => may({
  op: 'transform', into: [{ term: 'name', name }, { term: 'mine' }, zone('collection')], recipients: [at({ term: 'it' }), { term: 'site' }],
});

const RULES: readonly RareShape[] = [
  { type: 'minion', facts: rule('fix-own-site'), abilities: ['destroyed', 'modified', 'moved'].map((act) => cantBe(act, { recipients: HERE })) },
  { type: 'minion', facts: rule('spare-near-sites'), abilities: [cantBe('destroyed', { by: t('opponent'), recipients: t('nearby', 'site') })] },
  { type: 'minion', facts: rule('stop-enemy-projectiles'), abilities: [cantBe('entered', { by: t('enemy', 'projectile'), recipients: t('here') })] },
  { type: 'minion', facts: rule('bar-allies'), abilities: [cant('enter', { at: HERE, recipients: t('ally', 'unit') })] },
  { type: 'minion', facts: rule('keep-near-allies-dry'), abilities: [cantBe('forciblySubmerged', { recipients: t('ally', 'nearby', 'unit') })] },
  { type: 'minion', facts: rule('hold-near-allies'), abilities: [
    cantBe('forciblyMoved', { by: [{ anyOf: t('card', 'spell') }, { term: 'enemy' }], recipients: t('ally', 'nearby', 'unit') }),
  ] },
  { type: 'minion', facts: rule('unchangeable'), abilities: [cantBe('modified', { except: [{ term: 'kw', kw: 'ward' }] })] },
  { type: 'minion', facts: rule('cast-all-but-fire'), abilities: [cant('cast', { what: [{ term: 'element', e: 'fire' }, { term: 'spell' }] })] },
  { type: 'site', facts: rule('undefended-first-attack'), abilities: [
    cantBe('defended', { recipients: [{ term: 'attack', from: HERE }, { term: 'firstEachTurn' }] }),
  ] },
  { type: 'site', facts: rule('stop-projectiles'), abilities: [
    cantBe('entered', { by: t('projectile'), from: [{ term: 'here', not: true }], recipients: HERE }),
  ] },
  { type: 'site', facts: rule('bar-summons-ahead'), abilities: [
    [{ term: 'inDirection', dir: 'forward' }, { term: 'adjacent' }, { term: 'site' }], t('here'),
  ].map((place) => cant('summon', { what: t('minion'), at: place, recipients: t('player') })) },
  { type: 'site', facts: rule('kill-below-near'), abilities: [always({ op: 'destroy', recipients: [
    { anyOf: [region('underground'), region('underwater')] }, at(...t('nearby', 'site')), { term: 'minion' },
  ] })] },
  { type: 'aura', facts: rule('trap-avatars'), abilities: [
    cantBe('defended', { recipients: t('affected', 'avatar') }), cantBe('healed', { recipients: t('affected', 'avatar') }),
    cant('enter', { at: [{ term: 'affected', not: true }, { term: 'location' }], recipients: t('affected', 'avatar') }),
  ] },
  { type: 'avatar', facts: rule('first-knight-cheaper'), abilities: [always({ op: 'modCost', n: -1, recipients: [
    { anyOf: ['knight', 'sir', 'dame'].map((word) => ({ term: 'word', word })) }, { term: 'castBy', who: YOU }, { term: 'firstEachTurn' },
  ] })] },
];

const LOSSES: readonly RareShape[] = [
  { type: 'minion', facts: genesis(special('destroy-random-artifact')), abilities: [
    when('genesis', { op: 'destroy', recipients: [one, ...t('artifact', 'random')] }),
  ] },
  { type: 'minion', facts: { deathriteProgram: { effects: [special('opponent-discards-random')] } }, abilities: [
    when('deathrite', { op: 'discard', random: true, recipients: t('opponent') }),
  ] },
  { type: 'minion', facts: atTurnEnd(special('near-avatars-discard-random')), abilities: [
    turnEnd({ op: 'discard', random: true, recipients: [{ term: 'controller', of: t('avatar', 'nearby') }] }),
  ] },
  { type: 'minion', facts: genesis(special('steal-random-spell')), abilities: [when('genesis', {
    op: 'steal', random: true, recipients: [one, ...t('spell'), zone('hand'), { term: 'ownedBy', who: t('opponent') }],
    duration: { until: 'while', c: { cond: 'exists', of: t('self') } },
  })] },
  { type: 'minion', facts: genesis(...fromOneCemetery({})), abilities: [when('genesis', {
    op: 'banish', recipients: [{ term: 'n', n: 3 }, { term: 'allSame', prop: 'zone' }, zone('cemetery')],
  })] },
  { type: 'site', facts: genesis(...fromOneCemetery(OPTIONAL)), abilities: [when('genesis', {
    op: 'banish', recipients: [{ term: 'upTo', n: 3 }, { term: 'allSame', prop: 'zone' }, zone('cemetery')],
  })] },
  { type: 'site', abilities: [when('genesis', {
    control: 'foreach', of: t('player'), simultaneous: true,
    effects: [may({ op: 'deploy', to: t('here'), recipients: [one, ...t('mine', 'minion'), zone('cemetery')] })],
  })], facts: genesis(
    pick('own-cemetery', { kind: 'minion' }, { optional: true, byOpponent: true }), special('hold-card'),
    pick('own-cemetery', { kind: 'minion' }, OPTIONAL), special('raise-both'),
  ) },
  { type: 'magic', facts: magic(pick('own-cemetery', { rarity: 'unique' }, OPTIONAL), special('shuffle-in-card'), { op: 'draw-card' }), abilities: [spell(
    ...[['spellbook', 'spell'], ['atlas', 'site']].map(([z, kind]) => ({
      op: 'toZone', z: z!, place: 'shuffled', recipients: [{ term: 'upTo', n: 99 }, rarity('unique'), ...t('mine', kind!), zone('cemetery')],
    })), { op: 'draw' },
  )] },
  { type: 'minion', facts: genesis(pick('own-dead-this-turn', { kind: 'minion' }, OPTIONAL), send('hand')), abilities: [
    when('genesis', may({ op: 'toZone', z: 'hand', recipients: [one, ...t('diedThisTurn', 'mine', 'minion'), zone('cemetery')] })),
  ] },
  { type: 'magic', facts: magic(special('destroy-everything')), abilities: [spell({ op: 'destroy', recipients: [{ anyOf: t('object', 'site') }] })] },
  { type: 'magic', facts: magic(special('destroy-noble')), abilities: [
    spell({ op: 'destroy', recipients: [{ anyOf: [rarity('unique'), rarity('elite')] }, { anyOf: t('object', 'site') }] }),
  ] },
  { type: 'magic', abilities: [spell(
    { op: 'destroy', recipients: [at({ term: 'site' }), { anyOf: [region('underground'), region('underwater')] }, { term: 'object' }] },
    { op: 'damage', n: 2, recipients: [region('surface'), { term: 'minion' }] },
  )], facts: magic(
    special('destroy-below'), { op: 'damage', amount: 2, recipients: { query: { area: { realm: { region: 'surface' } }, kind: 'minion' } } },
  ) },
  { type: 'site', facts: genesis(offer(1), special('destroy-arms-near')), abilities: [
    when('genesis', may({ op: 'destroy', recipients: [{ anyOf: [sub('armor'), sub('weapon')] }, { term: 'nearby' }] })),
  ] },
  { type: 'minion', facts: atTurnEnd({ op: 'choose-site', area: 'adjacent-without-avatar' }, offer(1), special('banish-site')), abilities: [
    turnEnd(may({ op: 'banish', recipients: [{ term: 'occupied', by: t('avatar'), not: true }, one, ...t('adjacent', 'site')] })),
  ] },
];

const provides = (v: string): Json[] => [{ op: 'provide', r: 'threshold', v, duration: { until: 'permanent' } }];
const gives = (element: string): Json => ({ op: 'provide-affinity', elements: [element] });
const TAKEN = [pick('looked', { kind: 'minion', evil: true }, OPTIONAL), special('take-looked')];
const evilOf = (side: Json, owner: Json): Json => ({
  quantity: 'add', a: count(side, { term: 'minion' }, sub('evil')), b: count(owner, { term: 'minion' }, sub('evil'), zone('cemetery')),
});

const CHOICES: readonly RareShape[] = [
  { type: 'minion', abilities: [when('genesis', either(
    [{ op: 'grantKw', kw: 'ward', recipients: [one, ...t('minion', 'nearby', 'wounded')] }], [{ op: 'heal', n: 2 }],
  ))], facts: genesis(
    { op: 'choose-unit', relation: 'nearby', kind: 'minion', only: 'wounded', optional: true }, { op: 'give-ward', recipients: 'chosen' },
    special('done-if-chosen'), { op: 'heal', who: 'controller', amount: 2 },
  ) },
  { type: 'minion', abilities: [when('genesis', either(
    [{ op: 'grantKw', kw: 'spellcaster', duration: { until: 'thisTurn' } }],
    [{ op: 'projectile', hit: [{ op: 'damage', n: 1, recipients: t('it') }] }],
  ))], facts: genesis(
    offer(2), { op: 'grant', recipients: 'source', modifier: 'spellcaster', amount: 1, duration: 'this-turn' }, special('done'),
    { op: 'choose-direction' }, { op: 'projectile', amount: 1 },
  ) },
  { type: 'minion', abilities: [when('genesis', either(
    [{ op: 'damage', n: 4, recipients: YOU }], [{ op: 'sacrifice', recipients: [one, ...t('ally', 'minion')] }],
  ))], facts: genesis(
    pick('own-realm', { kind: 'minion' }, OPTIONAL), special('sacrifice-card-then-done'),
    { op: 'damage', amount: 4, recipients: { query: { area: { realm: {} }, kind: 'avatar', controller: 'allied' } } },
  ) },
  { type: 'site', abilities: [when('genesis', either(...['a', 'e', 'f', 'w'].map(provides)))], facts: genesis(
    ...['air', 'earth', 'fire'].flatMap((element) => [offer(2), gives(element), special('done')]), gives('water'),
  ) },
  { type: 'minion', abilities: [turnEnd(may(
    { op: 'select', as: 'r1', recipients: [{ term: 'n', n: 3 }, ...t('mine', 'minion'), zone('cemetery')] },
    { op: 'banish', recipients: [{ term: 'ref', label: 'r1' }, { term: 'n', n: 2 }] },
    { op: 'toZone', z: 'hand', recipients: [{ term: 'ref', label: 'r1' }, zone('cemetery')] },
  ))], facts: atTurnEnd(
    special('done-unless-three-dead'), offer(6),
    ...['banished', 'banished', 'hand'].flatMap((to) => [pick('own-cemetery', { kind: 'minion' }), send(to)]),
  ) },
  { type: 'site', facts: genesis(special('reveal-opponent-hand')), abilities: [when('genesis', { op: 'look', zone: 'hand', recipients: t('opponent') })] },
  { type: 'minion', facts: atTurnEnd(special('reveal-top-spell'), { op: 'bring-in-card', at: 'source' }), abilities: [turnEnd(
    { op: 'reveal', as: 'r1', recipients: [{ term: 'top', deck: 'spellbook' }, { term: 'ownedBy', who: t('opponent') }] },
    { control: 'if', condition: { cond: 'exists', of: [{ term: 'ref', label: 'r1' }, { term: 'minion' }] },
      effects: [{ op: 'deploy', to: t('here'), recipients: [{ term: 'ref', label: 'r1' }] }],
      else: [{ op: 'toZone', z: 'spellbook', place: 'bottom', recipients: [{ term: 'ref', label: 'r1' }] }] },
  )] },
  { type: 'magic', facts: magic(special('look-top-seven'), ...TAKEN, ...TAKEN, ...TAKEN, special('looked-to-bottom')), abilities: [spell(
    { op: 'look', as: 'r1', recipients: [{ term: 'top', deck: 'spellbook', n: 7 }, { term: 'mine' }] },
    may({ op: 'toZone', z: 'hand', reveal: true, recipients: [
      { term: 'ref', label: 'r1' }, { term: 'upTo', n: 3 }, { term: 'allDifferent', prop: 'name' }, sub('evil'), { term: 'minion' },
    ] }),
    { op: 'toZone', z: 'spellbook', place: 'bottom', recipients: [{ term: 'ref', label: 'r1' }, { term: 'rest' }] },
  )] },
  { type: 'minion', facts: genesis(special('draw-per-void-minion')), abilities: [
    when('genesis', { op: 'draw', n: count(region('void'), { term: 'minion' }), deck: 'spellbook' }),
  ] },
  { type: 'magic', facts: magic(special('draw-per-unique-ally')), abilities: [spell({ op: 'draw', n: count(rarity('unique'), ...t('ally', 'unit')) })] },
  { type: 'magic', facts: magic(special('draw-per-rarity')), abilities: [
    spell({ op: 'draw', n: { quantity: 'distinct', prop: 'rarity', of: t('ally', 'minion') } }),
  ] },
  { type: 'magic', facts: magic(special('draw-per-undead-or-instrument')), abilities: [spell({ op: 'draw', n: {
    quantity: 'distinct', prop: 'name', of: [{ anyOf: [sub('instrument'), sub('undead')] }, { term: 'nearby', of: t('caster') }],
  } })] },
  { type: 'minion', facts: { atStartOfControllerTurnProgram: { effects: [special('each-draws-per-faerie')] } }, abilities: [{
    kind: 'triggered', trigger: [{ event: 'startTurn', who: YOU }],
    effects: [{ op: 'draw', n: count(sub('faerie')), deck: 'spellbook', recipients: t('player') }],
  }] },
  { type: 'minion', facts: genesis(special('lose-per-evil')), abilities: [when('genesis',
    { op: 'loseLife', n: evilOf({ term: 'ally' }, { term: 'mine' }) },
    { op: 'loseLife', n: evilOf({ term: 'enemy' }, { term: 'mine', not: true }), recipients: t('opponent') },
  )] },
  { type: 'magic', facts: magic(special('fill-life')), abilities: [spell({ op: 'heal', n: 99, recipients: t('avatar') })] },
  { type: 'magic', facts: magic(special('halve-most-life')), abilities: [spell({ control: 'foreach', of: t('avatar'), effects: [
    { op: 'setMaxLife', n: { quantity: 'half', a: { quantity: 'maxLife', of: t('it') } }, recipients: t('it') },
  ] })] },
];

const DEEDS: readonly RareShape[] = [
  { type: 'minion', facts: genesis(
    { op: 'choose-unit', relation: 'nearby', only: 'enemy' }, special('hold-unit'),
    { op: 'choose-unit', relation: 'nearby', only: 'enemy-beside-held' }, special('fight-held'),
  ), abilities: [{ ...when('genesis', {
    op: 'fight', eachOther: true, recipients: [{ term: 'n', n: 2 }, ...t('enemy', 'minion'), at({ term: 'target' })],
  }), target: [t('nearby', 'location')] }] },
  { type: 'magic', facts: remade({}, special('ward-chosen-site'), 'consecratedground'), abilities: [spell(
    { op: 'grantKw', kw: 'ward', recipients: [at(one, { term: 'ally' }), { term: 'site' }] }, becomes('consecratedground'),
  )] },
  { type: 'magic', facts: remade({ only: 'evil' }, { op: 'strike-own-site', striker: 'chosen' }, 'desecratedground'), abilities: [spell(
    { op: 'strike', by: [one, sub('evil'), { term: 'ally' }], recipients: [at({ term: 'it' }), { term: 'site' }] }, becomes('desecratedground'),
  )] },
  { type: 'site', facts: (id) => genesis(offer(2), special('pay-one'), { op: 'conjure-token', token: id('lance'), count: 1, destination: 'source' }), abilities: [
    when('genesis', may({ op: 'pay', n: 1 }, { op: 'token', name: 'lance', at: t('here') })),
  ] },
  { type: 'site', facts: genesis(
    { op: 'choose-unit', relation: 'nearby', kind: 'minion', alliedOnly: true, optional: true }, offer(3), special('pay-one'),
    { op: 'tap', recipients: 'chosen' }, { op: 'give-ward', recipients: 'chosen' },
  ), abilities: [when('genesis', may(
    { op: 'pay', n: 1 }, { op: 'tap', recipients: [one, ...t('ally', 'minion', 'nearby')] }, { op: 'grantKw', kw: 'ward', recipients: t('it') },
  ))] },
  { type: 'magic', facts: magic(special('life-pays-next-spell')), abilities: [spell({
    op: 'altCost', pay: 'life', recipients: [{ term: 'castBy', who: YOU }, ...t('next', 'spell')], duration: { until: 'thisTurn' },
  })] },
  { type: 'magic', facts: (id) => magic({ op: 'summon-token', token: id('footsoldier'), count: 1,
    destination: { 'each-site': { area: 'near-controller-avatar', controller: 'any' } } }), abilities: [spell({
    control: 'foreach', of: [{ term: 'nearby', of: t('ally', 'avatar') }, { term: 'site' }],
    effects: [{ op: 'token', name: 'footsoldier', at: t('it') }],
  })] },
  { type: 'minion', facts: (id) => ({ deathriteProgram: { effects: [
    { op: 'summon-token', token: id('footsoldier'), count: 1, destination: 'each-adjacent-to-source' },
  ] } }), abilities: [
    when('deathrite', { control: 'foreach', of: t('adjacent', 'location'), effects: [{ op: 'token', name: 'footsoldier', at: t('it') }] }),
  ] },
  { type: 'minion', facts: atTurnEnd(offer(1), { op: 'submerge', recipients: { query: { area: 'source-site', kind: 'minion-or-artifact' } } }), abilities: [
    turnEnd(may({ op: 'submerge', recipients: [{ anyOf: t('artifact', 'minion') }, { term: 'here' }] })),
  ] },
  { type: 'site', facts: { genesisProgram: {
    selection: { kind: 'site', relation: 'source-body-of-water' },
    effects: [{ op: 'damage', amount: 1, recipients: { query: { area: 'location', relation: 'source-site', kind: 'minion' } } }],
  } }, abilities: [{
    ...when('genesis', { op: 'damage', n: 1, recipients: [at({ term: 'target' }), { term: 'minion' }] }),
    target: [[{ term: 'connected', via: t('site', 'water') }, { term: 'site' }]],
  }] },
  { type: 'minion', facts: { genesisProgram: {
    selection: { kind: 'unit', unitKind: 'minion', relation: 'adjacent-sites', power: 'less-than-source' }, effects: [special('haul-target')],
  } }, abilities: [{
    ...when('genesis', { op: 'drag', to: t('here'), acrossRegions: true, recipients: t('target') }),
    target: [[at(...t('adjacent', 'site')), { term: 'power', op: 'lt', n: { quantity: 'power' } }, { term: 'minion' }]],
  }] },
  { type: 'magic', facts: { effectProgram: {
    selection: { kind: 'unit', unitKind: 'minion', relation: 'anywhere' }, effects: [
      { op: 'choose-unit', relation: 'anywhere', alliedOnly: true, only: 'stronger-than-target' },
      { op: 'step', recipients: 'chosen', within: 'fly-to-target', layer: 'any' }, { op: 'strike', striker: 'chosen', recipients: 'target' },
    ],
  } }, abilities: [{
    ...spell({ op: 'move', by: 'flying', to: t('target'), recipients: [one, { term: 'ally' }] }, { op: 'strike', recipients: t('target'), by: t('it') }),
    target: [[{ term: 'minion' }, { term: 'weakerThan', of: t('chosen') }]],
  }] },
];

export const RARE_SHAPES: readonly RareShape[] = [...RULES, ...LOSSES, ...CHOICES, ...DEEDS];
