import { canonicalJson, type JsonValue } from '../../authority/canonical-json.ts';
import { askedNameWords } from '../../ingestion/converted-cards.ts';
import { matches, type VerifiedCard } from './generate.ts';
import { RARE_SHAPES } from './rare-shapes.ts';
import { squaresAhead, squaresAround, squaresTurned } from './grid.ts';

type Json = Readonly<Record<string, JsonValue>>;

export type Conversion = Readonly<{ card: string }> & (
  | Readonly<{ status: 'converted'; facts: Json; /** Minion forms it turns into, by id. They are no cards. */ forms?: Readonly<Record<string, Json>> }>
  /** Every part that has no engine form. The card must not be loaded. */
  | Readonly<{ status: 'refused'; reasons: readonly string[] }>
);

/** `defenseInferred` and `defenseFrom` say where a defense was read, not what it is. */
const STATS = new Set(['attack', 'cost', 'defense', 'defenseFrom', 'defenseInferred', 'elements', 'life', 'marked', 'rarity', 'subtypes', 'threshold']);
const ELEMENTS = ['earth', 'fire', 'water', 'air'];
const RARITIES = ['ordinary', 'exceptional', 'elite', 'unique'];
/** How the notation writes a run of thresholds. */
const LETTERS: Readonly<Record<string, string>> = { a: 'air', e: 'earth', f: 'fire', w: 'water' };
const NONE = { air: 0, earth: 0, fire: 0, water: 0 };

function isObject(value: JsonValue | undefined): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function label(value: JsonValue | undefined): string {
  if (!isObject(value)) return 'an unreadable part';
  return String(value.op ?? value.control ?? value.keyword ?? value.kind ?? Object.keys(value)[0]);
}

/** Characteristics the engine needs. A blank that matters is a reason to refuse, never a guess. */
function characteristics(card: VerifiedCard, fail: (reason: string) => void): Json {
  const { stats, type } = card;
  for (const key of Object.keys(stats)) if (!STATS.has(key)) fail(`unknown characteristic ${key}`);
  if (stats.marked !== undefined && (stats.marked !== true || type !== 'minion')) fail('a mark that is not on a minion, or not stated');
  const number = (key: string): number => {
    const value = stats[key];
    if (typeof value === 'number' && Number.isInteger(value) && value >= 0) return value;
    fail(`${key} is blank or not a whole number`);
    return 0;
  };
  const threshold = isObject(stats.threshold) ? { ...NONE, ...stats.threshold } : NONE;
  if (Object.keys(threshold).length !== 4 || Object.values(threshold).some((value) => !Number.isInteger(value) || Number(value) < 0)) fail('threshold is unreadable');
  const words = (key: string): string[] => {
    const value = stats[key] ?? [];
    if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) { fail(`${key} is unreadable`); return []; }
    return value as string[];
  };
  // An unlisted element or subtype is unknown, which is not the same as none.
  if (stats.elements === undefined) fail('its elements are not listed');
  const elements = words('elements').map((element) => element.toLowerCase()).filter((element) => element !== 'none');
  if (elements.some((element) => !ELEMENTS.includes(element))) fail('elements are unreadable');
  const inOrder = ELEMENTS.filter((element) => elements.includes(element));
  const subtypes = [...new Set(words('subtypes'))].sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  const asked = askedNameWords(card.name);
  const rarity = String(stats.rarity).toLowerCase();
  const ordinary = rarity === 'ordinary' ? { ordinary: true } : {};
  // What a spell costs can depend on it. A token may have none.
  const listed = RARITIES.includes(rarity) ? { rarity } : {};
  switch (type) {
    case 'minion':
      if (stats.subtypes === undefined) fail('its subtypes are not listed');
      return {
        attack: number('attack'), cardType: type, defense: number('defense'), elements: inOrder, manaCost: number('cost'),
        ...ordinary, ...listed, subtypes, thresholds: threshold,
        // Only a person who has seen the printed card can say this.
        ...(stats.marked === true ? { collectionMark: true } : {}),
        // No card has this subtype, so cards about it can only mean the name.
        ...(/\bBears?\b/u.test(card.name) ? { isBear: true } : {}),
        ...(asked.length > 0 ? { nameWords: asked } : {}),
      };
    case 'site': {
      // A site gives one of each of its elements unless its threshold says more.
      // The engine takes a missing list as unknown, so an empty one is written, and a missing one is no empty one.
      if (stats.subtypes === undefined) fail('its subtypes are not listed');
      const given = Object.entries(threshold).filter(([, count]) => count > 0);
      if (given.length > 0 && (given.length !== inOrder.length || given.some(([element]) => !inOrder.includes(element)))) {
        fail('its elements and its threshold do not agree');
      }
      return {
        cardType: type, elements: inOrder, ...ordinary, ...listed, subtypes,
        // The rules ask for this word in a site's name.
        ...(/\bRiver\b/u.test(card.name) ? { isRiver: true } : {}),
        // The engine only asks this of a site when something may lie on ordinary and exceptional ones alone.
        ...(['elite', 'unique'].includes(rarity) ? { uniqueOrLegendary: true } : {}),
        ...(given.some(([, count]) => count > 1) ? { siteAffinity: threshold } : {}),
      };
    }
    case 'avatar':
      // The engine counts only minions when an ability looks for an ally of a subtype.
      if (subtypes.length > 0) fail('an avatar with a subtype');
      return {
        attack: number('attack'), cardType: type, defense: number('defense'), drawSpell: false, life: number('life'),
      };
    case 'magic': case 'aura': return { cardType: type, elements: inOrder, manaCost: number('cost'), ...ordinary, ...listed, thresholds: threshold };
    case 'artifact': {
      if (stats.subtypes === undefined) fail('its subtypes are not listed');
      if (!RARITIES.includes(rarity)) fail('its rarity is not listed');
      return { cardType: type, elements: inOrder, manaCost: number('cost'), rarity, subtypes, thresholds: threshold };
    }
    default: fail(`unknown card type ${type}`); return {};
  }
}

/** Says what is missing. Caught once per part, so that a card lists everything it lacks. */
class NoForm extends Error {}
function no(what: string): never { throw new NoForm(what); }
const is = (pattern: JsonValue, value: JsonValue | undefined): boolean => matches(pattern, value, {});

/** Larger numbers stand for "all" in the notation, so they are never copied as an amount. */
function amount(value: JsonValue | undefined, what: string): number {
  return typeof value === 'number' && Number.isInteger(value) && value > 0 && value <= 20 ? value : no(`${what} is not a plain number`);
}

/** Every field of a part must be read. An unread one could change what the card does. */
function only(part: Json, what: string, ...keys: readonly string[]): void {
  const extra = Object.keys(part).find((key) => !keys.includes(key));
  if (extra !== undefined) no(`${what} with ${extra}`);
}

const terms = (value: JsonValue | undefined, what: string): Json[] =>
  Array.isArray(value) && value.length > 0 && value.every((item) => isObject(item) && typeof item.term === 'string')
    ? value as Json[] : no(`${what}: unreadable selector`);

/** The sites of the body of water that the card itself is in. */
const BODY = [{ term: 'connected', via: [{ term: 'site' }, { term: 'water' }] }, { term: 'site' }];

type Selector = Readonly<{
  kind?: string;
  controller?: string;
  place?: Json;
  other?: true;
  /** How many the player picks. Absent: every one. */
  pick?: number;
}>;

/** A list of terms that must all hold, as a filter over units. */
function units(value: JsonValue | undefined, what: string): Selector {
  const found: { kind?: string; controller?: string; place?: Json; other?: true; pick?: number; unit?: true } = {};
  const set = <K extends keyof typeof found>(key: K, next: (typeof found)[K]): void => {
    if (found[key] !== undefined) no(`${what}: two terms give its ${key}`);
    found[key] = next;
  };
  for (const term of terms(value, what)) {
    if (is({ term: 'unit' }, term)) set('unit', true);
    else if (is({ term: 'minion' }, term) || is({ term: 'avatar' }, term)) { set('unit', true); set('kind', String(term.term)); }
    else if (is({ term: 'ally' }, term)) set('controller', 'allied');
    else if (is({ term: 'enemy' }, term)) set('controller', 'enemy');
    else if (is({ term: 'other' }, term)) set('other', true);
    else if (is({ term: 'here' }, term)) set('place', { area: 'source' });
    else if (is({ term: 'nearby' }, term) || is({ term: 'adjacent' }, term)) set('place', { area: 'source', relation: term.term! });
    else if (is({ term: 'at', of: [{ term: 'nearby' }, { term: 'site' }] }, term)) set('place', { area: 'sites-near-source' });
    else if (is({ term: 'at', of: BODY }, term)) set('place', { area: 'source-body-of-water' });
    else if (is({ term: 'at', of: [{ term: 'target' }] }, term)) set('place', { area: 'location' });
    else if (is({ term: 'atop', of: [{ term: 'target' }] }, term)) set('place', { area: 'location', atop: true });
    else if (is({ term: 'n', n: '$n' }, term)) set('pick', amount(term.n, `${what}: how many`));
    else no(`${what}: selector ${String(term.term)}`);
  }
  const { unit, ...rest } = found;
  return unit ? rest : no(`${what}: selector names no kind of unit`);
}

/** The units a group effect touches. Such a group is never picked by a player. */
function group(value: JsonValue | undefined, what: string, targeted: string | undefined, magic: boolean): Json {
  // Only a spell has a caster to leave out.
  const caster = (term: JsonValue): boolean => is({ term: 'other', than: [{ term: 'caster' }] }, term);
  const listed = terms(value, what);
  const spared = magic && listed.filter(caster).length === 1;
  const { controller, kind, other, pick, place } = units(spared ? listed.filter((term) => !caster(term)) : value, what);
  if (pick !== undefined) no(`${what}: a player's pick`);
  if (place === undefined || place.area === 'source-body-of-water') return no(`${what}: a group with no place`);
  const { atop, ...area } = place;
  // Being atop something only makes sense for a targeted site, whose surface is then the location.
  if ((atop === true) !== (targeted === 'site') && area.area === 'location') no(`${what}: where its target is`);
  return {
    query: {
      ...area, ...(kind ? { kind } : {}), ...(controller ? { controller } : {}), ...(other ? { excludeSource: true } : {}),
      ...(spared ? { excludeCaster: true } : {}),
    },
  };
}

/** What the shot does where it hits, by distance when the amount falls with each step. */
function shot(effect: Json): Json {
  only(effect, 'projectile', 'op', 'hit', 'piercing', 'dir', 'range');
  const piercing = effect.piercing === true ? { piercing: true } : effect.piercing === undefined ? {} : no('projectile: piercing');
  const hits = Array.isArray(effect.hit) && effect.hit.length === 1 && isObject(effect.hit[0]) ? effect.hit[0] : no('projectile: more than one result');
  if (is({ op: 'damage', n: '$n', recipients: [{ term: 'it' }] }, hits)) {
    const range = effect.range === undefined ? {} : { range: amount(effect.range, 'projectile range') };
    return { op: 'projectile', amount: amount(hits.n, 'projectile damage'), ...piercing, ...range };
  }
  if (effect.range !== undefined) no('projectile: a range beside damage by distance');
  const found: Record<string, JsonValue> = {};
  const step = { quantity: 'step' };
  if (!matches({
    control: 'if', condition: { cond: 'compare', op: 'le', a: step, b: '$last' },
    effects: [{ op: 'damage', n: { quantity: 'sub', a: '$first', b: step }, recipients: '$who' }],
  }, hits, found)) no('projectile: what it does where it hits');
  const last = amount(found.last, 'projectile range');
  const first = amount(found.first, 'projectile damage');
  // The shot passes its own shooter, so leaving out the caster asks for nothing more.
  const who = terms(found.who!, 'projectile').filter((term) => !is({ term: 'other', than: [{ term: 'caster' }] }, term));
  const optional = is([{ term: 'upTo', n: 1 }, { term: 'it' }], who);
  if (!optional && !is([{ term: 'it' }], who)) no('projectile: who it hits');
  // Steps count from the shooter's own location, which is step 0.
  const amounts = Array.from({ length: last + 1 }, (_, index) => first - index);
  if (amounts.at(-1)! < 1) no('projectile: damage that runs out before its range');
  return { op: 'projectile', amount: amounts, ...piercing, ...(optional ? { optionalDamage: true } : {}) };
}

/** What a card can have for as long as something lasts. */
const LASTING = new Set(['airborne', 'charge', 'lethal']);
/** What a card can grant all the time to more than itself. Only a card that is no minion makes Spellcasters. */
const GRANTED = new Set([...LASTING, 'burrowing', 'submerge', 'voidwalk', 'spellcaster']);
const MODIFIERS = new Set(['airborne', 'charge', 'lethal', 'movement', 'ranged']);

/** Subtypes that only minions have, as the engine writes them. The notation has them in small letters. */
const SUBTYPES: Readonly<Record<string, string>> = Object.fromEntries([
  'Angel', 'Beast', 'Demon', 'Dragon', 'Dwarf', 'Faerie', 'Giant', 'Gnome', 'Goblin', 'Merfolk', 'Monster', 'Mortal', 'Ogre', 'Spirit', 'Sphinx',
  'Troll', 'Undead',
].map((name) => [name.toLowerCase(), name]));
/** The same with Evil, which is no subtype but any Demon, Monster or Undead. */
const KINDS: Readonly<Record<string, string>> = { ...SUBTYPES, evil: 'Evil' };

/** What "it" or "that" means to the next effect: the site just chosen, the units just affected, or the source having surfaced. */
/** `beside`: the target is next to the minion, or on its square. */
type Before = { beside?: true; it?: 'site' | 'units' | 'surfaced'; ids?: CardIds };
/** Minions and artifacts together, which only submerging and destroying can name. */
const THINGS = { anyOf: [{ term: 'artifact' }, { term: 'minion' }] };
/** Any artifact, and a minion only while it is disabled. */
const BROKEN = [{ anyOf: [{ term: 'artifact' }, { term: 'disabled' }] }, THINGS];
const NAP = { until: 'untilYourNextTurn' };
/** As long as the card is in the realm, said in two ways. Leaving with no place named is leaving the realm. */
const WHILE_HERE = { until: 'while', c: { cond: 'exists', of: [{ term: 'self' }] } };
const UNTIL_GONE = { until: 'untilEvent', ability: { kind: 'triggered', trigger: [{ event: 'leaves', who: [{ term: 'self' }] }], effects: [] } };
const DRAW_OR_PLAY = { control: 'choose', n: 1, modes: [
  [{ op: 'draw', deck: 'atlas' }],
  [{ op: 'playSite', recipients: [{ term: 'n', n: 1 }, { term: 'mine' }, { term: 'site' }, { term: 'zone', z: 'hand' }] }],
] };
/** The size of the body of water that "it" is in. */
const HELD_WATER = {
  quantity: 'count', of: [{ term: 'connected', via: [{ term: 'site' }, { term: 'water' }], of: [{ term: 'it' }] }, { term: 'site' }, { term: 'water' }],
};

/** One effect as engine operations, in order. */
function operations(effect: JsonValue, targeted: string | undefined, before: Before, magic: boolean): Json[] {
  if (!isObject(effect)) return no('unreadable effect');
  if (effect.control === 'repeat') {
    only(effect, 'repeat', 'control', 'n', 'effects');
    const times = amount(effect.n, 'repeat');
    const inner = Array.isArray(effect.effects) ? effect.effects : [];
    if (inner.length !== 1 || !isObject(inner[0]) || inner[0].op !== 'projectile') return no('repeat of anything but one shot');
    // With no word on the direction, each shot is aimed as it is shot.
    if (inner[0].dir === undefined) return Array.from({ length: times }, () => [{ op: 'choose-direction' }, shot(inner[0] as Json)]).flat();
    if (inner[0].dir !== 'same') return no('repeat of anything but one shot');
    // One direction is picked for the whole series.
    return [{ op: 'choose-direction' }, ...Array.from({ length: times }, () => shot(inner[0] as Json))];
  }
  if (effect.control === 'foreach') {
    // Adjacent takes in the card's own site, unless it is left out.
    const beside = [{ term: 'adjacent' }, { term: 'site' }];
    const made: Record<string, JsonValue> = {};
    for (const [of, destination] of [[beside, 'each-adjacent-to-source'], [[{ term: 'here', not: true }, ...beside], 'each-bordering-source']] as const) {
      if (!magic && matches({ control: 'foreach', of, effects: [{ op: 'token', name: '$name', at: [{ term: 'it' }] }] }, effect, made)) {
        return [{ op: 'summon-token', token: cardId(made.name, before.ids ?? {}), count: 1, destination }];
      }
    }
    // With two players there is one enemy Avatar, and its player is the opponent. The engine counts from the loser's side.
    const held = [{ term: 'controlledBy', who: [{ term: 'it' }] }, { term: 'nearby' }, { term: 'site' }];
    if (!magic && is({ control: 'foreach', of: [{ term: 'avatar' }, { term: 'enemy' }], effects: [
      { op: 'loseLife', n: { quantity: 'count', of: held }, recipients: [{ term: 'it' }] },
    ] }, effect)) return [{ op: 'lose-life', who: 'opponent', amount: { sites: { area: 'near-source', controller: 'allied' } } }];
    const found: Record<string, JsonValue> = {};
    if (!matches({ control: 'foreach', of: '$who', effects: [{ op: 'heal', n: HELD_WATER, recipients: [{ term: 'it' }] }] }, effect, found)) return no('"foreach"');
    const { controller, kind, other, pick, place } = units(found.who, 'heal');
    if (other || pick !== undefined || place) no('heal: whom');
    return [{
      op: 'heal-units', amount: { bodyOfWater: 'recipient' },
      recipients: { query: { area: { realm: {} }, ...(kind ? { kind } : {}), ...(controller ? { controller } : {}) } },
    }];
  }
  if (effect.control === 'may') {
    only(effect, 'may', 'control', 'effects');
    // Declining is picking no minion.
    if (!magic && is([{ op: 'toZone', z: 'hand', recipients: [{ term: 'n', n: 1 }, { term: 'here' }, { term: 'minion' }] }], effect.effects)) {
      delete before.it;
      return [{ op: 'choose-unit', relation: 'here', kind: 'minion', optional: true }, { op: 'return-to-hand', recipients: 'chosen' }];
    }
    const inner = Array.isArray(effect.effects) && effect.effects.length > 0 ? effect.effects : no('may: nothing to do');
    const [mark] = inner;
    // Declining a step is staying.
    if (!magic && is([{ op: 'move', n: 1 }], inner)) {
      delete before.it;
      return [{ op: 'step', recipients: 'source', within: 'anywhere-or-stay', layer: 'any' }];
    }
    // A mark for one minion of the player's choice: here too, declining is picking none.
    if (inner.length === 1 && isObject(mark) && mark.op === 'grantKw' && mark.duration === undefined && picked(mark.recipients)) {
      const [choice, ...rest] = operations(mark, targeted, before, magic);
      return [{ ...choice, optional: true }, ...rest];
    }
    const ops = inner.flatMap((next) => operations(next, targeted, before, magic));
    // What follows can't count on something that may not have happened.
    delete before.it;
    return [{ op: 'may', then: ops.length }, ...ops];
  }
  const { it } = before;
  delete before.it;
  if (effect.control === 'ifdo') {
    only(effect, '"ifdo"', 'control', 'effects');
    if (it !== 'surfaced') return no('"ifdo" after anything but surfacing');
    const inner = Array.isArray(effect.effects) && effect.effects.length > 0 ? effect.effects : no('"ifdo": nothing to do');
    const ops = inner.flatMap((next) => {
      const found: Record<string, JsonValue> = {};
      // Striking each of them in turn is one strike at all of them: nothing here depends on the order.
      return matches({ control: 'foreach', of: '$who', effects: [{ op: 'strike', what: [{ term: 'it' }] }] }, next, found)
        ? [{ op: 'strike', striker: 'source', recipients: group(found.who, 'strike', targeted, magic) }]
        : no('"ifdo": anything but a strike');
    });
    return [{ op: 'if', condition: { 'source-surfaced': true }, then: ops.length }, ...ops];
  }
  if (effect.control !== undefined) return no(`"${label(effect)}"`);
  switch (effect.op) {
    case 'setTerrain': {
      const found: Record<string, JsonValue> = {};
      if (!matches({ op: 'setTerrain', t: 'flooded', recipients: '$who', duration: { until: '$until' } }, effect, found)) no('terrain: what it becomes');
      // Next to a site includes the site itself, so this takes the water sites too.
      if (is([{ term: 'adjacent', of: [{ term: 'site' }, { term: 'water' }] }, { term: 'site' }], found.who)) {
        if (!magic) no('terrain: many sites outside a spell');
        if (found.until !== 'thisTurn') no('terrain: how long');
        return [{ op: 'flood-sites', sites: { query: { area: 'realm', controller: 'any', adjacentTo: 'water' } }, duration: 'this-turn' }];
      }
      const area = is([{ term: 'n', n: 1 }, { term: 'nearby', of: BODY }, { term: 'site' }], found.who) ? 'near-source-body-of-water'
        : is([{ term: 'n', n: 1 }, { term: 'adjacent' }, { term: 'site' }], found.who) ? 'adjacent-to-source' : no('terrain: which site');
      if (found.until !== 'untilUsedAgain' && found.until !== 'thisTurn') no('terrain: how long');
      before.it = 'site';
      return [
        { op: 'choose-site', area },
        { op: 'flood-site', site: 'chosen', duration: found.until === 'thisTurn' ? 'this-turn' : 'until-used-again' },
      ];
    }
    case 'loseLife':
      only(effect, 'loseLife', 'op', 'n', 'recipients');
      return [{ op: 'lose-life', who: whose(effect.recipients, 'loseLife'), amount: amount(effect.n, 'loseLife') }];
    case 'discard': {
      // Cards from the top of a deck. A card from hand is another matter.
      const found: Record<string, JsonValue> = {};
      const from = (deck: Json): boolean => matches({ op: 'discard', recipients: [{ term: 'top', n: '$n', ...deck }, { term: 'mine' }] }, effect, found);
      if (!from({}) && !from({ deck: '$deck' })) return no('discard: which cards');
      const zone = found.deck ?? 'spellbook';
      if (zone !== 'spellbook' && zone !== 'atlas') no('discard: which deck');
      return [{ op: 'mill', who: 'controller', zone, count: amount(found.n, 'discard') }];
    }
    case 'token': {
      only(effect, 'token', 'op', 'name', 'n', 'at', 'recipients');
      const made = { op: 'summon-token', token: cardId(effect.name, before.ids ?? {}), count: effect.n === undefined ? 1 : amount(effect.n, 'token') };
      if (effect.recipients !== undefined && (magic || !is([{ term: 'opponent' }], effect.recipients))) no('token: whose');
      const whose = effect.recipients === undefined ? {} : { controller: 'opponent' };
      if (!magic && is([{ term: 'carriedBy', who: [{ term: 'self' }] }], effect.at) && effect.recipients === undefined) {
        return [{ ...made, op: 'conjure-token', destination: 'source', placement: 'carried' }];
      }
      // Several tokens all go to the one site that is picked.
      if (magic && made.count > 1 && is([{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'site' }], effect.at)) {
        return [{ ...made, destination: { 'choose-site': { area: 'realm', controller: 'allied' } } }];
      }
      if (!magic && is([{ term: 'here' }], effect.at)) return [{ ...made, destination: 'source', ...whose }];
      if (magic && is([{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'site' }], effect.at)) {
        return [{ op: 'choose-site', area: 'allied' }, { ...made, destination: 'chosen' }];
      }
      return no('token: where');
    }
    case 'untap': {
      only(effect, 'untap', 'op', 'recipients');
      if (targeted === 'unit' && is([{ term: 'target' }], effect.recipients)) return [{ op: 'untap', recipients: 'target' }];
      const listed = sided(terms(effect.recipients, 'untap'));
      if (!listed.some((term) => term.term === 'n')) return [{ op: 'untap', recipients: crowd(listed, 'untap', targeted, magic) }];
      const choice = chosen(listed, 'untap', magic);
      return [choice.alliedOnly === true ? choice : no('untap: whom'), { op: 'untap', recipients: 'chosen' }];
    }
    case 'tap': {
      if (targeted === 'unit' && is({ op: 'tap', recipients: [{ term: 'target' }] }, effect)) return [{ op: 'tap', recipients: 'target' }];
      if (it !== 'site' && is({ op: 'tap', recipients: effect.recipients ?? null }, effect)) {
        return [{ op: 'tap', recipients: crowd(terms(effect.recipients, 'tap'), 'tap', targeted, magic) }];
      }
      // Bound, because the same minions may be named again after they are tapped.
      const who = [{ term: 'kw', kw: '$kw', not: true }, { term: 'at', of: [{ term: 'it' }] }, { term: 'minion' }];
      const found: Record<string, JsonValue> = {};
      if (it !== 'site' || !matches({ op: 'tap', recipients: who }, effect, found) || !FLAGS.has(String(found.kw))) return no('tap: whom');
      before.it = 'units';
      return [
        { op: 'bind-unit-set', id: 0, query: { area: 'chosen-site', kind: 'minion', withoutKeyword: found.kw! } },
        { op: 'tap', recipients: { bound: 0 } },
      ];
    }
    case 'provide': {
      const given: Record<string, JsonValue> = {};
      if (magic || !matches({ op: 'provide', r: 'threshold', v: '$v', duration: { until: 'thisTurn' } }, effect, given)) no('"provide": what, or how long');
      return [{ op: 'provide-affinity', elements: letters(given.v) }];
    }
    case 'modCost': {
      const dearer: Record<string, JsonValue> = {};
      const theirs = [{ term: 'spell' }, { term: 'castBy', who: [{ term: 'opponent' }] }];
      if (!matches({ op: 'modCost', n: '$n', recipients: theirs, duration: { until: 'duringTheirNextTurn' } }, effect, dearer)) no('"modCost": of what, or how long');
      return [{ op: 'raise-costs-next-turn', amount: amount(dearer.n, 'cost') }];
    }
    case 'skipUntap':
      if (targeted === 'unit' && is({ op: 'skipUntap', recipients: [{ term: 'target' }] }, effect)) return [{ op: 'skip-next-untap', recipients: 'target' }];
      if (it !== 'units' || !is({ op: 'skipUntap', recipients: [{ term: 'it' }] }, effect)) no('skipped untap: whose');
      return [{ op: 'skip-next-untap', recipients: { bound: 0 } }];
    case 'disable':
      // A group is only taken as the whole effect: see series().
      if (targeted !== 'unit' || !is([{ term: 'target' }], effect.recipients)) no('"disable": whom');
      if (!is({ op: 'disable', recipients: [{ term: 'target' }], duration: NAP }, effect)) no('"disable": how long');
      return [{ op: 'disable', recipients: 'target', duration: 'until-your-next-turn' }];
    case 'destroy':
      if (targeted === 'minion-or-artifact' && is({ op: 'destroy', recipients: [{ term: 'target' }] }, effect)) {
        return [{ op: 'destroy-cards', recipients: 'target' }];
      }
      if (!magic && is({ op: 'destroy', recipients: [...BROKEN, { term: 'nearby' }] }, effect)) {
        return [{ op: 'destroy-cards', recipients: { query: { area: 'near-source', kind: 'artifact-or-disabled-minion' } } }];
      }
      only(effect, 'destroy', 'op', 'recipients');
      if (targeted === 'unit' && is([{ term: 'target' }], effect.recipients)) return [{ op: 'destroy', recipients: 'target' }];
      if (picked(effect.recipients)) return [chosen(effect.recipients, '"destroy"', magic), { op: 'destroy', recipients: 'chosen' }];
      if (terms(effect.recipients, '"destroy"').some((term) => !['ally', 'enemy', 'here', 'minion', 'nearby', 'adjacent', 'other', 'sub', 'at'].includes(String(term.term)))) no('"destroy": what');
      return [{ op: 'destroy', recipients: crowd(effect.recipients, '"destroy"', targeted, magic) }];
    case 'banish':
      // Only units: a dead card that is banished is another matter.
      only(effect, 'banish', 'op', 'recipients');
      if (picked(effect.recipients)) return [chosen(effect.recipients, '"banish"', magic), { op: 'banish', recipients: 'chosen' }];
      return [{ op: 'banish', recipients: crowd(effect.recipients, '"banish"', targeted, magic) }];
    case 'playSite':
      // Which Rubble is picked before the site is seen, a provisional reading.
      if (magic || !is({
        op: 'playSite', to: [{ term: 'name', name: 'rubble' }, { term: 'adjacent' }],
        recipients: [{ term: 'top', deck: 'atlas' }, { term: 'mine' }, { term: 'site' }],
      }, effect)) no('"playSite": which, or where');
      return [{ op: 'choose-site', area: 'adjacent-rubble' }, { op: 'play-top-site', site: 'chosen' }];
    case 'strike': {
      const { amount: rolled, ...rest } = effect;
      if (!magic && rolled === undefined && is({ op: 'strike', what: effect.what ?? null }, effect) && !is([{ term: 'target' }], effect.what)) {
        return [{ op: 'strike', striker: 'source', recipients: group(effect.what, 'strike', targeted, magic) }];
      }
      if (magic || targeted !== 'unit' || !is({ op: 'strike', what: [{ term: 'target' }] }, rest)) no('strike: whom');
      const found: Record<string, JsonValue> = {};
      if (rolled !== undefined && !matches({ quantity: 'dieRoll', sides: '$sides' }, rolled, found)) no('strike: for how much');
      return [{ op: 'strike', striker: 'source', recipients: 'target', ...(rolled === undefined ? {} : { die: amount(found.sides, 'die') }) }];
    }
    case 'loseKw':
      if (magic || !is([{ term: 'kw', kw: 'ward' }, { term: 'nearby' }], effect.recipients) || !is({ op: 'loseKw', kw: 'ward', recipients: effect.recipients! }, effect)) {
        no('"loseKw": what, or whose');
      }
      return [{ op: 'break-wards-nearby' }];
    case 'teleport':
      if (!magic && is({ op: 'teleport', to: [{ term: 'here', not: true }, { term: 'nearby' }] }, effect)) return [{ op: 'teleport-source', to: 'nearby' }];
      if (magic || targeted !== 'unit' || !is({ op: 'teleport', to: [{ term: 'here' }], recipients: [{ term: 'target' }] }, effect)) no('teleport: whom, or where');
      return [{ op: 'teleport', recipients: 'target', destination: 'source' }];
    case 'drag': {
      const found: Record<string, JsonValue> = {};
      // Units near a site are looked for on the surface, so that term asks for nothing more. The pull is one square.
      const near = [{ term: 'n', n: 1 }, { term: 'adjacent', of: [{ term: 'target' }] }, { term: 'region', r: 'surface' }];
      const kind = ['unit', 'minion'].find((term) => matches({ op: 'drag', to: [{ term: 'target' }], recipients: [...near, { term }] }, effect, found));
      if (!magic || targeted !== 'site' || kind === undefined) no('drag: whom, or where');
      return [
        { op: 'choose-unit', relation: 'adjacent', from: 'target', ...(kind === 'minion' ? { kind } : {}) },
        { op: 'pull', recipients: 'chosen', toward: 'target', through: 'region' },
      ];
    }
    case 'move': {
      if (!magic && is({ op: 'move', n: 1 }, effect)) return [{ op: 'step', recipients: 'source', within: 'anywhere', layer: 'any' }];
      if (!magic && targeted === 'unit' && is({ op: 'move', by: 'flying', to: [{ term: 'target' }] }, effect)) {
        return [{ op: 'step', recipients: 'source', within: 'fly-to-target', layer: 'any' }];
      }
      if (!magic && targeted === 'unit' && is({ op: 'move', n: 1, away: [{ term: 'self' }], recipients: [{ term: 'target' }] }, effect)) {
        return [{ op: 'step', recipients: 'target', within: 'away-from-source', layer: 'any' }];
      }
      const lured: Record<string, JsonValue> = {};
      if (!magic && matches({ op: 'move', n: 1, to: [{ term: 'here' }], recipients: '$who' }, effect, lured) && picked(lured.who)) {
        return [chosen(lured.who, 'move', magic), { op: 'step', recipients: 'chosen', within: 'onto-source', layer: 'same' }];
      }
      // The engine takes this only from a site as it enters. A unit that can dive or surface keeps its layer: the card's own
      // ruling says so, but it is still a provisional reading.
      if (!magic && targeted === 'unit' && is({ op: 'move', n: 1, toward: [{ term: 'here' }], recipients: [{ term: 'target' }] }, effect)) {
        // From beside a minion, closer can only be its own square.
        return [{ op: 'step', recipients: 'target', within: before.beside ? 'onto-source' : 'closer-to-source', layer: 'same' }];
      }
      if (targeted !== 'unit' || !is({ op: 'move', n: 1, to: BODY, recipients: [{ term: 'target' }] }, effect)) no('move: whom, or where');
      return [{ op: 'step', recipients: 'target', within: 'body-of-water', layer: 'same' }];
    }
    case 'surface':
      // Where the minion must be is also what the engine asks of it.
      if (magic || !is({ op: 'surface', recipients: [{ term: 'region', r: 'underwater' }, { term: 'self' }] }, effect)) no('surface: whom');
      before.it = 'surfaced';
      return [{ op: 'surface', recipients: 'source' }];
    case 'submerge': {
      only(effect, 'submerge', 'op', 'recipients');
      if (is([{ term: 'target' }], effect.recipients)) {
        return targeted === 'unit' || targeted === 'minion-or-artifact' ? [{ op: 'submerge', recipients: 'target' }] : no('submerge: a target it never picks');
      }
      // What is already below stays there, so everything at a site and everything atop it are the same here.
      const area = (targeted === 'location' || targeted === 'site') && is([THINGS, { term: 'at', of: [{ term: 'target' }] }], effect.recipients) ? 'location'
        : is([THINGS, { term: 'atop', of: [{ term: 'site' }, { term: 'water' }] }], effect.recipients) ? 'realm' : no('submerge: what');
      return [{ op: 'submerge', recipients: { query: { area, kind: 'minion-or-artifact' } } }];
    }
    case 'heal':
      if (is({ op: 'heal', n: effect.n ?? null, ...(effect.recipients === undefined ? {} : { recipients: [{ term: 'opponent' }] }) }, effect)) {
        return [{ op: 'heal', who: whose(effect.recipients, 'heal'), amount: amount(effect.n, 'heal') }];
      }
      // A minion heals no more than its damage, so 99 is all of it.
      if (!is({ op: 'heal', n: 99, recipients: [{ term: 'self' }] }, effect)) no('heal: whom, or how much');
      return [{ op: 'heal-units', recipients: 'source', amount: { damage: 'recipient' } }];
    case 'projectile':
      if (effect.dir !== undefined) no('projectile: a direction outside a repeat');
      return [{ op: 'choose-direction' }, shot(effect)];
    case 'damage': {
      only(effect, 'damage', 'op', 'n', 'recipients');
      if (!magic && is([{ term: 'here' }, { term: 'site' }], effect.recipients)) return [{ op: 'damage-source-site', amount: amount(effect.n, 'damage') }];
      if (is([{ term: 'target' }], effect.recipients)) {
        return targeted === 'unit' ? [{ op: 'damage', amount: amount(effect.n, 'damage'), recipients: 'target' }] : no('damage to a target it never picks');
      }
      return [{ op: 'damage', amount: amount(effect.n, 'damage'), recipients: group(effect.recipients, 'damage', targeted, magic) }];
    }
    case 'draw': {
      only(effect, 'draw', 'op', 'n', 'deck', 'end');
      const count = effect.n === undefined ? 1 : amount(effect.n, 'draw');
      if (effect.deck === undefined) {
        // One step for all of them: the player splits the number between the decks before seeing any card.
        return effect.end === undefined ? [{ op: 'draw-card', ...(count > 1 ? { count } : {}) }] : no('draw from an end of no deck');
      }
      if (effect.deck !== 'atlas' && effect.deck !== 'spellbook') no('draw: which deck');
      if (effect.end !== undefined && effect.end !== 'bottom') no('draw: which end');
      return [{ op: 'draw', count, zone: effect.deck, ...(effect.end ? { from: 'bottom' } : {}) }];
    }
    case 'grantKw': {
      only(effect, 'grant', 'op', 'kw', 'n', 'recipients', 'duration');
      if ((effect.kw === 'stealth' || effect.kw === 'ward') && effect.n === undefined && effect.duration === undefined) {
        // Both are had until something breaks them, so no time is named.
        const op = `give-${effect.kw}`;
        if (effect.kw === 'ward' && !magic && is([{ term: 'here' }, { term: 'site' }], effect.recipients)) return [{ op: 'ward-source-site' }];
        if (picked(effect.recipients)) return [chosen(effect.recipients, 'grant', magic), { op, recipients: 'chosen' }];
        if (targeted === 'unit' && is([{ term: 'target' }], effect.recipients)) return [{ op, recipients: 'target' }];
        return [{ op, recipients: crowd(effect.recipients, 'grant', targeted, magic) }];
      }
      if (!is({ until: 'thisTurn' }, effect.duration)) no('grant: how long');
      if (typeof effect.kw !== 'string' || !MODIFIERS.has(effect.kw)) return no(`grant of ${String(effect.kw)}`);
      if ((effect.kw === 'movement') !== (effect.n !== undefined)) no('grant: its amount');
      const { controller, kind, other, pick, place } = units(effect.recipients, 'grant');
      if (pick !== 1 || controller !== 'allied' || (place !== undefined && place.relation === undefined)) no('grant: who gets it');
      return [
        {
          op: 'choose-unit', relation: place?.relation ?? 'anywhere', alliedOnly: true, ...(kind ? { kind } : {}),
          ...(other ? { excludeSource: true } : {}),
        },
        {
          op: 'grant', recipients: 'chosen', modifier: effect.kw, duration: 'this-turn',
          // A keyword is had or not, which the engine writes as an amount of one.
          amount: effect.n === undefined ? 1 : amount(effect.n, 'grant'),
        },
      ];
    }
    case 'modPower': {
      only(effect, 'modPower', 'op', 'n', 'recipients', 'duration');
      if (!is({ until: 'thisTurn' }, effect.duration)) no('"modPower": how long');
      const more = { op: 'grant', modifier: 'power', duration: 'this-turn', amount: amount(effect.n, 'modPower') };
      // With nobody named it is the unit's own power.
      if (!magic && (effect.recipients === undefined || is([{ term: 'self' }], effect.recipients))) return [{ ...more, recipients: 'source' }];
      if (targeted === 'unit' && is([{ term: 'target' }], effect.recipients)) return [{ ...more, recipients: 'target' }];
      const choice = chosen(effect.recipients, '"modPower"', magic);
      return [choice, { ...more, recipients: 'chosen' }];
    }
    default: return no(`"${label(effect)}"`);
  }
}

/** A declared target. */
function selection(target: JsonValue, magic = false): Json {
  if (!Array.isArray(target) || target.length !== 1) return no('target: more than one choice of kinds');
  if (is([THINGS], target[0])) return { kind: 'minion-or-artifact', relation: 'anywhere' };
  const found: Record<string, JsonValue> = {};
  const near = [{ term: 'nearby', of: [{ term: 'ally' }, { term: 'sub', type: '$type' }] }, { term: 'nearby', of: [{ term: 'caster' }] }];
  if (Array.isArray(target[0]) && matches([{ anyOf: near }, { term: 'location' }], target[0], found)) {
    // An ally could also be an avatar, but one with a subtype is refused as a card.
    const subtype = SUBTYPES[String(found.type)] ?? no(`target: near a ${String(found.type)}`);
    return { kind: 'location', relation: 'nearby', orNear: { kind: 'minion', controller: 'allied', subtype } };
  }
  if (magic && is([...BROKEN, { term: 'nearby', of: [{ term: 'caster' }] }], target[0])) {
    return { kind: 'minion-or-artifact', relation: 'nearby', disabled: true };
  }
  const wanted = terms(target[0], 'target');
  // Without "of" the notation measures from the card itself. A spell is measured from its caster.
  if (magic && is([{ term: 'nearby', of: [{ term: 'caster' }] }, { term: 'unit' }], wanted)) return { kind: 'unit', relation: 'nearby' };
  if (matches([{ term: 'within', n: '$n', of: [{ term: 'caster' }] }, { term: 'location' }], wanted, found)) {
    return { kind: 'location', relation: { measured: amount(found.n, 'target distance') } };
  }
  if (!magic && matches([{ term: 'within', n: '$n' }, { term: 'location' }], wanted, found)) {
    return { kind: 'location', relation: { measured: amount(found.n, 'target distance') } };
  }
  if (!magic && is([{ term: 'adjacent' }, { term: 'location' }], wanted)) return { kind: 'location', relation: 'adjacent' };
  if (wanted.length === 2 && wanted.some((term) => is({ term: 'site' }, term))) {
    const where = wanted.find((term) => !is({ term: 'site' }, term));
    if (is({ term: 'nearby' }, where) || is({ term: 'adjacent' }, where)) return { kind: 'site', relation: where!.term! };
    if (is({ term: 'water' }, where)) return { kind: 'site', relation: 'anywhere', terrain: 'water' };
  }
  const weaker = { term: 'power', op: 'lt', n: { quantity: 'power' } };
  if (wanted.some((term) => is(weaker, term))) {
    const rest = selection([wanted.filter((term) => !is(weaker, term))]);
    return rest.unitKind === 'minion' ? { ...rest, power: 'less-than-source' } : no('target: whose power');
  }
  if (!magic && wanted.length === 2 && wanted.some((term) => is({ term: 'nearby' }, term)) && wanted.some((term) => is({ term: 'location' }, term))) {
    return { kind: 'location', relation: 'nearby' };
  }
  if (wanted.some((term) => term.term === 'sub')) {
    const { rest, subtype } = typed(wanted, 'target');
    return { ...selection([rest], magic), subtype };
  }
  const { controller, kind, other, pick, place } = units(magic ? wanted.map(fromCaster) : wanted, 'target');
  if (pick !== undefined) no('target: whose unit it is');
  const relation = place?.area === 'source-body-of-water' ? 'source-body-of-water' : is({ area: 'source' }, place) ? 'here' : place ? place.relation ?? no('target: where it is') : 'anywhere';
  return {
    kind: 'unit', relation, ...(kind ? { unitKind: kind } : {}), ...(controller ? { controller } : {}), ...(other ? { excludeSource: true } : {}),
  };
}

/** A minion strikes the unit its player may pick, and itself when none is picked. */
function strikeOrSelf(card: VerifiedCard, target: JsonValue | undefined, effects: readonly JsonValue[]): Json | undefined {
  const strike = (term: string): Json => ({ op: 'strike', what: [{ term }] });
  if (card.type !== 'minion' || target === undefined || !is([{
    control: 'if', condition: { cond: 'exists', of: [{ term: 'target' }] }, effects: [strike('target')], else: [strike('self')],
  }], effects as JsonValue[])) return undefined;
  if (!Array.isArray(target) || target.length !== 1) return no('target: more than one choice of kinds');
  const wanted = terms(target[0], 'target');
  if (wanted.filter((term) => is({ term: 'upTo', n: 1 }, term)).length !== 1) no('strike: a target that must be picked');
  const selected = selection([wanted.filter((term) => !is({ term: 'upTo', n: 1 }, term))]);
  if (selected.kind !== 'unit' || selected.controller) no('strike: whom');
  const hit = (declared: boolean): Json[] => [
    { op: 'if', condition: { 'target-declared': declared }, then: 1 }, { op: 'strike', striker: 'source', recipients: declared ? 'target' : 'source' },
  ];
  return { effects: [...hit(true), ...hit(false)], optionalSelection: true, selection: selected };
}

/** Everything of a subtype, anywhere or nearby, for an effect that goes on by itself. */
function kindred(value: JsonValue | undefined, what: string): Json {
  const listed = terms(value, what);
  const kinds = listed.filter((term) => term.term === 'sub');
  const found: Record<string, JsonValue> = {};
  if (kinds.length !== 1 || !matches({ term: 'sub', type: '$type' }, kinds[0]!, found)) no(`${what}: of which subtype`);
  // The subtype already says that they are minions. An avatar that has one is refused as a card.
  const subtype = KINDS[String(found.type)] ?? no(`${what}: every ${String(found.type)}`);
  const rest = listed.filter((term) => term.term !== 'sub');
  const { controller, kind, other, pick, place } = units(rest.some((term) => is({ term: 'unit' }, term) || is({ term: 'minion' }, term)) ? rest : [...rest, { term: 'unit' }], what);
  if (kind === 'avatar' || pick !== undefined || (place !== undefined && !is({ area: 'source', relation: 'nearby' }, place))) no(`${what}: whom`);
  return { ...(place ?? { area: { realm: {} } }), kind: 'minion', subtype, ...(controller ? { controller } : {}), ...(other ? { excludeSource: true } : {}) };
}

/** Every unit a one-time effect touches: of a subtype, in a place, or in the whole realm. */
function crowd(value: JsonValue | undefined, what: string, targeted: string | undefined, magic: boolean): Json {
  const listed = sided(terms(value, what));
  if (listed.some((term) => term.term === 'sub')) return { query: kindred(magic ? listed.map(fromCaster) : listed, what) };
  const { controller, kind, other, pick, place } = units(magic ? listed.map(fromCaster) : listed, what);
  if (pick !== undefined) no(`${what}: a player's pick`);
  if (place !== undefined) return group(listed, what, targeted, magic);
  // A spell is no unit, so it has no "other" to leave out.
  if (kind !== 'minion' || (magic && other)) no(`${what}: everyone in the realm`);
  return { query: { area: { realm: {} }, kind, ...(controller ? { controller } : {}), ...(other ? { excludeSource: true } : {}) } };
}

/** An ally or an enemy with no kind named is any unit. */
function sided(listed: readonly Json[]): readonly Json[] {
  const has = (...names: string[]): boolean => listed.some((term) => names.includes(String(term.term)));
  return has('ally', 'enemy') && !has('unit', 'minion', 'avatar', 'sub') ? [...listed, { term: 'unit' }] : listed;
}

/** A spell is measured from its caster, which the notation names and the engine takes for granted. */
function fromCaster(term: Json): Json {
  const caster = [{ term: 'caster' }];
  for (const near of ['nearby', 'adjacent']) if (is({ term: near, of: caster }, term)) return { term: near };
  return is({ term: 'at', of: caster }, term) ? { term: 'here' } : term;
}

/** Whether a player picks one of those described. */
function picked(value: JsonValue | undefined): boolean {
  return Array.isArray(value) && value.some((term) => isObject(term) && term.term === 'n');
}

/** Minions of one subtype: the subtype, and the other terms with the word that they are minions. */
function typed(listed: readonly Json[], what: string): Readonly<{ rest: Json[]; subtype: string }> {
  const kinds = listed.filter((term) => term.term === 'sub');
  const found: Record<string, JsonValue> = {};
  if (kinds.length !== 1 || !matches({ term: 'sub', type: '$type' }, kinds[0]!, found)) no(`${what}: of which subtype`);
  const subtype = KINDS[String(found.type)] ?? no(`${what}: a ${String(found.type)}`);
  const plain = listed.filter((term) => term.term !== 'sub' && !is({ term: 'unit' }, term) && !is({ term: 'minion' }, term));
  return { rest: [...plain, { term: 'minion' }], subtype };
}

/** One unit that a player picks as the ability happens. A spell measures from its caster. */
function chosen(value: JsonValue | undefined, what: string, magic: boolean): Json {
  const listed = sided(terms(value, what));
  const kin = listed.some((term) => term.term === 'sub') ? typed(listed, what) : undefined;
  const all = kin?.rest ?? listed;
  const { controller, kind, other, pick, place } = units(magic ? all.map(fromCaster) : all, what);
  const relation = place === undefined ? 'anywhere' : is({ area: 'source' }, place) ? 'here' : place.area === 'source' ? place.relation! : no(`${what}: who gets it`);
  // A spell is no unit, so it has no "other" to leave out.
  if (pick !== 1 || controller === 'enemy' || (magic && other)) no(`${what}: who gets it`);
  return {
    op: 'choose-unit', relation, ...(controller ? { alliedOnly: true } : {}), ...(kind ? { kind } : {}), ...(other ? { excludeSource: true } : {}),
    ...(kin ? { subtype: kin.subtype } : {}),
  };
}

/** The player a life total belongs to. With nobody named it is the card's own player. */
function whose(value: JsonValue | undefined, what: string): string {
  if (value === undefined || is([{ term: 'you' }], value)) return 'controller';
  return is([{ term: 'opponent' }], value) ? 'opponent' : no(`${what}: whose`);
}

/** Whom something that goes on all the time is about. */
function standing(card: VerifiedCard, value: JsonValue | undefined, what: string): string | Json {
  if (value === undefined || is([{ term: 'self' }], value)) return ['minion', 'avatar'].includes(card.type) ? 'self' : no(`${what}: whom`);
  if (is([{ term: 'bearer' }], value)) return card.type === 'artifact' ? 'bearer' : no(`${what}: whom`);
  const listed = sided(terms(value, what));
  const kin = listed.some((term) => term.term === 'sub') ? typed(listed, what) : undefined;
  const { controller, kind, other, pick, place } = units(kin?.rest ?? listed, what);
  if (pick !== undefined || place?.area === 'location' || (other && card.type !== 'minion')) no(`${what}: whom`);
  // At a site is atop it or below it.
  const where = place === undefined ? { area: { realm: {} } }
    : is({ area: 'source' }, place) ? { area: 'source', relation: card.type === 'site' ? 'source-site' : 'here' } : place;
  return {
    ...where, ...(kind ? { kind } : {}), ...(kin ? { subtype: kin.subtype } : {}), ...(controller ? { controller } : {}), ...(other ? { excludeSource: true } : {}),
  };
}

/** Minions that something is taken from all the time. */
function deprived(card: VerifiedCard, value: JsonValue | undefined, what: string, mark = false): Json {
  const atop = { term: 'atop', of: [{ term: 'nearby' }, { term: 'site' }] };
  // A site is on the surface, so what is near it there is atop the sites near it.
  const listed = terms(value, what).map((term) => (card.type === 'site' && is(atop, term) ? { term: 'nearby' } : term));
  const who = standing(card, listed, what);
  if (!isObject(who)) return no(`${what}: whom`);
  // No Avatar can have Stealth or a Ward in the engine, so a word for any unit asks for nothing more there.
  if (mark && who.kind === undefined) return { ...who, kind: 'minion' };
  return who.kind === 'minion' ? who : no(`${what}: an Avatar among them`);
}

/** What takes something away from other cards all the time, or nothing if it is another kind of effect. */
function taken(card: VerifiedCard, effect: JsonValue): Json | undefined {
  const found: Record<string, JsonValue> = {};
  for (const [op, how] of [['silence', 'silenced'], ['disable', 'disabled'], ['loseAbility', 'silenced']] as const) {
    if (!matches({ op, recipients: '$who' }, effect, found)) continue;
    const site = { term: 'site' };
    for (const [who, sites] of [
      [[{ term: 'here' }, site], 'source'], [[{ term: 'inDirection', dir: 'forward' }, { term: 'adjacent' }, site], 'ahead-of-source'],
      [[{ term: 'nearby' }, { term: 'other' }, site], 'others-near-source'],
    ] as const) if (is([...who], found.who)) return { op: 'suppress-site', sites, how };
    return op === 'loseAbility' ? undefined : { op: 'suppress', how, recipients: deprived(card, found.who, op) };
  }
  if (matches({ op: 'loseKw', kw: 'stealth', recipients: '$who', permanent: true }, effect, found)) {
    return { op: 'strip-mark', mark: 'stealth', recipients: deprived(card, found.who, 'lost Stealth', true) };
  }
  if (!matches({ op: 'loseKw', kw: '$kw', recipients: '$who' }, effect, found)) return undefined;
  if (found.kw === 'ward') {
    // A Ward is a mark that is gone once it is lost.
    const either = { anyOf: [{ term: 'site' }, { term: 'unit' }] };
    const listed = Array.isArray(found.who) && found.who.every(isObject) ? found.who : no('lost Wards: whose');
    const sites = listed.some((term) => is(either, term));
    const who = deprived(card, listed.map((term) => (is(either, term) ? { term: 'unit' } : term)), 'lost Wards', true);
    return { op: 'strip-mark', mark: 'ward', ...(sites ? { sites: true } : {}), recipients: who };
  }
  return ['airborne', 'charge', 'stealth'].includes(String(found.kw))
    ? { op: 'lose-keyword', keyword: found.kw!, recipients: deprived(card, found.who, 'lost keyword', found.kw === 'stealth') } : undefined;
}

/** A run of thresholds, one letter for each. */
function letters(value: JsonValue | undefined): string[] {
  const all = typeof value === 'string' && value.length > 0 ? [...value].map((letter) => LETTERS[letter]) : [];
  const known = all.filter((element) => element !== undefined);
  return known.length > 0 && known.length === all.length ? known : no('thresholds: which');
}

/** Mana, thresholds and prices that are there all the time, or nothing if it is another kind of effect. */
function economy(card: VerifiedCard, effect: JsonValue): Json | undefined {
  const found: Record<string, JsonValue> = {};
  if (isObject(effect) && effect.op === 'provide') {
    const { recipients, ...rest } = effect;
    const own = recipients === undefined || is([{ term: 'controller', of: [{ term: 'self' }] }], recipients);
    const given = (): Json | undefined => {
      if (matches({ op: 'provide', r: 'mana', v: '$v' }, rest, found)) return { mana: amount(Number(found.v), 'mana') };
      if (matches({ op: 'provide', r: 'threshold', v: '$v' }, rest, found)) return { elements: letters(found.v) };
      return undefined;
    };
    if (own && matches({ op: 'provide', r: 'mana', n: '$n', per: { quantity: 'count', of: '$who' } }, rest, found)) {
      return { op: 'provide', mana: amount(found.n, 'mana'), per: { count: standing(card, found.who, 'mana') } };
    }
    const what = given() ?? no('"provide": what');
    // A site already gives its own controller its mana and its thresholds.
    if (own && card.type !== 'site') return { op: 'provide', ...what };
    if (card.type !== 'site' || !is([{ term: 'player' }], recipients)) return no('"provide": for whom');
    const printed = Array.isArray(card.stats.elements) ? card.stats.elements.map((element) => String(element).toLowerCase()).sort() : [];
    const same = Array.isArray(what.elements) ? JSON.stringify([...what.elements].sort()) === JSON.stringify(printed) : what.mana === 1;
    return same ? { op: 'provide', ...what, opponent: true } : no('"provide": other than the site itself gives');
  }
  if (!matches({ op: 'modCost', n: '$n', recipients: '$who' }, effect, found) || typeof found.n !== 'number') return undefined;
  const size = amount(Math.abs(found.n), 'cost');
  const part: { kind?: string; rarity?: string; to?: string } = {};
  for (const term of terms(found.who!, 'cost')) {
    if (part.kind === undefined && (is({ term: 'minion' }, term) || is({ term: 'spell' }, term))) part.kind = String(term.term);
    else if (part.rarity === undefined && is({ term: 'rarity', r: term.r ?? null }, term) && RARITIES.includes(String(term.r))) part.rarity = String(term.r);
    else if (part.to === undefined && is({ term: 'castTo', place: [{ term: 'self' }] }, term)) part.to = 'source';
    else if (part.to === undefined && is({ term: 'castTo', place: [{ term: 'nearby' }, { term: 'site' }] }, term)) part.to = 'near-source';
    else no(`cost: selector ${String(term.term)}`);
  }
  if (part.kind === undefined) return no('cost: of what');
  return {
    op: 'change-costs', cards: { kind: part.kind, ...(part.rarity ? { rarity: part.rarity } : {}) },
    [found.n < 0 ? 'less' : 'more']: size, ...(part.to ? { to: part.to } : {}),
  };
}

/** Other ways to move that are there all the time, or nothing if it is another kind of effect. */
function ways(card: VerifiedCard, effect: JsonValue): Json | undefined {
  const empty = [{ term: 'occupied', by: [{ term: 'other' }, { term: 'unit' }], not: true }, { term: 'land' }, { term: 'site' }];
  if (card.type === 'minion') {
    for (const [free, between] of [
      [{ where: [{ term: 'location' }, { term: 'water' }] }, 'water'], [{ where: empty }, 'empty-land'], [{ dir: 'sideways' }, 'sideways'],
    ] as const) if (is({ op: 'freeMove', ...free } as Json, effect)) return { op: 'free-steps', between, recipients: 'self' };
  }
  const found: Record<string, JsonValue> = {};
  if (card.type !== 'aura' && matches({ op: 'connectEdges', edge: 'topBottom', movers: '$who' }, effect, found)) {
    return { op: 'joined-edges', edges: 'top-bottom', recipients: standing(card, found.who, 'joined edges') };
  }
  if (card.type === 'site' && is({ op: 'connect', to: [{ term: 'void' }], movers: [{ term: 'unit' }] }, effect)) return { op: 'linked-to-void' };
  return undefined;
}

/** Sites that units cross between as if they were adjacent, for a turn. */
function joined(card: VerifiedCard, shell: Json, effects: readonly JsonValue[]): Json | undefined {
  if (card.type !== 'magic' || !is({ kind: 'spell' }, shell)) return undefined;
  const turn = { until: 'thisTurn' };
  const site = { term: 'site' };
  const one = { term: 'n', n: 1 };
  const program = (selected: Json, ...ops: readonly Json[]): Json =>
    ({ effectProgram: { selection: { kind: 'site', relation: 'anywhere', ...selected }, effects: ops } });
  if (is([{ op: 'connect', among: [{ term: 'n', n: 2 }, site], movers: [{ term: 'unit' }], duration: turn }], effects as JsonValue[])) {
    return program({}, { op: 'choose-site', area: 'other-than-target' }, { op: 'link-sites', sites: 'target-and-chosen' });
  }
  for (const terrain of ['water', 'land']) {
    const ground = [site, { term: terrain }];
    const among = [{ term: 'connected', via: ground, of: [one, ...ground] }, site];
    if (is([{ op: 'connect', among, movers: [{ term: 'ally' }, { term: 'unit' }], duration: turn }], effects as JsonValue[])) {
      // The engine can ask for water, but not for land. A pick off the land then connects nothing.
      return program(terrain === 'water' ? { terrain } : {}, { op: 'link-sites', sites: terrain, controller: 'allied' });
    }
  }
  return undefined;
}

/** What a unit's power may grow with, as the engine counts it. Adjacent and nearby take in the unit's own site. */
function counted(of: JsonValue): Json | undefined {
  const site = { term: 'site' };
  const found: Record<string, JsonValue> = {};
  for (const relation of ['adjacent', 'nearby']) {
    if (is([{ term: relation }, site], of)) return { sourceSites: { relation } };
    if (matches([{ term: 'element', e: '$e' }, { term: relation }, site], of, found) && ELEMENTS.includes(String(found.e))) {
      return { sourceSites: { relation, element: found.e! } };
    }
  }
  if (is([{ term: 'kw', kw: 'ward' }], of)) return { wards: 'realm' };
  return is([{ term: 'same', prop: 'row' }, { term: 'void' }], of) ? { voids: 'source-row' } : undefined;
}

/** What "can't" says all the time, or nothing if it is another kind of "can't". */
function forbidden(card: VerifiedCard, effect: JsonValue): Json | undefined {
  const found: Record<string, JsonValue> = {};
  const cannot = (act: string, recipients: string | Json): Json => ({ op: 'cannot', act, recipients });
  /** The units it is about, if the effect is this one. */
  const about = (shape: Json): { who: JsonValue | undefined } | undefined => {
    delete found.who;
    if (is(shape, effect)) return { who: undefined };
    return matches({ ...shape, recipients: '$who' }, effect, found) ? { who: found.who } : undefined;
  };
  const near = [{ term: 'location' }, { term: 'nearby' }];
  const unattacked = about({ op: 'cantBe', act: 'attacked' });
  if (unattacked) {
    if (is(near, unattacked.who)) return { op: 'sites-cannot', act: 'be-attacked', sites: 'near-source' };
    if (card.type === 'site' && unattacked.who === undefined) return { op: 'sites-cannot', act: 'be-attacked', sites: 'source' };
    return cannot('be-attacked', standing(card, unattacked.who, 'attacks'));
  }
  const undefended = about({ op: 'cantBe', act: 'defended' });
  if (undefended) {
    if (card.type === 'minion' && is([{ term: 'attackedBy', who: [{ term: 'self' }] }, { term: 'unit' }], undefended.who)) return cannot('targets-be-defended', 'self');
    return cannot('be-defended', standing(card, undefended.who, 'defenses'));
  }
  const alone = about({ op: 'cant', act: 'defendAlone' });
  if (alone) {
    return cannot('defend-alone', standing(card, alone.who, 'lone defenders'));
  }
  const resting = about({ op: 'cant', act: 'untap' });
  if (resting) return cannot('untap', standing(card, resting.who, 'untapping'));
  const unhit = about({ op: 'cantBe', act: 'hitByProjectile' });
  if (unhit) return cannot('be-hit-by-projectiles', standing(card, unhit.who, 'projectiles'));
  for (const act of ['targeted', 'damaged']) {
    const unmoved = about({ op: 'cantBe', act, by: [{ term: 'magic' }] });
    if (unmoved) return cannot(`be-${act}-by-magic`, standing(card, unmoved.who, 'magic'));
  }
  // Those that start in the place can't move themselves out of it.
  if (matches({ op: 'cant', act: 'leave', at: near, recipients: '$who' }, effect, found)) {
    const who = standing(card, found.who, 'leaving');
    return isObject(who) && is({ area: 'source', relation: 'nearby' }, { area: who.area!, relation: who.relation ?? null }) ? cannot('leave', who) : no('leaving: another place');
  }
  if (card.type === 'site') {
    const crossing = (who: JsonValue): Json => ({ op: 'cant', act: 'traverse', what: [{ term: 'border', side: 'forward' }], recipients: who });
    const [grounded, unit] = [{ term: 'grounded' }, { term: 'unit' }];
    for (const [side, controller] of [[[], 'any'], [[{ term: 'enemy' }], 'enemy'], [[{ term: 'ally' }], 'allied']] as const) {
      if (is(crossing([...side, grounded, unit]), effect)) return { op: 'no-crossing', border: 'ahead-of-source', controller };
    }
  }
  const inward = { op: 'cant', act: 'move', at: [{ term: 'here' }], recipients: [{ term: 'enemy' }, { term: 'grounded' }, { term: 'unit' }] };
  if (card.type === 'artifact' && is(inward, effect)) return { op: 'no-crossing', border: 'into-source', controller: 'enemy' };
  return undefined;
}

const DIED_THEN = { cond: 'history', what: 'dies', period: 'opponentsLastTurn', of: [{ term: 'ally' }, { term: 'unit' }] };
const BACK_ROW = { cond: 'exists', of: [{ term: 'backRow' }, { term: 'self' }] };
// Royalty is a list that the publisher keeps, not something a card prints, so a row lists its cards.
const NONE_OF_THEM = { cond: 'exists', of: [{ term: 'nearby' }, { anyOf: '$names' }], not: true };

/** A condition that the engine checks for a minion, or for an artifact where the two differ. */
function onlyWhile(card: VerifiedCard, condition: JsonValue, ids: CardIds): JsonValue | undefined {
  const found: Record<string, JsonValue> = {};
  const exists = (of: JsonValue, not = false): Json => ({ cond: 'exists', of, ...(not ? { not: true } : {}) });
  if (card.type === 'artifact' && is(exists([{ term: 'bearer' }, { term: 'minion' }]), condition)) return 'bearer-is-minion';
  if (card.type !== 'minion' && card.type !== 'artifact') return undefined;
  if (is(exists([{ term: 'enemy' }, { term: 'here' }, { term: 'unit' }], true), condition)) return 'no-enemy-here';
  if (card.type !== 'minion') return undefined;
  if (is({ cond: 'turnOf', who: [{ term: 'opponent' }] }, condition)) return 'enemy-turn';
  if (is({ cond: 'history', what: 'losesLife', period: 'thisTurn', of: [{ term: 'you' }] }, condition)) return 'lost-life-this-turn';
  if (is(DIED_THEN, condition)) return 'ally-died-last-enemy-turn';
  if (is(exists([{ term: 'furthestForward', of: [{ term: 'ally' }, { term: 'unit' }], alone: true }, { term: 'self' }]), condition)) return 'alone-furthest-forward';
  if (is(exists([{ term: 'adjacent' }, { term: 'ally' }, { term: 'kw', kw: 'ward' }], true), condition)) return 'no-allied-ward-adjacent';
  if (matches(exists([{ term: 'name', name: '$name' }, { term: 'zone', z: 'cemetery' }]), condition, found)) return { 'any-cemetery-has': cardId(found.name, ids) };
  if ([[NONE_OF_THEM, BACK_ROW], [BACK_ROW, NONE_OF_THEM]].some((all) => matches({ all }, condition, found))) {
    const names = terms(found.names!, 'who must be away').map((term) => (is({ term: 'cardId', id: term.id ?? null }, term) && typeof term.id === 'string' ? term.id : no('who must be away')));
    return { 'own-back-row-away-from': names.sort() };
  }
  return undefined;
}

/** What goes on without anyone doing anything. */
function continuous(card: VerifiedCard, condition: JsonValue | undefined, effects: readonly JsonValue[], ids: CardIds): Json {
  const self = [{ term: 'self' }];
  if (condition !== undefined) {
    // Disabled while it is not somewhere: the engine knows that as being bound to that terrain.
    for (const [terrain, fact] of [['land', 'landbound'], ['water', 'waterbound']] as const) {
      if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'at', of: [{ term: terrain }] }, ...self], not: true }, condition)
        && is([{ op: 'disable' }], effects as JsonValue[])) return { [fact]: true };
    }
    // It is the attacked or defending minion itself that doesn't strike back. The engine knows when that is.
    if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'defending' }, ...self] }, condition)
      && is([{ op: 'cant', act: 'strikeBack' }], effects as JsonValue[])) {
      return { staticProgram: { effects: [{ op: 'cannot', act: 'strike-back', recipients: 'self' }] } };
    }
    if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'kw', kw: 'stealth' }, ...self] }, condition)
      && is([{ op: 'grantKw', kw: 'lethal' }], effects as JsonValue[])) {
      return { staticProgram: { condition: 'source-has-stealth', effects: [{ op: 'grant-keyword', keyword: 'lethal', recipients: 'self' }] } };
    }
    if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'kw', kw: 'ward' }, ...self] }, condition)) {
      return { staticProgram: { condition: 'source-has-ward', effects: effects.map((effect) => {
        const found: Record<string, JsonValue> = {};
        if (matches({ op: 'grantKw', kw: '$kw' }, effect, found) && LASTING.has(String(found.kw))) return { op: 'grant-keyword', keyword: found.kw!, recipients: 'self' };
        return matches({ op: 'modPower', n: '$n' }, effect, found) ? { op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self' } : no('its condition');
      }) } };
    }
    const buried = (what: Json): Json => ({ cond: 'exists', of: [{ term: 'mine' }, what, { term: 'zone', z: 'cemetery' }] });
    const [site, bear] = [buried({ term: 'site' }), buried({ term: 'word', word: 'bear' })];
    if (card.type === 'minion' && [[site, bear], [bear, site]].some((any) => is({ any }, condition))
      && is([{ op: 'grantKw', kw: 'charge' }], effects as JsonValue[])) {
      return { staticProgram: { condition: 'cemetery-has-site-or-bear', effects: [{ op: 'grant-keyword', keyword: 'charge', recipients: 'self' }] } };
    }
    // It reaches whoever stands right above, and only from below a site is there anyone.
    if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'region', r: 'underground' }, ...self] }, condition)
      && is([{ op: 'disable', recipients: [{ term: 'atop' }, { term: 'minion' }] }], effects as JsonValue[])) {
      return { staticProgram: { effects: [{ op: 'suppress', how: 'disabled', recipients: { area: 'above-source', kind: 'minion' } }] } };
    }
    if (card.type === 'minion' && is({ cond: 'exists', of: [{ term: 'adjacent' }, { term: 'ally' }, { term: 'kw', kw: 'spellcaster' }], not: true }, condition)
      && is([{ op: 'disable' }], effects as JsonValue[])) return { disabledUnlessAdjacentAlliedSpellcaster: true };
    const only = onlyWhile(card, condition, ids);
    if (only !== undefined) {
      // With nobody named, it is the minion itself.
      const whole = effects.map((effect) => (card.type === 'minion' && isObject(effect) && ['modPower', 'grantKw'].includes(String(effect.op))
        && effect.recipients === undefined ? { ...effect, recipients: self } : effect));
      const { staticProgram: program, ...others } = continuous(card, undefined, whole, ids);
      // A fact of its own would hold all the time.
      if (!isObject(program) || Object.keys(others).length > 0) return no('a rule that only holds at times');
      return { staticProgram: { condition: only, ...program } };
    }
    return no('its condition');
  }
  // All four edges are two facts for the engine.
  if (card.type === 'minion' && is([{ op: 'connectEdges', edge: 'all', movers: self }], effects as JsonValue[])) {
    return { connectsSides: true, connectsTopBottom: true };
  }
  // Coming up and going down are one act to the engine.
  const kept: Record<string, JsonValue> = {};
  if (effects.length === 2 && matches({ op: 'cant', act: 'submerge', recipients: '$who' }, effects[0]!, kept)
    && is({ op: 'cant', act: 'surface', recipients: [...terms(kept.who!, 'levels'), { term: 'region', r: 'underwater' }] }, effects[1])) {
    return { staticProgram: { effects: [{ op: 'cannot', act: 'submerge-or-surface', recipients: standing(card, kept.who, 'levels') }] } };
  }
  const facts: Record<string, JsonValue> = {};
  const program: Json[] = [];
  for (const effect of effects) {
    const water = [{ term: 'site' }, { term: 'water' }];
    const land = [{ term: 'site' }, { term: 'land' }];
    const found: Record<string, JsonValue> = {};
    if (card.type === 'minion' && matches({
      op: 'modPower', n: '$n', per: { quantity: 'count', of: [{ term: 'connected', via: water }, ...water] },
    }, effect, found)) {
      program.push({ op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self', per: { bodyOfWater: 'source' } });
    } else if (card.type === 'minion' && matches({
      op: 'modPower', n: '$n', per: { quantity: 'count', of: [{ term: 'connected', via: land }, ...land] },
    }, effect, found)) {
      program.push({ op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self', per: { connectedLand: 'source' } });
    } else if (['minion', 'avatar'].includes(card.type) && matches({ op: 'modPower', n: '$n', per: { quantity: 'count', of: '$what' } }, effect, found)
      && counted(found.what!) !== undefined) {
      program.push({ op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self', per: counted(found.what!)! });
    } else if (card.type !== 'aura' && !is([{ term: 'bearer' }], isObject(effect) ? effect.recipients : undefined)
      && matches({ op: 'modPower', n: '$n', recipients: '$who' }, effect, found)) {
      const sign = typeof found.n === 'number' && found.n < 0 ? -1 : 1;
      const who = standing(card, found.who, 'power');
      const size = amount(typeof found.n === 'number' ? sign * found.n : found.n, 'power');
      program.push(sign < 0 && isObject(who)
        ? { op: 'lose-power', amount: size, recipients: deprived(card, found.who, 'power') } : { op: 'mod-power', amount: sign * size, recipients: who });
    } else if (card.type === 'minion' && matches({
      op: 'grantKw', kw: '$kw', recipients: [{ anyOf: [{ term: 'sub', type: '$one' }, { term: 'sub', type: '$two' }] }, { term: 'nearby' }, { term: 'other' }],
    }, effect, found) && LASTING.has(String(found.kw))) {
      const near = [{ term: 'nearby' }, { term: 'other' }];
      const orSubtype = SUBTYPES[String(found.two)] ?? no(`grant: every ${String(found.two)}`);
      program.push({ op: 'grant-keyword', keyword: found.kw!, recipients: { ...kindred([{ term: 'sub', type: found.one! }, ...near], 'grant'), orSubtype } });
    } else if (card.type !== 'minion' && card.type !== 'aura' && matches({ op: 'grantKw', kw: 'burrowing', recipients: '$who', whileSummoned: true }, effect, found)) {
      program.push({ op: 'grant-keyword', keyword: 'burrowing', recipients: standing(card, found.who, 'grant'), whileSummoned: true });
    } else if (card.type !== 'aura' && matches({ op: 'grantKw', kw: '$kw', recipients: '$who' }, effect, found) && GRANTED.has(String(found.kw))
      && !(card.type === 'minion' && found.kw === 'spellcaster')) {
      program.push({ op: 'grant-keyword', keyword: found.kw!, recipients: standing(card, found.who, 'grant') });
    } else if (card.type !== 'aura' && matches({ op: 'grantKw', kw: 'ranged', n: '$n', recipients: '$who' }, effect, found)) {
      program.push({ op: 'grant-ranged', steps: amount(found.n, 'reach'), recipients: standing(card, found.who, 'grant') });
    } else if (card.type !== 'aura' && matches({ op: 'grantKw', kw: 'movement', n: '$n', recipients: '$who' }, effect, found)) {
      program.push({ op: 'mod-movement', amount: amount(found.n, 'movement'), recipients: standing(card, found.who, 'grant') });
    } else if (matches({ op: 'setPower', n: 0, recipients: '$who' }, effect, found)) {
      program.push({ op: 'no-power', recipients: standing(card, found.who, 'power') });
    } else if (card.type === 'minion' && matches({
      op: 'modPower', n: '$n', per: { quantity: 'count', of: [{ term: 'mine' }, { term: 'sub', type: '$type' }, { term: 'zone', z: 'cemetery' }] },
    }, effect, found)) {
      const subtype = SUBTYPES[String(found.type)] ?? no(`power: for each dead ${String(found.type)}`);
      program.push({ op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self', per: { cemetery: { subtype } } });
    } else if (card.type === 'minion' && matches({
      op: 'modPower', n: '$n', per: { quantity: 'count', of: [{ term: 'name', name: '$name' }, { term: 'mine' }, { term: 'zone', z: 'cemetery' }] },
    }, effect, found)) {
      program.push({ op: 'mod-power', amount: amount(found.n, 'power'), recipients: 'self', per: { cemetery: { cardId: cardId(found.name, ids) } } });
    } else if (card.type === 'artifact' && matches({ op: 'modPower', n: '$n', recipients: [{ term: 'bearer' }] }, effect, found)) {
      facts.bearerPowerBonus = amount(found.n, 'power');
    } else if (card.type === 'artifact' && matches({ op: 'grantKw', kw: 'spellcaster', e: '$e', recipients: [{ term: 'bearer' }] }, effect, found)
      && ELEMENTS.includes(String(found.e))) {
      facts.bearerSpellcasterElements = [found.e!];
    } else if (card.type === 'minion' && matches({ op: 'gainControl', recipients: '$who' }, effect, found)) {
      program.push({ op: 'gain-control', recipients: kindred(found.who, 'control') });
    } else if (card.type === 'minion' && is({ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'here' }, { term: 'site' }] }, effect)) {
      program.push({ op: 'flood', site: 'source' });
    } else if (card.type === 'site' && is({ op: 'allow', act: 'playSite', at: [{ term: 'corner' }] }, effect)) {
      facts.playProgram = { allow: [{ at: 'realm-corner' }] };
    } else if (card.type === 'minion' && is({
      op: 'cant', act: 'move', at: [{ term: 'inDirection', dir: 'sideways', not: true }, { term: 'location' }],
    }, effect)) facts.movesOnlySideways = true;
    else if (card.type === 'aura' && is({ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'affected' }, { term: 'site' }] }, effect)) {
      facts.affectedSitesAreFlooded = true;
    }
    else if (card.type === 'minion' && is({ op: 'allow', act: 'summon', at: [{ term: 'site' }] }, effect)) facts.summonToAnySite = true;
    else if (card.type === 'minion' && is({ op: 'cantBe', act: 'damaged', by: [{ term: 'magic' }] }, effect)) facts.preventsDamageFrom = 'magic';
    else if (card.type === 'minion' && is({ op: 'cantBe', act: 'disabled' }, effect)) facts.cannotBeDisabled = true;
    else if (card.type === 'minion' && is({ op: 'cantBe', act: 'immobilized' }, effect)) facts.cannotBeImmobilized = true;
    else if (card.type === 'minion' && is({ op: 'cantBe', act: 'forciblyMoved' }, effect)) facts.cannotBeForciblyMoved = true;
    else if (card.type === 'minion' && is({ op: 'cantBe', act: 'targeted', by: [{ term: 'magic' }] }, effect)) facts.cannotBeTargetedByMagic = true;
    else if (card.type === 'magic' && matches({ op: 'allow', act: 'cast', what: self, recipients: [{ anyOf: '$kinds' }] }, effect, found)) {
      const kinds = terms(found.kinds!, 'who else casts it').map((term) => {
        const subtype = is({ term: 'sub', type: term.type ?? null }, term) ? SUBTYPES[String(term.type)] : undefined;
        return subtype ?? no('who else casts it');
      });
      if (new Set(kinds).size !== kinds.length) no('who else casts it');
      facts.alsoCastBy = kinds.sort();
    }
    else if (card.type === 'aura' && is({ op: 'silence', recipients: [{ term: 'affected' }, { term: 'minion' }] }, effect)) facts.silenceMinionsAtAffectedSites = true;
    else if (card.type === 'minion' && is({ op: 'connectEdges', edge: 'topBottom', movers: self }, effect)) facts.connectsTopBottom = true;
    else if (card.type === 'minion' && is({
      op: 'connectEdges', edge: 'topBottom', movers: [{ term: 'projectile' }, { term: 'createdBy' }],
    }, effect)) facts.projectilesConnectTopBottom = true;
    else if (card.type === 'aura' && is({
      op: 'disable', recipients: [THINGS, { term: 'atop', of: [{ term: 'affected' }, { term: 'site' }] }],
    }, effect)) facts.disableMinionsAndArtifactsAtopAffectedSites = true;
    else {
      const leave = permitted(card, effect);
      if (leave?.facts && !Object.keys(leave.facts).some((key) => key in facts)) { Object.assign(facts, leave.facts); continue; }
      const rule = leave?.rule ?? (card.type === 'aura' ? undefined : forbidden(card, effect) ?? taken(card, effect) ?? ways(card, effect) ?? economy(card, effect));
      if (!rule) return no(`"${label(effect)}" all the time`);
      program.push(rule);
    }
  }
  if (Object.keys(facts).length + program.length !== effects.length) no('the same thing twice');
  return { ...facts, ...(program.length > 0 ? { staticProgram: { effects: program } } : {}) };
}

const KNIGHTLY = { anyOf: [{ term: 'word', word: 'knight' }, { term: 'word', word: 'sir' }, { term: 'word', word: 'dame' }] };
const KNIGHTS = ['Dame', 'Knight', 'Knights', 'Sir'];
const COVERED = [{ term: 'affected' }, { term: 'site' }];
const HERE = [{ term: 'here' }, { term: 'site' }];

/** Who a minion may carry, where cards may be cast, and by or from where. */
function permitted(card: VerifiedCard, effect: JsonValue): Readonly<{ facts?: Json; rule?: Json }> | undefined {
  const found: Record<string, JsonValue> = {};
  const held = (term: JsonValue): boolean => is({ term: 'occupied', by: [{ term: 'enemy' }, { term: 'unit' }], not: true }, term);
  if (card.type === 'minion') {
    if (matches({ op: 'allow', act: 'carry', what: '$who', n: '$n' }, effect, found)) {
      const listed = terms(found.who!, 'who it carries');
      const weaker = { term: 'power', op: 'lt', n: { quantity: 'power' } };
      const rest = listed.filter((term) => !is(weaker, term));
      const who = is([{ term: 'ally' }, { term: 'unit' }], rest) ? 'ally'
        : is([{ term: 'ally' }, { term: 'minion' }], rest) ? 'allied-minion' : is([{ term: 'minion' }], rest) ? 'minion' : no('who it carries');
      // The notation writes 99 for any number.
      if (found.n !== 1 && found.n !== 99) no('how many it carries');
      return { facts: { mayCarry: { who, ...(found.n === 99 ? { any: true } : {}), ...(rest.length < listed.length ? { weaker: true } : {}) } } };
    }
    if (matches({ op: 'allow', act: 'pickUp', what: [
      { term: 'manaCost', op: 'le', n: '$n' }, { term: 'artifact' }, { term: 'carriedBy', who: [{ term: 'unit' }] },
    ] }, effect, found)) return { facts: { picksUpCarriedArtifactsCosting: amount(found.n, 'what it takes') } };
    if (matches({ op: 'allow', act: 'cast', at: ['$free', { term: 'site' }] }, effect, found) && held(found.free!)) return { facts: { castPlace: 'site-without-enemies' } };
    const lower = [{ term: 'region', r: 'underground' }, { term: 'region', r: 'underwater' }];
    if (is({ op: 'allow', act: 'cast', at: [{ anyOf: lower }, { term: 'location' }] }, effect)) return { facts: { castPlace: 'under-any-site' } };
    if (is({ op: 'restrictCast', to: [{ term: 'occupied', by: [{ term: 'enemy' }, { term: 'unit' }] }, { term: 'ally' }, { term: 'site' }] }, effect)) {
      return { facts: { castPlace: 'own-site-with-enemy' } };
    }
    if (is({ op: 'restrictCast', to: [{ term: 'region', r: 'underground' }, { term: 'location' }] }, effect)) return { facts: { castPlace: 'burrowed' } };
    if (is({ op: 'allow', act: 'cast', from: 'cemetery' }, effect)) return { facts: { castFromCemetery: true } };
    if (is({ op: 'allow', act: 'cast', at: HERE, recipients: [{ term: 'minion' }] }, effect)) return { rule: { op: 'open-sites', sites: 'source' } };
  }
  const self = [{ term: 'self' }];
  if (card.type === 'magic') {
    if (is({ op: 'allow', act: 'cast', what: self, from: 'cemetery', thenBanish: true }, effect)) return { facts: { castFromCemeteryThenBanished: true } };
    // Its caster's own Avatar may cast anything, so only the minions are added.
    if (is({ op: 'allow', act: 'cast', what: self, recipients: [{ term: 'ally' }, { term: 'unit' }] }, effect)) return { facts: { alsoCastBy: ['*'] } };
  }
  if (card.type === 'aura' && is({ op: 'allow', act: 'summon', at: COVERED, recipients: [{ term: 'ally' }, { term: 'minion' }] }, effect)) {
    return { rule: { op: 'open-sites', sites: 'source' } };
  }
  if (card.type === 'site' && is({
    op: 'allow', act: 'cast', at: HERE, recipients: [KNIGHTLY, { term: 'minion' }], by: [{ term: 'player' }], ignoreThreshold: true,
  }, effect)) return { rule: { op: 'open-sites', sites: 'source', anyone: true, cards: { subtype: 'Knight', orNameWords: KNIGHTS }, noThreshold: true } };
  return undefined;
}

/** A card from outside the realm that an ability looks for. Without an owner it may be from either cemetery. */
function sought(value: JsonValue | undefined, ids: CardIds): Readonly<{ cards: Json; from: string }> | undefined {
  if (!Array.isArray(value)) return undefined;
  const rest = [...value];
  const take = (pattern: JsonValue): Json | undefined => {
    const caught: Record<string, JsonValue> = {};
    const index = rest.findIndex((term) => matches(pattern, term, caught));
    if (index < 0) return undefined;
    rest.splice(index, 1);
    return caught;
  };
  const one = take({ term: 'n', n: 1 });
  const zone = take({ term: 'zone', z: '$z' })?.z;
  const mine = take({ term: 'mine' }) !== undefined;
  if (!one || !['cemetery', 'collection', 'hand'].includes(String(zone)) || (zone !== 'cemetery' && !mine)) return undefined;
  const from = zone === 'cemetery' ? (mine ? 'own-cemetery' : 'any-cemetery') : String(zone);
  const kind = ['artifact', 'magic', 'minion'].find((term) => take({ term }) !== undefined);
  const rarity = take({ term: 'rarity', r: '$r' })?.r;
  const name = take({ term: 'name', name: '$name' })?.name;
  const word = take({ term: 'word', word: 'townsfolk' });
  const knightly = take(KNIGHTLY);
  const type = take({ term: 'sub', type: '$type' })?.type;
  const either = take({ anyOf: [{ term: 'sub', type: '$one' }, { term: 'sub', type: '$two' }] });
  if (rest.length > 0) return undefined;
  const kinds: Readonly<Record<string, string>> = kind === 'artifact' ? { armor: 'Armor', weapon: 'Weapon' } : SUBTYPES;
  const subtypes = [type, either?.one, either?.two].filter((each) => each !== undefined)
    .map((each) => kinds[String(each)] ?? no(`a card of kind ${String(each)}`)).sort();
  const words = [...(word ? ['Townsfolk'] : []), ...(knightly ? KNIGHTS : [])];
  return { from, cards: {
    // Only minions have the other kinds and names.
    kind: kind ?? 'minion', ...(name === undefined ? {} : { card: cardId(name, ids) }), ...(rarity === undefined ? {} : { rarity }),
    ...(subtypes.length > 0 ? { subtypes } : {}), ...(words.length > 0 ? { orNameWords: words } : {}),
  } };
}

/** Cards that an ability brings in, or lets its player cast, from outside the realm. */
function fetched(card: VerifiedCard, place: string | undefined, effects: readonly JsonValue[], ids: CardIds): readonly Json[] | undefined {
  if (effects.length !== 1) return undefined;
  const found: Record<string, JsonValue> = {};
  const [only] = effects as [JsonValue];
  const optional = matches([{ control: 'may', effects: ['$then'] }], effects as JsonValue[], found);
  const effect = optional ? found.then! : only;
  const arrival = (at: string, recipients: JsonValue, asked: boolean): readonly Json[] | undefined => {
    const which = sought(recipients, ids);
    return which && ['artifact', 'minion'].includes(String(which.cards.kind))
      ? [{ op: 'choose-card', ...which, ...(asked ? { optional: true } : {}) }, { op: 'bring-in-card', at }] : undefined;
  };
  if (place === 'genesisProgram' && optional) {
    const at = { op: 'cast', free: false, to: [{ term: 'here' }], recipients: '$which' };
    const by = { op: 'cast', free: false, by: [{ term: 'self' }], recipients: '$which', thenBanish: true };
    const here = matches(at, effect, found);
    if (here || (card.type === 'minion' && matches(by, effect, found))) {
      const which = sought(found.which, ids);
      // A single named card has an older step of its own.
      if (!which || which.cards.card !== undefined || which.from === 'hand') return undefined;
      return [{ op: 'cast-card', ...which, ...(here ? { atSource: true } : { bySource: true, thenBanished: true }) }];
    }
  }
  if (card.type !== 'magic' && matches({ op: 'deploy', to: [{ term: 'here' }], recipients: '$which' }, effect, found)) {
    return arrival('source', found.which!, optional);
  }
  if (card.type !== 'magic') return undefined;
  if (matches({ op: 'deploy', to: [{ term: 'nearby', of: [{ term: 'caster' }] }], recipients: '$which' }, effect, found)) {
    return arrival('near-source', found.which!, optional);
  }
  // One of each name, to the same site.
  if (!optional && matches({ op: 'deploy', to: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'site' }], recipients: [
    { anyOf: [{ term: 'name', name: '$one' }, { term: 'name', name: '$two' }] }, { term: 'oneOfEachName' }, { term: 'mine' }, { term: 'zone', z: 'collection' },
  ] }, effect, found) && found.one !== found.two) {
    return [{ op: 'choose-site', area: 'allied' }, ...[found.one!, found.two!].flatMap((name) => [
      { op: 'choose-card', from: 'collection', cards: { kind: 'minion', card: cardId(name, ids) } }, { op: 'bring-in-card', at: 'chosen-site' },
    ])];
  }
  const host = [{ term: 'ally' }, { term: 'rarity', r: 'ordinary' }, { term: 'sub', type: '$type' }, { term: 'minion' }];
  if (!optional && matches({
    control: 'if', condition: { cond: 'exists', of: host },
    effects: [{ control: 'may', effects: [{ op: 'deploy', to: [{ term: 'at', of: [{ term: 'n', n: 1 }, { term: 'thoseInCondition' }] }], recipients: '$which' }] }],
  }, effect, found)) {
    const subtype = SUBTYPES[String(found.type)] ?? no(`an allied ${String(found.type)}`);
    const steps = arrival('chosen', found.which!, true);
    return steps && [{ op: 'choose-unit', relation: 'anywhere', kind: 'minion', alliedOnly: true, ordinary: true, subtype }, ...steps];
  }
  return undefined;
}

/** Free, so a limit is what stops it. Every activated ability waits for its controller's own turn. */
const EACH_TURN = { limit: { limit: 'oncePerTurn' }, condition: { cond: 'turnOf', who: [{ term: 'you' }] } };

/** What using an activated ability takes, or nothing when the engine can't say it. */
function activation(card: VerifiedCard, shell: Json): Json | undefined {
  if (card.type === 'minion') {
    if (is({ kind: 'activated', ...EACH_TURN }, shell)) return { limit: 'once-per-turn' };
    if (is({ kind: 'activated', limit: { limit: 'oncePerGame' } }, shell)) return { limit: 'once-per-game' };
    if (is({ kind: 'activated', cost: [{ cost: 'breakKw', kw: 'stealth' }] }, shell)) return { cost: [{ cost: 'break-stealth' }] };
    const price: Record<string, JsonValue> = {};
    if (matches({ kind: 'activated', cost: [{ cost: 'mana', n: '$mana' }] }, shell, price)) return { cost: [{ cost: 'mana', amount: amount(price.mana, 'mana') }] };
    // No owner is named, so the dead minion may come from either cemetery.
    const dead = [{ term: 'n', n: 1 }, { term: 'minion' }, { term: 'zone', z: 'cemetery' }];
    if (is({ kind: 'activated', cost: [{ cost: 'banish', of: dead }, { cost: 'tap' }] }, shell)) {
      return { cost: [{ cost: 'tap' }, { cost: 'banish-one-dead', kind: 'minion' }] };
    }
    const own = [{ term: 'mine' }, { term: 'self' }, { term: 'zone', z: 'cemetery' }];
    const paid: Record<string, JsonValue> = {};
    const mana = { cost: 'mana', n: '$mana' };
    const gone = { cost: 'banish', of: own };
    if ([[mana, gone], [gone, mana]].some((cost) => matches({ kind: 'activated', cost }, shell, paid))) {
      return { cost: [{ cost: 'mana', amount: amount(paid.mana, 'mana') }, { cost: 'banish-self-from-cemetery' }] };
    }
  }
  if (card.type === 'avatar') {
    const found: Record<string, JsonValue> = {};
    const needs = (): JsonValue[] => [1, 2].map((index) => ({ affinity: found[`e${index}`]!, atLeast: amount(found[`n${index}`], 'affinity') }));
    const known = (): boolean => found.e1 !== found.e2 && [found.e1, found.e2].every((element) => ELEMENTS.includes(String(element)));
    const held = (index: number): Json => ({ cond: 'threshold', e: `$e${index}`, n: `$n${index}` });
    if (matches({ kind: 'activated', cost: [{ cost: 'mana', n: '$mana' }], ...EACH_TURN }, shell, found)) {
      return { limit: 'once-per-turn', cost: [{ cost: 'mana', amount: amount(found.mana, 'mana') }] };
    }
    for (const key of Object.keys(found)) delete found[key];
    if (matches({
      kind: 'activated', cost: [{ cost: 'mana', n: '$mana' }], limit: EACH_TURN.limit, condition: { all: [held(1), held(2), EACH_TURN.condition] },
    }, shell, found) && known()) return { limit: 'once-per-turn', cost: [{ cost: 'mana', amount: amount(found.mana, 'mana') }], requires: needs() };
    for (const key of Object.keys(found)) delete found[key];
    if (matches({ kind: 'activated', cost: [{ cost: 'mana', n: '$mana' }], condition: { all: [held(1), held(2)] } }, shell, found) && known()) {
      return { cost: [{ cost: 'mana', amount: amount(found.mana, 'mana') }], requires: needs() };
    }
  }
  if (card.type === 'minion' || card.type === 'avatar') return is({ kind: 'activated', cost: [{ cost: 'tap' }] }, shell) ? { cost: [{ cost: 'tap' }] } : undefined;
  if (card.type !== 'site') return undefined;
  if (is({ kind: 'activated', ...EACH_TURN }, shell)) return { limit: 'once-per-turn' };
  const found: Record<string, JsonValue> = {};
  // The affinity is only needed, not spent, and the site is still there when it is counted.
  return matches({ kind: 'activated', cost: [{ cost: 'sacrifice' }], condition: { cond: 'threshold', e: '$e', n: '$n' } }, shell, found) && ELEMENTS.includes(String(found.e))
    ? { cost: [{ cost: 'sacrifice-self' }], requires: { affinity: found.e!, atLeast: amount(found.n, 'affinity') } } : undefined;
}

/** Where a program goes on the card, by what sets it off. */
function entry(card: VerifiedCard, shell: Json): string {
  const you = [{ term: 'you' }];
  if (is({ kind: 'spell' }, shell) && card.type === 'magic') return 'effectProgram';
  if (card.type === 'minion') {
    if (is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell)) return 'genesisProgram';
    if (is({ kind: 'triggered', trigger: [{ event: 'deathrite' }] }, shell)) return 'deathriteProgram';
    if (is({
      kind: 'triggered', trigger: [{ event: 'damaged', who: [{ term: 'self' }] }],
      condition: { cond: 'exists', of: [{ term: 'diedThisTurn', not: true }, { term: 'self' }] },
    }, shell)) return 'afterSurvivingDamageProgram';
    if (is({ kind: 'triggered', trigger: [{ event: 'startTurn', who: you }] }, shell)) return 'atStartOfControllerTurnProgram';
    if (is({ kind: 'triggered', trigger: [{ event: 'endTurn', who: you }] }, shell)) return 'atEndOfControllerTurnProgram';
  }
  if (card.type === 'site' && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell)) return 'genesisProgram';
  if (activation(card, shell)) return 'activatedProgram';
  return no(`how ${/^[aeiou]/u.test(card.type) ? 'an' : 'a'} ${card.type}'s ${label(shell)} ability starts`);
}

/** Kinds that only a site is, as the engine writes them. Any other kind could also be a minion's. */
const SITE_SUBTYPES: Readonly<Record<string, string>> = { desert: 'Desert', river: 'River', tower: 'Tower' };
const prevention = (which: Json): Json => ({ staticProgram: { effects: [{ op: 'prevent-damage', recipients: 'self', ...which }] } });

/** Spells the engine has as one named fact. A fact with a number in its name fits only that number. */
function ownSpell(shell: Json, target: JsonValue | undefined, effects: readonly JsonValue[]): Json | undefined {
  if (!is({ kind: 'spell' }, shell)) return undefined;
  const found: Record<string, JsonValue> = {};
  const hit = [{ term: 'target' }];
  const hidden = { until: 'while', c: { cond: 'exists', of: [{ term: 'kw', kw: 'stealth' }, ...hit] } };
  if (is([[{ term: 'enemy' }, { term: 'minion' }]], target) && is([
    { op: 'grantKw', kw: 'stealth', recipients: hit }, { op: 'tap', recipients: hit }, { op: 'gainControl', recipients: hit, duration: hidden },
  ], effects as JsonValue[])) return { gainControlOfTargetEnemyMinionUntilStealthLost: true };
  const at = { term: 'at', of: [{ term: 'target' }] };
  const nearCaster = { term: 'within', n: 2, of: [{ term: 'caster' }] };
  if (target === undefined) {
    const land = [{ term: 'n', n: 1 }, { term: 'land' }, { term: 'mine' }, { term: 'site' }, { term: 'zone', z: 'hand' }];
    return is([{ op: 'draw', deck: 'atlas' }, { control: 'may', effects: [{ op: 'playSite', recipients: land }] }], effects as JsonValue[])
      ? { drawSiteThenMayPlayLandSite: true } : undefined;
  }
  if (is([[nearCaster, { term: 'site' }, { term: 'water' }]], target)
    && is([{ op: 'destroy', recipients: [at, { term: 'minion' }] }], effects as JsonValue[])) return { destroyMinionsAtWaterSiteWithinTwoSteps: true };
  if (is([[THINGS]], target) && is([{ op: 'burrow', recipients: [{ term: 'target' }] }], effects as JsonValue[])) return { burrowTargetMinionOrArtifact: true };
  if (is([[nearCaster, { term: 'location' }]], target)
    && is([{ op: 'destroy', recipients: [{ anyOf: [{ term: 'artifact' }, { term: 'aura' }] }, at] }], effects as JsonValue[])) {
    return { destroyArtifactsAndAurasAtLocationWithinTwoSteps: true };
  }
  if (is([[{ term: 'location' }]], target)
    && matches([{ op: 'damage', n: '$n', recipients: [{ term: 'n', n: 1 }, at, { term: 'random' }, { term: 'unit' }] }], effects as JsonValue[], found)) {
    return { damageRandomUnitAtLocation: amount(found.n, 'damage') };
  }
  const aimed = [{ term: 'target' }];
  const open = { anyOf: [{ term: 'region', r: 'surface' }, { term: 'region', r: 'void' }] };
  const diagonal = [{ term: 'inDirection', dir: 'diagonal', of: aimed }, { term: 'nearby', of: aimed }];
  // Only an Aura that is no minion may pass between the surface and the void. The rest keep their level.
  if (is([[{ anyOf: [{ term: 'artifact' }, { term: 'aura' }, { term: 'minion' }] }]], target) && is([{
    control: 'if', condition: { cond: 'exists', of: [open, { term: 'minion', not: true }, { term: 'aura' }, ...aimed] },
    effects: [{ op: 'teleport', recipients: aimed, to: [open, { term: 'at', of: [{ anyOf: [{ term: 'site' }, { term: 'void' }] }, ...diagonal] }] }],
    else: [{ op: 'teleport', recipients: aimed, to: diagonal }],
  }], effects as JsonValue[])) return { teleportTargetMinionArtifactOrAuraOneDiagonal: true };
  return undefined;
}

/** What a site does by itself as its controller's turn starts or ends. */
function siteTurn(shell: Json, effects: readonly JsonValue[]): Json | undefined {
  const turn = (event: string): Json => ({ kind: 'triggered', trigger: [{ event, who: [{ term: 'you' }] }] });
  if (is(turn('startTurn'), shell)) {
    const pull = { op: 'move', n: 1, by: 'forced', toward: [{ term: 'here' }], recipients: [{ term: 'at', of: [...BODY, { term: 'water' }] }, { term: 'minion' }] };
    const may = is([{ control: 'may', effects: [pull] }], effects as JsonValue[]);
    if (!may && !is([pull], effects as JsonValue[])) return undefined;
    return { atStartOfControllerTurnProgram: { effects: [
      ...(may ? [{ op: 'may', then: 1 }] : []),
      { op: 'pull', toward: 'source', through: 'region', recipients: { query: { area: 'source-body-of-water', kind: 'minion' } } },
    ] } };
  }
  const found: Record<string, JsonValue> = {};
  const atop = [{ term: 'atop' }, { term: 'minion' }];
  const heavy = { cond: 'compare', op: 'ge', a: { quantity: 'total', prop: 'power', of: atop }, b: '$least' };
  if (!matches({ ...turn('endTurn'), condition: heavy }, shell, found) || !is([{ op: 'submerge', recipients: atop }], effects as JsonValue[])) return undefined;
  return { atEndOfControllerTurnProgram: { effects: [
    { op: 'if', condition: { 'total-power': { query: { area: 'source', kind: 'minion' }, atLeast: amount(found.least, 'total power') } }, then: 1 },
    // What is below already stays there, so everything at the site and everything atop it are the same here.
    { op: 'submerge', recipients: { query: { area: 'source-site', kind: 'minion' } } },
  ] } };
}

const SELF = [{ term: 'self' }];

/** Minions with rules of their own that the engine has as one fact or one step. Each is matched from end to end. */
function ownMinion(shell: Json, target: JsonValue | undefined, effects: readonly JsonValue[]): Json | undefined {
  const found: Record<string, JsonValue> = {};
  const aimed = [{ term: 'target' }];
  const list = effects as JsonValue[];
  if (target !== undefined) {
    // It keeps the minion until it leaves itself. The engine also lets nothing but a teleport free the minion.
    const gone = { until: 'untilEvent', ability: { kind: 'triggered', trigger: [{ event: 'leaves', who: SELF }], effects: [] } };
    const carried = { until: 'while', c: { cond: 'exists', of: [{ term: 'carriedBy', who: SELF }, ...aimed] } };
    return is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell) && is([[{ term: 'here' }, { term: 'minion' }, { term: 'other' }]], target)
      && is([
        { op: 'allow', act: 'carry', what: aimed, duration: gone }, { op: 'attach', to: SELF, recipients: aimed },
        { op: 'disable', recipients: aimed, duration: carried }, { op: 'cant', act: 'drop', what: aimed, duration: gone },
        { op: 'cant', act: 'forciblyMoved', except: 'teleport', what: aimed, duration: carried },
      ], list) ? { genesisProgram: {
        effects: [{ op: 'disable', recipients: 'target', duration: 'while-source-in-realm', swallows: true }],
        selection: { kind: 'unit', unitKind: 'minion', relation: 'here', excludeSource: true },
      } } : undefined;
  }
  if (is({ kind: 'static' }, shell)) {
    const edge = (act: string): Json => ({ op: 'cant', act, what: [{ term: 'edge' }] });
    if (is([edge('connect'), edge('traverse'), edge('shift')], list)) return { sealsRealmEdges: true };
    if (is([{ op: 'disable', recipients: [
      { anyOf: [{ term: 'inDirection', dir: 'forward' }, { term: 'here' }] }, { term: 'within', n: 1 }, { term: 'atRest' }, { term: 'minion' }, { term: 'other' },
    ] }], list)) return { disablesRestingMinionsHereAndAhead: true };
  }
  if (is({ kind: 'triggered', trigger: [{ event: 'dealsDamage', who: SELF, during: 'attacking' }] }, shell) && is([{
    op: 'damage', n: { quantity: 'excessDamage' }, by: SELF, recipients: [{ term: 'at', of: SELF }, { term: 'site' }],
  }], list)) return { excessAttackDamageHitsSite: true };
  // It pays what it costs more than the minion, and nothing when it costs less.
  const old = [{ anyOf: [{ term: 'sub', type: '$type' }, { term: 'word', word: 'bear' }] }, { term: 'n', n: 1 }, { term: 'minion' }];
  const more = { quantity: 'sub', a: { quantity: 'manaCost' }, b: { quantity: 'manaCost', of: old } };
  const it = [{ term: 'it' }];
  if (matches({ kind: 'activated', from: 'hand', cost: [{ cost: 'mana', n: more }], condition: { cond: 'threshold', e: '$e', n: '$n' } }, shell, found)
    && is([{ op: 'transform', into: SELF, recipients: it }, { op: 'untap', recipients: it }], list) && ELEMENTS.includes(String(found.e))) {
    const subtype = SUBTYPES[String(found.type)] ?? no(`a ${String(found.type)} that it is turned from`);
    return { turnsFromHand: { subtypes: [subtype, 'Bear'].sort(), thresholds: { ...NONE, [String(found.e)]: amount(found.n, 'affinity') } } };
  }
  return undefined;
}

/** What sets an ability off elsewhere, as the engine watches for it. */
function moment(card: VerifiedCard, shell: Json): Readonly<{ when: Json; drowned?: true }> | undefined {
  const { condition, ...rest } = shell;
  if (condition !== undefined && !is(MORE_CARDS, condition)) return undefined;
  const on = (trigger: Json): boolean => is({ kind: 'triggered', trigger: [trigger] }, rest);
  const hosts = ['minion', 'artifact', 'site', 'avatar'];
  if (hosts.includes(card.type) && on({ event: 'dies', who: [{ term: 'minion' }, { term: 'nearby' }] })) return { when: { 'minion-dies-nearby': {} } };
  if (hosts.includes(card.type) && on({ event: 'drowns', who: [{ term: 'enemy' }, { term: 'nearby' }] })) {
    return { drowned: true, when: { 'minion-dies-nearby': { drowned: true, enemy: true } } };
  }
  if (card.type === 'minion' && on({ event: 'damaged', who: [{ term: 'self' }] })) return { when: { 'source-damaged': {} } };
  if (hosts.includes(card.type) && on({ event: 'draws', who: [{ term: 'opponent' }] })) return { when: { 'player-draws': { opponent: true } } };
  if (card.type === 'artifact' && on({ event: 'casts', who: [{ term: 'bearer' }], what: [{ term: 'magic' }, { term: 'choosesOnly', of: [{ term: 'ally' }, { term: 'minion' }] }] })) {
    return { when: { 'bearer-casts-magic-on-ally': {} } };
  }
  return undefined;
}

/** Conditions that an ability asks about once, as it starts. */
const hand = (who: JsonValue): Json => ({ quantity: 'count', of: [who, { term: 'zone', z: 'hand' }] });
const held = (who: string): Json => ({ quantity: 'count', of: [{ term: who }, { term: 'site' }] });
const MORE_CARDS = { cond: 'compare', op: 'gt', a: hand({ term: 'ownedBy', who: [{ term: 'opponent' }] }), b: hand({ term: 'mine' }) };
const FEWER_SITES = { cond: 'compare', op: 'lt', a: held('ally'), b: held('enemy') };
const CARRIES = { cond: 'exists', of: [{ term: 'carrying', what: [{ term: 'artifact' }] }, { term: 'self' }] };

/** Programs that start at a moment elsewhere, or only when something is so as they start. */
function momentary(card: VerifiedCard, shell: Json, target: JsonValue | undefined, effects: readonly JsonValue[], ids: CardIds): Json | undefined {
  if (target !== undefined) return undefined;
  const steps = (drowned = false): Json[] => effects.flatMap((effect) => {
    const found: Record<string, JsonValue> = {};
    if (drowned && matches({ op: 'token', name: '$name', at: [{ term: 'atop', of: [{ term: 'evSite' }] }] }, effect, found)) {
      return [{ op: 'summon-token', token: cardId(found.name, ids), count: 1, destination: 'chosen-location' }];
    }
    if (is({ op: 'grantKw', kw: 'ward', recipients: [{ term: 'evTarget' }] }, effect)) return [{ op: 'give-ward', recipients: 'chosen' }];
    return operations(effect, undefined, { ids }, false);
  });
  const guarded = (asks: string, ops: readonly Json[]): Json => ({ effects: [{ op: 'if', condition: { [asks]: true }, then: ops.length }, ...ops] });
  const moved = moment(card, shell);
  if (moved) {
    if (JSON.stringify(effects).includes('evTarget') !== ('bearer-casts-magic-on-ally' in moved.when)) no('whom the event picked');
    const ops = steps(moved.drowned);
    return { whenProgram: { when: moved.when, program: shell.condition === undefined ? { effects: ops } : guarded('opponent-holds-more-cards', ops) } };
  }
  const { condition, ...rest } = shell;
  if (card.type === 'minion' && condition !== undefined && is(CARRIES, condition)
    && is({ kind: 'triggered', trigger: [{ event: 'startTurn', who: [{ term: 'you' }] }] }, rest)) {
    return { atStartOfControllerTurnProgram: guarded('source-carries-artifact', steps()) };
  }
  if (['minion', 'site'].includes(card.type) && condition !== undefined && is(FEWER_SITES, condition)
    && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, rest)) return { genesisProgram: guarded('fewer-sites-than-opponent', steps()) };
  return undefined;
}

/** Pushes, swaps, throws and runs, each as the steps that make up the whole ability. */
function maneuver(card: VerifiedCard, shell: Json, target: JsonValue | undefined, effects: readonly JsonValue[]): Json | undefined {
  if (target !== undefined) return undefined;
  const special = (what: string): Json => ({ op: 'special', what });
  const one = { term: 'n', n: 1 };
  const found: Record<string, JsonValue> = {};
  const does = (...wanted: readonly JsonValue[]): boolean => matches([...wanted], effects as JsonValue[], found);
  const on = (trigger: Json): boolean => is({ kind: 'triggered', trigger: [trigger] }, shell);
  const eachTurn = (...steps: readonly Json[]): Json => ({ activatedProgram: { limit: 'once-per-turn', program: { effects: steps } } });
  if (card.type === 'magic' && is({ kind: 'spell' }, shell)) {
    if (does({ op: 'push', dir: 'cardinal', recipients: [{ term: 'atop', of: [{ term: 'site' }] }, { term: 'object' }] })) {
      return { effectProgram: { effects: [{ op: 'choose-direction' }, special('push-all')] } };
    }
    if (does({ op: 'teleport', to: [{ term: 'caster' }], recipients: [{ term: 'upTo', n: 99 }, { term: 'ally' }, { term: 'minion' }] })) {
      return { effectProgram: { effects: [
        { op: 'choose-unit', kind: 'minion', relation: 'anywhere', alliedOnly: true, optional: true, only: 'elsewhere' }, special('recall-chosen'),
      ] } };
    }
  }
  const empty = { term: 'occupied', not: true };
  if (card.type === 'site') {
    const column = [{ term: 'column' }, { term: 'site' }, { term: 'land' }];
    if (on({ event: 'genesis' }) && does({ op: 'push', dir: 'sideways', recipients: [{ term: 'at', of: column }, { term: 'unit' }] })) {
      return { genesisProgram: { effects: [{ op: 'choose-direction', sideways: true }, special('slide-column')] } };
    }
    if (is({ kind: 'activated', ...EACH_TURN }, shell) && does({ op: 'swap', with: [one, empty, { term: 'backRow' }, { term: 'site' }] })) {
      return eachTurn({ op: 'choose-site', area: 'empty-in-own-back-row' }, { op: 'swap-sites', site: 'chosen' });
    }
  }
  if (card.type !== 'minion') return undefined;
  if (is({ kind: 'activated', ...EACH_TURN }, shell)) {
    const pick = { op: 'choose-site', area: 'empty-near-source' };
    if (does({ op: 'swap', recipients: [{ term: 'n', n: 2 }, empty, { term: 'nearby' }, { term: 'site' }] })) {
      return eachTurn(pick, special('hold-site'), pick, special('swap-held-site'));
    }
    const weaker = { term: 'power', op: 'lt', n: { quantity: 'power' } };
    // On the surface, a place nearby is a site nearby.
    if (does({ op: 'move', by: 'flying', to: [{ term: 'nearby' }], recipients: [one, weaker, { term: 'ally' }, { term: 'here' }, { term: 'unit' }] })) {
      return eachTurn(
        { op: 'choose-unit', relation: 'here', alliedOnly: true, excludeSource: true, only: 'weaker-than-source' },
        { op: 'choose-site', area: 'near-source' }, { op: 'throw', recipients: 'chosen', site: 'chosen' },
      );
    }
    if (does({ op: 'move', by: 'flying', to: [{ term: 'minion' }, { term: 'wounded' }] })) {
      return eachTurn(
        { op: 'choose-unit', kind: 'minion', relation: 'anywhere', only: 'wounded' },
        { op: 'step', recipients: 'source', within: 'fly-to-target', layer: 'any' },
      );
    }
  }
  if (on({ event: 'endTurn', who: [{ term: 'you' }] }) && does({ control: 'may', effects: [{ op: 'burrow' }] })) {
    return { atEndOfControllerTurnProgram: { effects: [{ op: 'may', then: 1 }, special('burrow-source')] } };
  }
  // It acts at each place on its way, so each step comes with what it does there.
  const run = (...there: readonly Json[]): Json[] =>
    Array.from({ length: amount(found.n, 'steps') }, () => [special('advance'), ...there]).flat();
  if (is({ kind: 'activated', cost: [{ cost: 'tap' }] }, shell) && does({
    op: 'move', n: '$n', dir: 'cardinal', atEach: [{ op: 'strike', recipients: [{ term: 'untapped' }, { term: 'here' }, { term: 'unit' }] }],
  })) {
    const all = { query: { area: 'source', excludeSource: true, untapped: true } };
    return { activatedProgram: { cost: [{ cost: 'tap' }], program: { effects: [{ op: 'choose-direction' }, ...run({ op: 'strike', striker: 'source', recipients: all })] } } };
  }
  if (on({ event: 'genesis' }) && does({
    op: 'move', n: '$n', dir: 'forward', atEach: [{ op: 'strike', recipients: [one, { term: 'other' }, { term: 'here' }, { term: 'unit' }] }],
  })) {
    return { genesisProgram: { effects: [special('face-forward'), ...run(
      { op: 'choose-unit', relation: 'here', excludeSource: true }, { op: 'strike', striker: 'source', recipients: 'chosen' },
    )] } };
  }
  const hand = [one, { term: 'mine' }, { term: 'spell' }, { term: 'zone', z: 'hand' }];
  if (on({ event: 'genesis' }) && does({ op: 'discard', recipients: hand }, { op: 'draw', deck: 'spellbook' })) {
    return { genesisProgram: { effects: [
      { op: 'choose-card', from: 'hand', cards: { kind: 'spell' } }, { op: 'move-card', to: 'cemetery' }, { op: 'draw', zone: 'spellbook', count: 1 },
    ] } };
  }
  return undefined;
}

/** Abilities the engine has as one named fact, because their parts have no operations yet. */
function named(card: VerifiedCard, ability: Json): Json | undefined {
  const { effects, target, ...shell } = ability;
  const list = Array.isArray(effects) ? effects : [];
  // Every avatar has this. The engine offers it without being told.
  if (card.type === 'avatar' && target === undefined && is({ kind: 'activated', cost: [{ cost: 'tap' }] }, shell) && is([DRAW_OR_PLAY], list)) return {};
  const turned = card.type === 'site' && target === undefined ? siteTurn(shell, list) : undefined;
  if (turned) return turned;
  const moves = maneuver(card, shell, target, list);
  if (moves) return moves;
  const own = card.type === 'minion' ? ownMinion(shell, target, list) : undefined;
  if (own) return own;
  const marked: Record<string, JsonValue> = {};
  if (card.type === 'site' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell) && matches([
    { op: 'cast', free: false, to: [{ term: 'here' }], recipients: [
      { term: 'n', n: 1 }, { term: 'mine' }, { term: 'sub', type: '$type' }, { term: 'zone', z: 'collection' }, { term: 'marked' },
    ] },
    { op: 'disable', recipients: [{ term: 'it' }], duration: NAP },
  ], list, marked)) {
    const subtype = SUBTYPES[String(marked.type)] ?? no(`a marked ${String(marked.type)}`);
    return { genesisProgram: { effects: [{ op: 'cast-marked-from-collection', subtype }] } };
  }
  const trail: Record<string, JsonValue> = {};
  if (card.type === 'minion' && target === undefined
    && is({ kind: 'triggered', trigger: [{ event: 'leaves', who: [{ term: 'self' }], at: [{ term: 'site' }] }] }, shell)
    && matches([{ op: 'damage', n: '$n', recipients: [{ term: 'at', of: [{ term: 'evObject' }] }, { term: 'unit' }] }], list, trail)) {
    return { atLeavesSiteDamageEachUnitThere: amount(trail.n, 'damage') };
  }
  if (card.type === 'minion' && is({ kind: 'triggered', trigger: [{ event: 'startTurn', who: [{ term: 'you' }] }] }, shell)
    && is([[{ term: 'enemy' }, { term: 'minion' }, { term: 'nearby' }]], target)
    && is([{ op: 'move', n: 1, toward: [{ term: 'here' }], recipients: [{ term: 'target' }] }], list)) {
    return { atStartOfControllerTurnProgram: {
      selection: { kind: 'unit', unitKind: 'minion', relation: 'nearby', controller: 'enemy' },
      effects: [{ op: 'step', recipients: 'target', within: 'closer-to-source', layer: 'same' }],
    } };
  }
  if (card.type === 'site' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell) && is([
    { op: 'look', n: 1 },
    { control: 'may', effects: [{ op: 'toZone', z: 'spellbook', place: 'bottom', recipients: [{ term: 'it' }] }] },
  ], list)) return { genesisMayBottomNextSpell: true };
  if (card.type === 'minion' && target === undefined && is({ kind: 'replacement' }, shell) && list.length === 1) {
    const found: Record<string, JsonValue> = {};
    if (matches({ op: 'preventDamage', from: [{ term: 'element', e: '$e' }, { term: 'magic' }] }, list[0]!, found)
      && ELEMENTS.includes(String(found.e))) return { preventsDamageFrom: `${String(found.e)}-magic` };
    // With no number the notation means all of the damage, and with no one named the minion itself.
    if (matches({ op: 'preventDamage', from: [{ term: 'sub', type: '$type' }] }, list[0]!, found)) {
      const subtype = SITE_SUBTYPES[String(found.type).toLowerCase()];
      if (subtype !== undefined) return prevention({ from: { site: { subtype } } });
    }
  }
  if (card.type === 'minion' && target === undefined
    && is({ kind: 'replacement', condition: { cond: 'exists', of: [{ term: 'attacking' }, { term: 'self' }] } }, shell)
    && is([{ op: 'preventDamage' }], list)) {
    return { staticProgram: { condition: 'source-attacking', effects: [{ op: 'prevent-damage', recipients: 'self' }] } };
  }
  const spell = card.type === 'magic' ? ownSpell(shell, target, list) : undefined;
  if (spell) return spell;
  if (card.type === 'minion' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell) && is([{
    op: 'disable', duration: { until: 'untilEvent', ability: { kind: 'triggered', trigger: [{ event: 'damaged', who: [{ term: 'self' }] }], effects: [] } },
  }], list)) return { genesisDisableSelfUntilDamaged: true };
  if (card.type === 'site' && target === undefined
    && is({ kind: 'static', condition: { cond: 'exists', of: [{ term: 'atop' }, { term: 'minion' }] } }, shell)
    && is([{ op: 'cant', act: 'enter', at: [{ term: 'here' }], recipients: [{ term: 'grounded' }, { term: 'minion' }] }], list)) {
    return { blocksGroundMinionEntryWhileMinionAtop: true };
  }
  // What disables a minion here neither runs out nor goes along when it leaves.
  if (card.type === 'site' && target === undefined && is({ kind: 'static' }, shell)
    && is([{ op: 'holdDuration', of: 'disable', recipients: [{ term: 'here' }, { term: 'minion' }], endsWhen: 'leaves' }], list)) {
    return { disabledHereUntilLeaving: true };
  }
  // Whoever is near it at the time, not only those there as it enters.
  if (card.type === 'site' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell) && is([{
    op: 'protect', from: [{ term: 'unit', not: true }], recipients: [{ term: 'ally' }, { term: 'nearby' }, { term: 'unit' }], duration: NAP,
  }], list)) return { genesisProgram: { effects: [{ op: 'shield-nearby' }] } };
  const reused: Record<string, JsonValue> = {};
  const trap = [{ term: 'n', n: 1 }, { term: 'adjacent' }, { term: 'site' }, { term: 'kw', kw: 'trap' }];
  // Only a Trap that lies face up is used again, whoever has it. Its player pays, and its affinity is still needed.
  if (card.type === 'site' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell)
    && matches([{ control: 'may', effects: [{ op: 'retrigger', event: 'activated', recipients: trap, payLess: '$less' }] }], list, reused)) {
    return { genesisProgram: { effects: [{ op: 'use-trap-again', discount: amount(reused.less, 'what it saves') }] } };
  }
  const again: Record<string, JsonValue> = {};
  if (card.type === 'site' && target === undefined && is({ kind: 'triggered', trigger: [{ event: 'genesis' }] }, shell)
    && matches([{ op: 'retrigger', event: 'genesis', recipients: [{ term: 'ally' }, { term: 'nearby' }, { term: 'site' }, { term: 'sub', type: '$type' }] }], list, again)) {
    const subtype = SITE_SUBTYPES[String(again.type)];
    // The engine leaves the site itself out, which is only the same when it isn't of that kind.
    if (subtype === undefined || !Array.isArray(card.stats.subtypes) || card.stats.subtypes.includes(subtype)) no('sites of that kind');
    return { genesisProgram: { effects: [{ op: 'reactivate-genesis', subtype: subtype! }] } };
  }
  const holder = [{ term: 'bearer' }];
  const offered = [{ term: 'n', n: 1 }, { term: 'rarity', r: 'ordinary' }, { term: 'mine' }, { term: 'spell' }, { term: 'zone', z: 'collection' }];
  if (card.type === 'artifact' && target === undefined && is({ kind: 'activated', cost: [{ cost: 'sacrifice' }] }, shell)
    && is([{ control: 'may', of: holder, effects: [{ op: 'cast', by: holder, free: false, recipients: offered }] }], list)) {
    return { sacrificeToCastOrdinaryFromCollection: true };
  }
  if (card.type === 'site' && target === undefined && is({ kind: 'activated', cost: [{ cost: 'sacrifice' }] }, shell)
    && is([{ op: 'destroy', recipients: [{ term: 'n', n: 1 }, { term: 'nearby' }, { term: 'site' }] }], list)) return { sacrificeToDestroyNearbySite: true };
  const burnt: Record<string, JsonValue> = {};
  if (card.type === 'minion' && target === undefined
    && matches({ kind: 'replacement', trigger: [{ event: 'damaged', who: [{ term: 'self' }], by: [{ term: 'element', e: '$e' }] }] }, shell, burnt)
    && matches([{ op: 'instead', do: [{ op: 'modPower', n: '$n', duration: { until: 'thisTurn' } }] }], list, burnt)
    && ELEMENTS.includes(String(burnt.e))) {
    return { staticProgram: { effects: [{
      op: 'replace-damage', recipients: 'self', from: { element: burnt.e! },
      with: { gain: 'power', amount: amount(burnt.n, 'power'), duration: 'this-turn' },
    }] } };
  }
  const firstDamage = { trigger: [{ event: 'damaged', who: [{ term: 'self' }] }], limit: { limit: 'nth', n: 1 } };
  const firstTime = { kind: 'replacement', ...firstDamage };
  if (card.type === 'minion' && target === undefined && is({ kind: 'triggered', ...firstDamage }, shell) && is([{ op: 'untap' }], list)) {
    return { untapsAtFirstDamageEachTurn: true };
  }
  if (card.type === 'minion' && target === undefined && is(firstTime, shell) && is([{ op: 'preventDamage' }], list)) return prevention({ limit: 'first-each-turn' });
  return undefined;
}

const AWAY = [{ term: 'nearby', of: [{ term: 'ally' }, { term: 'unit' }], not: true }, { term: 'location' }];

/** Cards whose abilities the engine has together as one fact, any limit on where they are cast included. */
const EDGE = [{ anyOf: [{ term: 'edgeColumn' }, { term: 'edgeRow' }] }, { term: 'location' }];

/** Carried up from anywhere that isn't the surface, whoever carries it. */
const RISEN = { event: 'enters', who: [{ term: 'self' }], at: [{ term: 'region', r: 'surface' }, { term: 'location' }], from: [{ term: 'region', r: 'surface', not: true }, { term: 'location' }] };
const AFFECTED = [{ term: 'affected' }, { term: 'site' }];
const WHOLE: readonly Readonly<{ type: string; abilities: readonly JsonValue[]; facts: Json }>[] = [
  { type: 'aura', facts: { affectedSitesAreNotWaterSitesAndProvideNoWaterThreshold: true }, abilities: [
    { kind: 'static', effects: [{ op: 'provideNone', r: 'threshold', v: 'w', recipients: AFFECTED }] },
    { kind: 'static', effects: [{ op: 'setTerrain', t: 'land', recipients: AFFECTED }] },
  ] },
  { type: 'aura', facts: { silenceAffectedSitesAndArtifactsThere: true }, abilities: [
    { kind: 'static', effects: [{ op: 'silence', recipients: [{ term: 'at', of: AFFECTED }, { term: 'artifact' }] }] },
    { kind: 'static', effects: [{ op: 'silence', recipients: AFFECTED }] },
  ] },
  {
    // It lies around the whole realm, and nothing moves or changes it.
    type: 'minion', facts: { occupiesOuterSquares: true }, abilities: [
      { kind: 'static', effects: [{ op: 'cantBe', act: 'modified' }] }, { kind: 'static', effects: [{ op: 'extendFootprint', recipients: EDGE }] },
      { kind: 'static', effects: [{ op: 'ignore', s: 'regionSurvival' }] }, { kind: 'static', effects: [{ op: 'restrictPlacement', to: EDGE }] },
    ],
  },
  {
    // It is cast under a water site the opponent picks, and given up for cards once someone carries it up.
    type: 'artifact', facts: {
      castEntry: { chosenBy: 'opponent', region: 'underwater', site: 'controlled-water' }, surfacedSacrificeToDraw: 2,
    }, abilities: [
      { kind: 'triggered', trigger: [RISEN], condition: { cond: 'exists', of: [{ term: 'bearer' }] }, effects: [
        { op: 'select', as: 'r1', recipients: [{ term: 'controller', of: [{ term: 'self' }] }] }, { op: 'sacrifice' },
        { op: 'draw', n: 2, recipients: [{ term: 'ref', label: 'r1' }] },
      ] },
      { kind: 'replacement', trigger: [{ event: 'enters', who: [{ term: 'self' }], how: 'cast' }], effects: [{ op: 'instead', do: [{ op: 'deploy', to: [
        { term: 'at', of: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'chosenBy', who: [{ term: 'opponent' }] }, { term: 'site' }, { term: 'water' }] },
        { term: 'region', r: 'underwater' },
      ] }] }] },
    ],
  },
  {
    // It burns the surface every turn, hardest where it is, and goes west until it can't.
    type: 'aura', facts: { atEndOfEachTurnScorchThenMoveWest: [20, 1] }, abilities: [
      { kind: 'triggered', trigger: [{ event: 'endTurn', who: [{ term: 'player' }] }], effects: [
        { op: 'damage', n: 20, recipients: [{ term: 'here' }, { term: 'region', r: 'surface' }, { term: 'minion' }] },
        { op: 'damage', n: 1, recipients: [{ term: 'here', not: true }, { term: 'region', r: 'surface' }, { term: 'minion' }] },
        { op: 'move', n: 1, dir: 'west' }, { control: 'if', condition: { cond: 'done', not: true }, effects: [{ op: 'destroy' }] },
      ] },
    ],
  },
  {
    // Sites do nothing to it, its player's other units near it, or the Avatar.
    type: 'minion', facts: { nearbyAlliesUnaffectedBySites: true }, abilities: [
      { kind: 'static', effects: [{ op: 'protect', from: [{ term: 'site' }], recipients: [{ term: 'ally' }, { term: 'nearby' }, { term: 'unit' }] }] },
    ],
  },
  {
    // Nobody fights its sites or what is on them until its controller's next turn.
    type: 'aura', facts: { shelterAffectedSitesUntilControllerTurn: true }, abilities: [
      ...['attacked', 'intercepted'].flatMap((act) => [
        [{ term: 'affected' }, { term: 'site' }],
        [{ term: 'atop', of: [{ term: 'affected' }, { term: 'site' }] }, { term: 'unit' }],
      ].map((recipients) => ({ kind: 'static', effects: [{ op: 'cantBe', act, recipients }] }))),
      { kind: 'triggered', trigger: [{ event: 'startTurn', who: [{ term: 'you' }] }], effects: [{ op: 'destroy' }] },
    ],
  },
  {
    // It burns where it lies and moves on every turn.
    type: 'aura', facts: { atEndOfEachTurnDamageEachUnitHereThenMoveToUnvisitedAdjacent: 3 }, abilities: [
      { kind: 'triggered', trigger: [{ event: 'endTurn', who: [{ term: 'player' }] }], effects: [
        { op: 'damage', n: 3, recipients: [{ term: 'here' }, { term: 'unit' }] },
        {
          control: 'if', condition: { cond: 'exists', of: [{ term: 'visited', not: true }, { term: 'adjacent' }, { term: 'location' }] },
          effects: [{ op: 'move', to: [{ term: 'visited', not: true }, { term: 'adjacent' }] }], else: [{ op: 'destroy' }],
        },
      ] },
      { kind: 'static', effects: [{ op: 'restrictCast', to: [{ term: 'n', n: 1 }, { term: 'nearby', of: [{ term: 'caster' }] }, { term: 'site' }] }] },
    ],
  },
  {
    // It takes its site and the minions on it along.
    type: 'aura', facts: { atStartOfControllerTurnDestroyOccupiedSiteMinionsAndSelf: true }, abilities: [
      { kind: 'triggered', trigger: [{ event: 'startTurn', who: [{ term: 'you' }] }], effects: [
        { op: 'destroy', recipients: [{ term: 'atop', of: [{ term: 'here' }, { term: 'site' }] }, { term: 'minion' }] },
        { op: 'destroy', recipients: [{ term: 'here' }, { term: 'site' }] }, { op: 'destroy' },
      ] },
      { kind: 'static', effects: [{
        op: 'restrictPlacement', to: [{ anyOf: [{ term: 'rarity', r: 'exceptional' }, { term: 'rarity', r: 'ordinary' }] }, { term: 'site' }],
      }] },
    ],
  },
  {
    // A unit there rolls it away over whoever is in its path.
    type: 'artifact', facts: { tapUnitHereToRollInCardinalDirectionAndDamageOtherUnitsAlongPath: 4 }, abilities: [
      { kind: 'static', effects: [{ op: 'select', as: 'r1' }] },
      { kind: 'static', effects: [{
        op: 'grantAbility', recipients: [{ term: 'here' }, { term: 'unit' }], ability: { kind: 'activated', cost: [{ cost: 'tap' }], effects: [
          { op: 'push', n: 99, dir: 'cardinal', recipients: [{ term: 'ref', label: 'r1' }] },
          {
            op: 'damage', n: 4, by: [{ term: 'ref', label: 'r1' }],
            recipients: [{ term: 'path', of: [{ term: 'ref', label: 'r1' }] }, { term: 'other' }, { term: 'unit' }],
          },
        ] },
      }] },
    ],
  },
  {
    // Anywhere, but only away from its friends. Either half alone would be another card.
    type: 'minion', facts: { mustBeCastAwayFromAllies: true, summonToAnySite: true }, abilities: [
      { kind: 'static', effects: [{ op: 'allow', act: 'cast', at: AWAY }] },
      { kind: 'static', effects: [{ op: 'restrictCast', to: AWAY }] },
    ],
  },
  {
    // It drags down whoever enters its water, and is spent by that.
    type: 'aura', facts: { atEntersPlaceProgram: {
      who: 'minion', place: 'affected-water-site', limit: 'every-time',
      program: { effects: [{ op: 'submerge', recipients: 'entered' }, { op: 'return-source-to-hand' }] },
    } }, abilities: [{
      kind: 'triggered', trigger: [{ event: 'enters', who: [{ term: 'minion' }], at: [{ term: 'affected' }, { term: 'site' }, { term: 'water' }] }],
      effects: [{ op: 'submerge', recipients: [{ term: 'ev' }] }, { op: 'toZone', z: 'hand' }],
    }],
  },
];

const TRAP = { keyword: 'trap' };

/** Card names, as the rows write them in an ability, to the ids the engine knows the cards by. */
export type CardIds = Readonly<Record<string, string>>;
export const nameKey = (name: string): string => name.toLowerCase().replaceAll(/[^a-z0-9]/gu, '');
const cardId = (name: JsonValue | undefined, ids: CardIds): string =>
  typeof name === 'string' && Object.hasOwn(ids, name) ? ids[name]! : no(`a card by name that has no row, ${String(name)}`);
/** One card of a name from its player's collection. */
const KEPT = [{ term: 'n', n: 1 }, { term: 'name', name: '$name' }, { term: 'mine' }, { term: 'zone', z: 'collection' }];

/** One unit on top of the site is flown to a site nearby, which may be the same one. Both are picked, not targeted. */
function flung(effects: readonly JsonValue[]): Json | undefined {
  const kind = ['unit', 'minion'].find((term) => is([{
    op: 'move', by: 'flying', to: [{ term: 'nearby' }, { term: 'site' }], recipients: [{ term: 'n', n: 1 }, { term: 'atop' }, { term }],
  }], effects as JsonValue[]));
  return kind === undefined ? undefined : { effects: [
    { op: 'choose-unit', relation: 'here', ...(kind === 'minion' ? { kind } : {}) }, { op: 'choose-site', area: 'near-source' },
    { op: 'throw', recipients: 'chosen', site: 'chosen' },
  ] };
}

/** Some of the four directions, each picked once, with the same shot in each. */
function volley(effects: readonly JsonValue[]): Json | undefined {
  const found: Record<string, JsonValue> = {};
  const shots = ['north', 'east', 'south', 'west'].map((dir) =>
    [{ op: 'projectile', dir, hit: [{ op: 'damage', n: '$n', recipients: [{ term: 'it' }] }] }]);
  const [first] = effects;
  if (effects.length !== 1 || !isObject(first) || !Array.isArray(first.modes) || first.modes.length !== shots.length
    || !matches({ control: 'choose', n: '$times', modes: '$modes' }, first, found)
    || !shots.every((shot) => (first.modes as JsonValue[]).some((mode) => matches(shot, mode, found)))) return undefined;
  const [times, hit] = [amount(found.times, 'how many directions'), amount(found.n, 'projectile damage')];
  if (times > shots.length) no('more directions than there are');
  return { effects: Array.from({ length: times }, (_, index) => [
    { op: 'choose-direction', ...(index > 0 ? { another: true } : {}) }, { op: 'projectile', amount: hit },
  ]).flat() };
}

/** What a Trap does when it is sprung, which counts both levels of a site. Only effects known from end to end. */
function sprung(effects: readonly JsonValue[], target: JsonValue | undefined, ids: CardIds): Json {
  const found: Record<string, JsonValue> = {};
  const fits = (...pattern: readonly JsonValue[]): boolean => {
    for (const key of Object.keys(found)) delete found[key];
    return matches([...pattern], effects as JsonValue[], found);
  };
  const hurt = (...recipients: readonly Json[]): Json => ({ op: 'damage', n: '$n', recipients: [...recipients] });
  const damage = (recipients: JsonValue): Json => ({ op: 'damage', amount: amount(found.n, 'damage'), recipients });
  const minion = { term: 'minion' };
  const aimed = [{ term: 'target' }];
  if (target === undefined) {
    const moved = flung(effects) ?? volley(effects);
    if (moved) return moved;
    // The engine knows the one rolling artifact by its own ability, and how hard that hits.
    const it = [{ term: 'it' }];
    if (fits(
      { op: 'deploy', to: [{ term: 'here' }], recipients: KEPT }, { op: 'push', n: 99, dir: 'cardinal', recipients: it },
      { op: 'damage', n: 4, by: it, recipients: [{ term: 'path', of: it }, { term: 'unit' }] },
    )) return { effects: [{ op: 'choose-direction' }, { op: 'roll-from-collection', card: cardId(found.name, ids) }] };
    if (fits({ op: 'swap', with: [{ term: 'n', n: 1 }, { term: 'adjacent' }, { term: 'other' }, { term: 'site' }] })) {
      return { effects: [{ op: 'choose-site', area: 'bordering-source' }, { op: 'swap-sites', site: 'chosen' }] };
    }
    // It flows from the site itself, away from its controller. How far is not said, so the engine's reading holds.
    if (fits({ op: 'flow', dir: 'forward', carry: [{ term: 'region', r: 'surface' }, { term: 'unit' }], effects: [
      { op: 'disable', recipients: [{ term: 'it' }], duration: NAP },
    ] })) return { effects: [{ op: 'carry-forward', disables: 'until-your-next-turn' }] };
    if (fits(hurt({ term: 'region', r: 'surface' }, minion))) {
      return { effects: [damage({ query: { area: { realm: { region: 'surface' } }, kind: 'minion' } })] };
    }
    if (fits(hurt({ term: 'adjacent' }, minion))) return { effects: [damage({ query: { area: 'source', kind: 'minion', relation: 'adjacent-sites' } })] };
    if (fits(hurt({ term: 'n', n: 1 }, { term: 'here' }, { term: 'unit' }))) {
      return { effects: [{ op: 'choose-unit', relation: 'source-site' }, damage('chosen')] };
    }
    // Tapping moves no one, so the minions named again there are the same ones.
    const there = [{ term: 'at', of: [{ term: 'it' }] }, minion];
    if (fits(
      { op: 'select', recipients: [{ term: 'n', n: 1 }, { term: 'adjacent' }, { term: 'site' }] },
      { op: 'tap', recipients: there }, { op: 'skipUntap', recipients: there },
    )) {
      const recipients = { query: { area: 'chosen-site', kind: 'minion' } };
      return { effects: [{ op: 'choose-site', area: 'adjacent-to-source' }, { op: 'tap', recipients }, { op: 'skip-next-untap', recipients }] };
    }
  } else if (is([[{ anyOf: [{ term: 'kw', kw: 'immobile' }, { term: 'disabled' }] }, { term: 'adjacent' }, minion]], target)) {
    if (fits({ op: 'destroy', recipients: aimed })) {
      return {
        selection: { kind: 'unit', unitKind: 'minion', relation: 'adjacent-sites', disabled: true, orImmobile: true },
        effects: [{ op: 'destroy', recipients: 'target' }],
      };
    }
  } else if (is([[{ term: 'here', not: true }, { term: 'adjacent' }, { term: 'location' }]], target)) {
    if (fits(hurt({ term: 'at', of: aimed }, { term: 'unit' }))) {
      return { selection: { kind: 'location', relation: 'bordering-sites' }, effects: [damage({ query: { area: 'location' } })] };
    }
  }
  return no('a Trap with another effect');
}

/** The whole of a Trap: one ability, sprung once for mana. Once is what the keyword says, so no limit is written. */
function trap(card: VerifiedCard, ids: CardIds): Json {
  const [ability] = card.abilities;
  if (card.keywords.length !== 1 || card.abilities.length !== 1 || !isObject(ability)) return no('a Trap with more or less than its one ability');
  if (!Array.isArray(card.stats.elements) || card.stats.elements.length !== 1) no('a Trap without exactly one element');
  const { effects, target, ...shell } = ability;
  const found: Record<string, JsonValue> = {};
  const paid = { kind: 'activated', cost: [{ cost: 'mana', n: '$n' }] };
  const needy = !matches(paid, shell, found);
  if (needy && (!matches({ ...paid, condition: { cond: 'threshold', e: '$e', n: '$least' } }, shell, found) || !ELEMENTS.includes(String(found.e)))) {
    no('how a Trap is sprung');
  }
  return { activatedProgram: {
    limit: 'once-per-game', cost: [{ cost: 'mana', amount: amount(found.n, 'mana') }],
    ...(needy ? { requires: { affinity: found.e!, atLeast: amount(found.least, 'affinity') } } : {}),
    program: sprung(Array.isArray(effects) ? effects : [], target, ids),
  } };
}

/** Two abilities that each raise the lower of the same two affinities to the higher one. */
function evened(card: VerifiedCard): Json | undefined {
  if (card.type !== 'site' || card.abilities.length !== 2) return undefined;
  const held = (e: string): Json => ({ quantity: 'threshold', e, of: [{ term: 'you' }] });
  for (const first of ELEMENTS) for (const second of ELEMENTS) {
    if (first === second) continue;
    const [a, b] = [held(first), held(second)];
    const raise = (op: string, e: string): Json => ({
      kind: 'static', condition: { cond: 'compare', op, a, b }, effects: [{ op: 'gainAffinity', e, n: { quantity: 'absDiff', a, b } }],
    });
    if ([raise('gt', second), raise('lt', first)].every((ability) => card.abilities.some((own) => is(ability, own)))) {
      return { evensAffinity: ELEMENTS.filter((element) => element === first || element === second) };
    }
  }
  return undefined;
}

/** An Aura on one site that burns outward as its controller's turn starts and then destroys all that is in its square. */
function erupting(card: VerifiedCard): Json | undefined {
  if (card.type !== 'aura' || card.abilities.length !== 2) return undefined;
  const found: Record<string, JsonValue> = {};
  const burn = (n: string, ...where: readonly Json[]): Json =>
    ({ op: 'damage', n, recipients: [{ term: 'at', of: [...where, { term: 'site' }] }, { term: 'unit' }] });
  const here = { term: 'here' };
  const burst = { kind: 'triggered', trigger: [{ event: 'startTurn', who: [{ term: 'you' }] }], effects: [
    burn('$here', here), burn('$beside', { ...here, not: true }, { term: 'adjacent' }),
    burn('$corner', { term: 'adjacent', not: true }, { term: 'nearby' }),
    { op: 'destroy', recipients: [{ anyOf: [{ term: 'object' }, { term: 'site' }] }, { term: 'at', of: [here, { term: 'site' }] }] },
  ] };
  const oneSite = { kind: 'static', effects: [{ op: 'restrictPlacement', to: [{ term: 'site' }] }] };
  if (!card.abilities.some((own) => is(oneSite, own)) || !card.abilities.some((own) => matches(burst, own, found))) return undefined;
  return { atStartOfControllerTurnErupt: ['here', 'beside', 'corner'].map((place) => amount(found[place], 'damage')) };
}

function whole(card: VerifiedCard, ids: CardIds): Json | undefined {
  return rare(card, card.abilities, ids) ?? evened(card) ?? erupting(card) ?? WHOLE.find(({ abilities, type }) => card.type === type && card.abilities.length === abilities.length
    && abilities.every((ability) => card.abilities.some((own) => is(ability, own))))?.facts;
}

/** The engine's one form of these abilities, in whatever order they are written. */
function rare(card: VerifiedCard, abilities: readonly JsonValue[], ids: CardIds): Json | undefined {
  const shape = RARE_SHAPES.find((known) => known.type === card.type && known.abilities.length === abilities.length
    && known.abilities.every((ability) => abilities.some((own) => is(ability, own))));
  return typeof shape?.facts === 'function' ? shape.facts((name) => cardId(name, ids)) : shape?.facts;
}

type Awakened = Readonly<{ facts: Json; form: readonly [id: string, facts: Json] }>;

/** A site that may become a minion over Rubble, flooded or not. The minion is the same card, so it gives the same element. */
function awakened(card: VerifiedCard, ids: CardIds): Awakened | undefined {
  const found: Record<string, JsonValue> = {};
  const [ability] = card.abilities;
  const flooded = JSON.stringify(ability ?? null).includes('"flooded"');
  const flood = flooded ? [{ op: 'setTerrain', t: 'flooded', recipients: [{ term: 'it' }] }] : [];
  if (card.type !== 'site' || card.abilities.length !== 1 || card.keywords.length > 0 || !matches({
    kind: 'activated', condition: { cond: 'threshold', e: '$e', n: '$least' }, effects: [
      { op: 'becomeMinion', power: '$power', type: '$type' }, { op: 'token', name: 'rubble', at: [{ term: 'here' }] }, ...flood,
    ],
  }, ability, found) || !ELEMENTS.includes(String(found.e))) return undefined;
  const { attack, defense, elements, threshold } = card.stats;
  const power = amount(found.power, 'power');
  if (attack !== power || defense !== power) no('a power that is not the printed one');
  const subtype = { demon: 'Demon', monster: 'Monster' }[String(found.type)] ?? no('a minion form of another kind');
  const given = Object.entries(isObject(threshold) ? threshold : {}).filter(([, count]) => count !== 0);
  const element = given[0]?.[0];
  if (given.length !== 1 || given[0]![1] !== 1 || !Array.isArray(elements) || elements.length !== 1) return no('a minion form without exactly one element');
  const id = `${cardId(nameKey(card.name), ids)}:form`;
  return {
    facts: { activatedProgram: {
      cost: [], requires: { affinity: found.e!, atLeast: amount(found.least, 'affinity') },
      program: { effects: [{ op: 'transform-self', form: id }, { op: 'place-rubble', at: 'source', ...(flooded ? { flooded } : {}) }] },
    } },
    form: [id, {
      attack: power, cardType: 'minion', defense: power, elements: [element!], form: true, manaCost: null, provides: element!,
      subtypes: [subtype], thresholds: { air: 0, earth: 0, fire: 0, water: 0 },
    }],
  };
}

const FLAGS = new Set(['airborne', 'burrowing', 'charge', 'landbound', 'lethal', 'ranged', 'stealth', 'submerge', 'voidwalk', 'ward', 'waterbound']);

function keywordFacts(card: VerifiedCard, keyword: JsonValue): Json {
  const found: Record<string, JsonValue> = {};
  if (card.type === 'minion' && matches({ keyword: '$name' }, keyword, found) && FLAGS.has(String(found.name))) return { [String(found.name)]: true };
  if (card.type === 'site' && is(TRAP, keyword)) return { trap: true };
  if (card.type === 'minion' && is({ keyword: 'outerbound' }, keyword)) return { outerbound: true };
  if (card.type === 'minion' && matches({ keyword: 'ranged', n: '$n' }, keyword, found)) return { ranged: true, rangedSteps: amount(found.n, 'reach') };
  if (card.type === 'minion' && is({ keyword: 'spellcaster' }, keyword)) return { spellcaster: true };
  if (card.type === 'minion' && matches({ keyword: 'spellcaster', e: '$e' }, keyword, found)) {
    // Several elements are written with a stroke between them.
    const given = String(found.e).split('/');
    if (new Set(given).size === given.length && given.every((element) => ELEMENTS.includes(element))) {
      return { spellcaster: true, spellcasterElements: ELEMENTS.filter((element) => given.includes(element)) };
    }
  }
  if (card.type === 'minion' && matches({ keyword: 'movement', n: '$n' }, keyword, found)) return { movementBonus: amount(found.n, 'movement') };
  if (card.type === 'site' && is({ keyword: 'ward' }, keyword)) return { ward: true };
  return no(`keyword ${label(keyword)} on a ${card.type}`);
}

/** A shot always needs a direction, picked as it is shot. A supplied shape may leave that unsaid. */
function aimed(facts: Json): Json {
  const activated = facts.activatedProgram;
  if (!isObject(activated) || !isObject(activated.program) || !Array.isArray(activated.program.effects)) return facts;
  const effects = (activated.program.effects as readonly JsonValue[]).slice();
  const first = effects.findIndex((effect) => isObject(effect) && effect.op === 'projectile');
  if (first < 0 || effects.some((effect) => isObject(effect) && effect.op === 'choose-direction')) return facts;
  effects.splice(first, 0, { op: 'choose-direction' });
  return { ...facts, activatedProgram: { ...activated, program: { ...activated.program, effects } } };
}

/**
 * Damage written square by square. The notation lists the squares one after another, so only a note that a person
 * read can say they are hit at once.
 */
function pattern(effects: readonly JsonValue[], selected: Json | undefined, atOnce: boolean): readonly Json[] | undefined {
  const grid = (anchor: string, squares: ReturnType<typeof squaresAhead>): Json | undefined => {
    if (squares && !atOnce) no('damage square by square, with no word on whether it lands at once');
    return squares && { op: 'damage-grid', anchor, squares: squares.map((square) => ({ ...square })) };
  };
  if (selected?.kind === 'location') {
    const around = grid('target', squaresAround(effects, 'target'));
    return around && [around];
  }
  if (selected) return undefined;
  const ahead = grid('shot-origin', squaresAhead(effects));
  if (ahead) return [{ op: 'choose-direction' }, ahead];
  const [shotOnly] = effects;
  if (effects.length !== 1 || !isObject(shotOnly) || !is({ op: 'projectile', hit: '$hit' }, shotOnly)) return undefined;
  const impact = grid('impact', squaresAround(Array.isArray(shotOnly.hit) ? shotOnly.hit : [], 'projectile'));
  return impact && [{ op: 'choose-direction' }, { op: 'projectile' }, impact];
}

/** The caster's column from its player's back row on: the site of each square makes way for its controller's next one. */
const COLUMN: readonly JsonValue[] = (() => {
  const square = { anyOf: [{ term: 'site' }, { term: 'void' }] };
  const named = (index: number): Json[] => [{ term: 'ref', label: `$square${index}` }];
  const rows = [0, 1, 2, 3];
  return [
    ...rows.map((index) => ({ op: 'select', as: `$square${index}`, recipients: index === 0
      ? [square, { term: 'same', prop: 'column', as: [{ term: 'caster' }] }, { term: 'backRow' }]
      : [square, { term: 'inDirection', dir: 'forward', of: named(index - 1) }, { term: 'adjacent', of: named(index - 1) }] })),
    ...rows.map((index) => {
      const site = [{ term: 'at', of: named(index) }, { term: 'site' }];
      const who = [{ term: 'controller', of: site }];
      return { op: 'playSite', by: who, replace: site, recipients: [{ term: 'top', deck: 'atlas' }, { term: 'ownedBy', who }] };
    }),
  ];
})();

/** Damage that runs in from the left or right edge, with each column written out as the squares that lead to it. */
function wave(effects: readonly JsonValue[]): readonly number[] | undefined {
  const columns = effects.length / 2;
  if (!Number.isInteger(columns) || columns < 2 || columns > 5) return undefined;
  const ref = (index: number): Json[] => [{ term: 'ref', label: `$square${index}` }];
  const elsewhere = (index: number): Json => ({ term: 'same', prop: 'column', as: ref(index), not: true });
  const every = Array.from({ length: columns }, (_, index) => index);
  const found: Record<string, JsonValue> = {};
  const fits = matches([
    ...every.map((index) => ({ op: 'select', as: `$square${index}`, recipients: [
      { anyOf: [{ term: 'site' }, { term: 'void' }] },
      ...(index === 0 ? [{ term: 'n', n: 1 }, { term: 'edgeColumn' }]
        : [elsewhere(index - 1), ...(index > 1 ? [elsewhere(index - 2)] : []), { term: 'adjacent', of: ref(index - 1) }]),
    ] })),
    ...every.map((index) => ({ op: 'damage', n: `$n${index}`, recipients: [
      { term: 'atop', of: [{ term: 'same', prop: 'column', as: ref(index) }, { term: 'site' }] }, { term: 'unit' },
    ] })),
  ], effects as JsonValue[], found);
  return fits ? every.map((index) => amount(found[`n${index}`], 'damage')) : undefined;
}

/** Rows of sites that move, a ball that gathers units, and snow from several sites. */
function snowed(effects: readonly JsonValue[]): readonly Json[] | undefined {
  const shift = (dir: string): Json => ({ op: 'shiftRealm', dir, wrap: true });
  if (effects.length > 0 && [['north', 'south'], ['south', 'north']].some(([one, two]) =>
    is({ control: 'choose', n: 1, modes: [[shift(one!)], [shift(two!)]] }, effects[0]))) {
    const before: Before = {};
    return [
      { op: 'choose-direction', lengthways: true }, { op: 'shift-rows' }, ...effects.slice(1).flatMap((effect) => operations(effect, undefined, before, true)),
    ];
  }
  const gathered = [{ term: 'gathered' }];
  if (is([{
    op: 'projectile', piercing: true, gather: [{ term: 'unit' }, { term: 'caster', not: true }], hit: [],
    atStop: [{ op: 'damage', n: { quantity: 'count', of: gathered }, recipients: gathered }],
  }], effects as JsonValue[])) return [{ op: 'choose-direction' }, { op: 'snowball' }];
  const it = [{ term: 'it' }];
  const found: Record<string, JsonValue> = {};
  // 99 stands for any number.
  return matches([
    { op: 'select', recipients: [{ term: 'upTo', n: 99 }, { term: 'ally' }, { term: 'site' }] },
    { op: 'flow', from: it, dir: 'forward', carry: [{ term: 'region', r: 'surface' }, { term: 'unit' }], effects: [
      { op: 'damage', n: '$n', recipients: it }, { op: 'disable', recipients: it, duration: NAP },
    ] },
  ], effects as JsonValue[], found) ? [{ op: 'snowfall', amount: amount(found.n, 'damage'), disables: 'until-your-next-turn' }] : undefined;
}

/** Effects that only mean one thing together, as engine operations. Each list is matched from end to end. */
function series(card: VerifiedCard, effects: readonly JsonValue[], selected: Json | undefined): readonly Json[] | undefined {
  const found: Record<string, JsonValue> = {};
  const fits = (...pattern: readonly JsonValue[]): boolean => {
    for (const key of Object.keys(found)) delete found[key];
    return matches([...pattern], effects as JsonValue[], found);
  };
  const magic = card.type === 'magic';
  // What is too large for one square stays, as the engine has it for every site that moves.
  if (card.type === 'minion' && !selected && fits({
    op: 'swap', what: [{ term: 'here' }, { term: 'site' }], with: [{ term: 'n', n: 1 }, { term: 'adjacent' }, { term: 'other' }, { term: 'site' }], carrying: 'normalSize',
  })) return [{ op: 'choose-site', area: 'bordering-source' }, { op: 'swap-sites', site: 'chosen' }];
  const target = [{ term: 'target' }];
  const guard = { op: 'grant', amount: 1 };
  const gap = [{ term: 'it' }];
  if (card.type === 'avatar' && !selected && fits(
    { op: 'pullApart', line: ['row', 'column'], opens: 'void' }, { op: 'token', name: 'rubble', at: [...gap, { term: 'void' }] },
    { op: 'damage', n: '$n', by: gap, recipients: [{ term: 'nearby', of: gap }, { term: 'minion' }] },
  )) return [{ op: 'pull-apart', rubbleDamage: amount(found.n, 'damage') }];
  if (card.type === 'avatar' && selected?.kind === 'unit' && selected.unitKind === 'minion' && fits(
    { op: 'disable', recipients: target, duration: NAP }, { op: 'preventDamage', recipients: target, duration: NAP },
  )) {
    const duration = 'until-your-next-turn';
    return [{ op: 'disable', recipients: 'target', duration }, { ...guard, modifier: 'takes-no-damage', recipients: 'target', duration }];
  }
  if (card.type === 'minion' && !selected && fits(
    { op: 'grantKw', kw: 'stealth', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'unit' }] },
    { op: 'grantAbility', recipients: [{ term: 'it' }], ability: { kind: 'static', effects: [{ op: 'cantBe', act: 'disabled' }] } },
  )) {
    return [
      // The engine keeps both for minions only, so an Avatar is not offered.
      { op: 'choose-unit', relation: 'anywhere', kind: 'minion', alliedOnly: true }, { op: 'give-stealth', recipients: 'chosen' },
      { ...guard, modifier: 'cannot-be-disabled', recipients: 'chosen', duration: 'no-end' },
    ];
  }
  const at = { term: 'at', of: target };
  const disables = 'until-your-next-turn';
  // One sentence hurts and disables the same units, so it is one event.
  if (selected?.kind === 'location'
    && fits({ op: 'damage', n: '$n', recipients: '$who' }, { op: 'disable', recipients: '$who', duration: NAP })) {
    return [{ op: 'damage', amount: amount(found.n, 'damage'), recipients: group(found.who, 'damage', 'location', magic), disables }];
  }
  if (card.type === 'minion' && !selected && fits({ op: 'disable', recipients: '$who', duration: NAP })) {
    return [{ op: 'disable', recipients: group(found.who, '"disable"', undefined, magic), duration: disables }];
  }
  if (card.type === 'minion' && selected?.kind === 'unit' && selected.controller === 'enemy' && fits(
    { op: 'move', n: 1, toward: [{ term: 'here' }], recipients: target },
    {
      control: 'if', condition: { cond: 'exists', of: [{ term: 'tapped', not: true }, { term: 'target' }] },
      effects: [{ op: 'tap', recipients: target }],
    },
  )) return [{ op: 'step', recipients: 'target', within: 'closer-to-source', layer: 'same' }, { op: 'tap', recipients: 'target' }];
  if (card.type === 'minion' && !selected && fits({ op: 'move', to: [{ term: 'adjacent' }, { term: 'site' }, { term: 'water' }] })) {
    return [{ op: 'step', recipients: 'source', within: 'adjacent-water-site', layer: 'any' }];
  }
  if (card.type === 'minion' && !selected && fits({ op: 'silence', recipients: [{ term: 'nearby' }, { term: 'site' }], duration: NAP })) {
    return [{ op: 'suppress-sites', sites: 'near-source', how: 'silenced', duration: disables }];
  }
  const held = 'while-source-in-realm';
  if (card.type === 'minion' && selected?.kind === 'site' && fits(
    { op: 'silence', recipients: target, duration: WHILE_HERE }, { op: 'provideNone', r: 'threshold', recipients: target, duration: WHILE_HERE },
  )) return [{ op: 'suppress-sites', sites: 'target', how: 'silenced-without-affinity', duration: held }];
  // The minions come first: one that is lost because its site dries up is already disabled by then.
  if (card.type === 'minion' && !selected && fits(
    { op: 'disable', recipients: [{ term: 'here' }, { term: 'minion' }, { term: 'other' }], duration: UNTIL_GONE },
    { op: 'disable', recipients: [{ term: 'here' }, { term: 'site' }], duration: UNTIL_GONE },
  )) {
    return [
      { op: 'disable', recipients: { query: { area: 'source', kind: 'minion', excludeSource: true } }, duration: held },
      { op: 'suppress-sites', sites: 'source', how: 'disabled', duration: held },
    ];
  }
  if (card.type === 'minion' && !selected && fits(
    { op: 'draw', deck: 'spellbook', to: 'separateHand' }, { op: 'onlyCastBy', who: [{ term: 'self' }], recipients: [{ term: 'it' }] },
  )) return [{ op: 'draw-held-spell' }];
  // It gives up the site under it, and only then hurts everyone else there and around. The rules make that one event.
  const others = [{ term: 'other' }, { term: 'unit' }];
  if (card.type === 'minion' && !selected && fits(
    { op: 'sacrifice', recipients: [{ term: 'here' }, { term: 'site' }] },
    { control: 'if', condition: { cond: 'done' }, effects: [
      { op: 'damage', n: '$here', recipients: [{ term: 'at', of: [{ term: 'here' }, { term: 'site' }] }, ...others] },
      { op: 'damage', n: '$around', recipients: [{ term: 'at', of: [{ term: 'here', not: true }, { term: 'nearby' }, { term: 'site' }] }, ...others] },
    ] },
  )) {
    const [here, around] = [amount(found.here, 'damage'), amount(found.around, 'damage')];
    const squares = [-1, 0, 1].flatMap((forward) => [-1, 0, 1].map((side) => ({ amount: forward === 0 && side === 0 ? here : around, forward, side })));
    return [
      { op: 'sacrifice-site', site: 'source' }, { op: 'if', condition: { 'site-sacrificed': true }, then: 1 },
      { op: 'damage-grid', anchor: 'source', atSites: true, squares },
    ];
  }
  // A grid is one event by the rules. This one is printed on one side, so it turns and is never mirrored.
  const swung = card.type === 'minion' && !selected ? squaresTurned(effects) : undefined;
  if (swung) {
    const level = swung.every(({ amount: hit, forward, side }) =>
      swung.some((other) => other.amount === hit && other.forward === forward && other.side === -side));
    return [{ op: 'choose-direction' }, {
      op: 'damage-grid', anchor: 'shot-origin', ...(level ? {} : { oneSided: true }), squares: swung.map((square) => ({ ...square })),
    }];
  }
  if (card.type === 'minion' && !selected && fits(DRAW_OR_PLAY)) return [{ op: 'draw-or-play-site' }];
  if (card.type === 'site' && !selected) {
    const thrown = flung(effects);
    if (thrown) return thrown.effects as Json[];
    if (fits({ op: 'push', recipients: [
      { term: 'n', n: 1 }, { term: 'minion' },
      { term: 'at', of: [{ term: 'connected', via: [{ term: 'site' }, { term: 'word', word: 'river' }] }, { term: 'site' }] },
    ] })) {
      return [{ op: 'choose-unit', relation: 'source-rivers', kind: 'minion', optional: true }, { op: 'push', recipients: 'chosen' }];
    }
  }
  if (card.type === 'site' && !selected && fits({
    op: 'grantAbility', duration: { until: 'thisTurn' }, ability: {
      kind: 'replacement', trigger: [{ event: 'damaged', who: [{ term: 'nearby' }, { term: 'unit' }] }], effects: [{ op: 'addAmount', n: '$n' }],
    },
  })) return [{ op: 'raise-damage-nearby', amount: amount(found.n, 'raised damage') }];
  if (!magic) return undefined;
  if (selected?.kind === 'site' && selected.terrain === 'water' && fits(
    { op: 'move', n: 1, toward: target, recipients: [{ term: 'adjacent', of: target }, { term: 'minion' }] },
    { op: 'submerge', recipients: [at, { term: 'minion' }] },
  )) {
    return [
      { op: 'step', within: 'onto-target', layer: 'same', recipients: { query: { area: 'location', relation: 'adjacent', kind: 'minion' } } },
      { op: 'submerge', recipients: { query: { area: 'location', kind: 'minion' } } },
    ];
  }
  if (selected) return undefined;
  const area = [{ term: 'ref', label: '$area' }];
  // Leaving every site where it is counts as an order too, so the engine asks for no yes or no.
  if (fits(
    { op: 'select', as: '$area', recipients: [{ term: 'block', w: 2, h: 2 }, { term: 'site' }] },
    { control: 'may', effects: [{ op: 'rearrange', recipients: area }] },
    { op: 'burrow', recipients: [THINGS, { term: 'at', of: area }] },
  )) return [{ op: 'rearrange-area' }, { op: 'burrow-area' }];
  const runner = [{ term: 'ref', label: '$runner' }];
  const today = { until: 'thisTurn' };
  const trail = [{ term: 'location' }, { term: 'marked' }];
  const watch = (event: Json, ...then: readonly Json[]): Json => ({
    op: 'grantAbility', recipients: [{ term: 'you' }], duration: today, ability: { kind: 'triggered', trigger: [event], effects: then },
  });
  // It marks every place it leaves, and each stop burns what is marked and starts over.
  if (fits(
    { op: 'select', as: '$spell' }, { op: 'select', as: '$runner', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'unit' }] },
    { op: 'grantKw', kw: 'movement', n: '$steps', recipients: runner, duration: today },
    { op: 'cantBe', act: 'intercepted', recipients: runner, duration: today },
    watch({ event: 'leaves', who: runner, at: [{ term: 'location' }] }, { op: 'mark', recipients: [{ term: 'evObject' }] }),
    watch(
      { event: 'stops', who: runner },
      { op: 'damage', n: '$n', by: [{ term: 'ref', label: '$spell' }], recipients: [{ term: 'at', of: trail }, { term: 'unit' }] },
      { op: 'endEffect', recipients: trail },
    ),
  ) && found.spell !== found.runner) {
    return [
      { op: 'choose-unit', relation: 'anywhere', alliedOnly: true },
      { op: 'grant', amount: amount(found.steps, 'grant'), modifier: 'movement', recipients: 'chosen', duration: 'this-turn' },
      { ...guard, modifier: 'cannot-be-intercepted', recipients: 'chosen', duration: 'this-turn' },
      { op: 'fire-trail', recipients: 'chosen', amount: amount(found.n, 'damage') },
    ];
  }
  const snow = magic && !selected ? snowed(effects) : undefined;
  if (snow) return snow;
  const columns = wave(effects);
  if (columns) return [{ op: 'choose-direction', sideways: true }, { op: 'damage-wave', amounts: columns }];
  const it = [{ term: 'it' }];
  if (fits(
    { op: 'select', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'unit' }] },
    { op: 'strike', recipients: it, what: [{ term: 'at', of: it }, { term: 'site' }] },
    { op: 'damage', n: '$n', recipients: [
      { term: 'at', of: [{ term: 'nearby', of: it }, { term: 'site' }] }, { term: 'other', than: it }, { term: 'unit' },
    ] },
  )) {
    return [
      { op: 'choose-unit', relation: 'anywhere', alliedOnly: true }, { op: 'strike-own-site', striker: 'chosen' },
      { op: 'damage', amount: amount(found.n, 'damage'), recipients: { query: { area: 'others-near-chosen' } } },
    ];
  }
  // 99 steps are as far as it goes. An ally may be picked whether it is disabled or not, an enemy only while it is.
  if (effects.length > 0 && is({
    op: 'move', n: 99, dir: 'cardinal', by: 'forced', recipients: [
      { term: 'n', n: 1 }, { term: 'unit' }, { anyOf: [{ term: 'ally' }, { term: 'disabled' }] }, { anyOf: [{ term: 'ally' }, { term: 'enemy' }] },
    ],
  }, effects[0])) {
    const before: Before = {};
    return [
      { op: 'choose-unit', relation: 'anywhere', alliedOnly: true, orDisabledEnemy: true }, { op: 'choose-direction' }, { op: 'slide', recipients: 'chosen' },
      ...effects.slice(1).flatMap((effect) => operations(effect, undefined, before, true)),
    ];
  }
  if (fits(...COLUMN)) return [{ op: 'replace-sites', sites: 'column-forward' }];
  if (fits(
    { op: 'sacrifice', recipients: [{ term: 'n', n: 1 }, { term: 'ally' }, { term: 'site' }] },
    { control: 'if', condition: { cond: 'done' }, effects: [{ op: 'draw', n: '$n', deck: 'atlas' }] },
  )) {
    return [
      { op: 'choose-site', area: 'allied' }, { op: 'if', condition: { 'site-chosen': true }, then: 2 },
      { op: 'sacrifice-site', site: 'chosen' }, { op: 'draw', zone: 'atlas', count: amount(found.n, 'draw') },
    ];
  }
  // Measured from where the shot hit. Measured from the unit it hit, a large one would reach further, which the engine can't say.
  const hurt = { op: 'damage', n: '$n', recipients: [{ term: 'it' }] };
  const around = (of: string): Json => ({ op: 'disable', recipients: [{ term: 'adjacent', of: [{ term: of }] }, { term: 'unit' }], duration: NAP });
  if (fits({ op: 'projectile', hit: [hurt, around('it')] })) no('projectile: units around the unit it hit, not around the impact');
  if (fits({ op: 'projectile', hit: [hurt, around('projectile')] })) {
    return [
      { op: 'choose-direction' }, { op: 'projectile', amount: amount(found.n, 'projectile damage') },
      { op: 'disable', duration: disables, recipients: { query: { area: 'impact', relation: 'adjacent' } } },
    ];
  }
  // Both grids start from one square beside the caster, which gives the direction. The rules make a grid one event.
  const caster = [{ term: 'caster' }];
  const unit = { term: 'unit' };
  const anywhere = { anyOf: [{ term: 'site' }, { term: 'void' }] };
  const first = [{ term: 'ref', label: '$first' }];
  const beside = (word: string): Json => ({
    op: 'select', as: '$first',
    recipients: [anywhere, { term: 'n', n: 1 }, { term: word, of: caster, not: true }, { term: 'adjacent', of: caster }],
  });
  const atSite = (n: string, ...where: readonly JsonValue[]): Json => ({
    op: 'damage', n, recipients: [{ term: 'at', of: [...where, { term: 'site' }] }, { term: 'other', than: caster }, unit],
  });
  const square = (n: string, forward: number, side = 0): Json => ({ amount: amount(found[n], 'damage'), forward, side });
  // Straight on: what borders the first square and is not near the caster.
  if (fits(
    beside('at'), atSite('$a', { term: 'at', of: caster }), atSite('$b', { term: 'at', of: first }),
    atSite('$c', { term: 'nearby', of: caster, not: true }, { term: 'adjacent', of: first }),
  )) {
    return [{ op: 'choose-direction' }, {
      op: 'damage-grid', anchor: 'shot-origin', atSites: true, excludeCaster: true, squares: [square('a', 0), square('b', 1), square('c', 2)],
    }];
  }
  const region = { term: 'same', prop: 'region', as: caster };
  const rest = [anywhere, { term: 'place', of: caster, not: true }, { term: 'adjacent', of: first }];
  // The first square, and the three that border it apart from the caster's own.
  if (fits(
    beside('place'), { op: 'damage', n: '$a', recipients: [region, { term: 'at', of: first }, unit] },
    { op: 'damage', n: '$b', recipients: [region, { term: 'at', of: [...rest, { term: 'other', than: first }] }, unit] },
    { op: 'disable', recipients: [region, { term: 'at', of: rest }, unit], duration: NAP },
  )) {
    return [{ op: 'choose-direction' }, {
      op: 'damage-grid', anchor: 'shot-origin', disables, squares: [square('b', 1, -1), square('a', 1), square('b', 1, 1), square('b', 2)],
    }];
  }
  return undefined;
}

/** A program for the first time the minion enters each corner. */
const CORNER = {
  kind: 'triggered', trigger: [{ event: 'enters', who: [{ term: 'self' }], at: [{ term: 'corner' }] }],
  limit: { limit: 'nth', n: 1, period: 'game', per: 'corner' },
};

/** A minion that the card flies to is picked as the ability starts, like a target. What then happens to it follows that pick. */
function flown(list: readonly JsonValue[], target: JsonValue | undefined): Readonly<{ list: readonly JsonValue[]; target: JsonValue | undefined }> {
  const [first, ...rest] = list;
  const found: Record<string, JsonValue> = {};
  if (target !== undefined || !matches({ op: 'move', by: 'flying', to: '$who' }, first!, found)) return { list, target };
  const one = { term: 'n', n: 1 };
  const who = terms(found.who!, 'flight');
  if (!who.some((term) => is(one, term)) || !who.some((term) => is({ term: 'ally' }, term))) return { list, target };
  const aim = [{ term: 'target' }];
  const then = rest.map((effect) => (isObject(effect) && is([{ term: 'it' }], effect.recipients) ? { ...effect, recipients: aim } : effect));
  return { list: [{ op: 'move', by: 'flying', to: aim }, ...then], target: [who.filter((term) => !is(one, term))] };
}

function abilityFacts(card: VerifiedCard, ability: JsonValue, extensions: Extensions, atOnce: boolean, ids: CardIds): Json {
  if (!isObject(ability)) return no('unreadable ability');
  if (ability.kind === 'extension') {
    only(ability, 'extension', 'kind', 'shape', 'file');
    return aimed(extensions[String(ability.shape)] ?? no(`extension ${String(ability.shape)}`));
  }
  const fact = named(card, ability) ?? rare(card, [ability], ids);
  if (fact) return fact;
  const { effects, target: declared, ...shell } = ability;
  const given = Array.isArray(effects) && effects.length > 0 ? effects : no('an ability with no effects');
  const { list, target } = flown(given, declared);
  if (shell.kind === 'static') {
    const { condition, ...rest } = shell;
    if (target !== undefined || !is({ kind: 'static' }, rest)) no('a static ability with more to it');
    return continuous(card, condition, list, ids);
  }
  if (card.type === 'minion' && target === undefined && is(CORNER, shell)) {
    const before: Before = {};
    const program = { effects: list.flatMap((effect) => operations(effect, undefined, before, false)) };
    return { atEntersPlaceProgram: { who: 'self', place: 'corner', limit: 'first-per-place', program } };
  }
  const called: Record<string, JsonValue> = {};
  if (card.type === 'site' && target === undefined
    && matches({ kind: 'triggered', trigger: [{ event: 'genesis' }], condition: { cond: 'threshold', e: '$e', n: '$n' } }, shell, called)
    && matches([{ control: 'may', effects: [{ op: 'cast', free: false, to: [{ term: 'here' }], recipients: KEPT }] }], list, called)
    && ELEMENTS.includes(String(called.e))) {
    return { genesisProgram: { effects: [{
      op: 'cast-from-collection', card: cardId(called.name, ids), requires: { affinity: called.e!, atLeast: amount(called.n, 'affinity') },
    }] } };
  }
  // From below it comes up where an enemy steps onto one of its controller's sites.
  const below = { cond: 'exists', of: [{ term: 'region', r: 'underground' }, { term: 'self' }] };
  const watched = [{ term: 'atop', of: [{ term: 'ally' }, { term: 'nearby' }, { term: 'site' }] }, { term: 'location' }];
  const steps = [{ event: 'enters', who: [{ term: 'enemy' }, { term: 'unit' }], at: watched }];
  if (card.type === 'minion' && target === undefined && is({ kind: 'triggered', trigger: steps, condition: below }, shell)
    && is([{ control: 'may', effects: [{ op: 'move', to: [{ term: 'evObject' }] }] }], list)) {
    const program = { effects: [{ op: 'may', then: 1 }, { op: 'emerge' }] };
    return { atEntersPlaceProgram: { who: 'enemy', place: 'own-site-nearby', limit: 'every-time', program } };
  }
  // With nobody named, a spell heals its caster's controller. The engine has that only as all the spell does.
  const healed: Record<string, JsonValue> = {};
  if (card.type === 'magic' && target === undefined && is({ kind: 'spell' }, shell) && matches([{ op: 'heal', n: '$n' }], list, healed)) {
    return { healController: amount(healed.n, 'heal') };
  }
  const sites = target === undefined ? joined(card, shell, list) : undefined;
  if (sites) return sites;
  const starts = momentary(card, shell, target, list, ids);
  if (starts) return starts;
  const problems: string[] = [];
  const attempt = <T>(work: () => T): T | undefined => {
    try { return work(); } catch (error) {
      if (!(error instanceof NoForm)) throw error;
      problems.push(error.message);
      return undefined;
    }
  };
  const place = attempt(() => entry(card, shell));
  const strikes = attempt(() => strikeOrSelf(card, target, list));
  if (strikes && place !== undefined && place !== 'activatedProgram') return { [place]: strikes };
  const selected = target === undefined ? undefined : attempt(() => selection(target, card.type === 'magic'));
  const before: Before = { ids, ...(card.type === 'minion' && selected?.relation === 'adjacent' ? { beside: true } : {}) };
  const together = attempt(() => (target === undefined ? fetched(card, place, list, ids) : undefined) ?? series(card, list, selected));
  const ops = together ?? attempt(() => pattern(list, selected, atOnce)) ?? list.flatMap((effect) => attempt(() => operations(effect, selected && String(selected.kind), before, place === 'effectProgram')) ?? []);
  // A target that nothing uses, or an area with no target, would quietly change what the card does.
  const uses = (word: string): boolean => JSON.stringify(ops).includes(`"${word}"`)
    || ops.some((op) => op.op === 'damage-grid' && op.anchor === 'target');
  if (selected && !uses('target') && (selected.kind === 'unit' || selected.kind === 'minion-or-artifact' || !uses('location'))) problems.push('a target its effects do not use');
  if (problems.length > 0) return no(problems.join('; '));
  const program = { effects: ops, ...(selected ? { selection: selected } : {}) };
  return { [place!]: place === 'activatedProgram' ? { ...activation(card, shell), program } : program };
}

/** `mainCopies` says how many the decks play, which is not about the rules. */
const ROW = new Set(['abilities', 'basis', 'cardId', 'decks', 'keywords', 'mainCopies', 'n', 'name', 'notes', 'provenance', 'stats', 'type', 'uses']);

/** What a person found a card's note to say: something the converter acts on, or nothing that its abilities don't say. */
export type NoteMeaning = 'nothing-more' | 'squares-at-once';

/** Engine data for shapes that the checked notation could not say, by shape name. */
export type Extensions = Readonly<Record<string, Json>>;

/**
 * Turns one checked translation into engine data. It works part by part and knows no card names.
 * A part with no engine form refuses the whole card: it is never loaded with that part missing.
 */
export function convertCard(printed: VerifiedCard, extensions: Extensions = {}, note?: NoteMeaning, ids: CardIds = {}): Conversion {
  // An Automaton is an artifact that is a minion, and the rules of a minion come first.
  const both = printed.type === 'artifact' && Array.isArray(printed.stats.subtypes) && printed.stats.subtypes.includes('Automaton');
  const card: VerifiedCard = both ? { ...printed, type: 'minion' } : printed;
  const reasons: string[] = [];
  const fail = (reason: string): void => { reasons.push(reason); };
  const facts: Record<string, JsonValue> = { ...characteristics(card, fail), ...(both ? { alsoArtifact: true } : {}) };
  const add = (name: string, work: () => Json): void => {
    try {
      for (const [key, value] of Object.entries(work())) {
        // What goes on all the time goes on together, whichever ability says it.
        const held = facts[key];
        const same = isObject(held) && isObject(value) && canonicalJson(held.condition ?? null) === canonicalJson(value.condition ?? null);
        if (key === 'staticProgram' && same && isObject(held) && isObject(value)) {
          facts[key] = { ...held, effects: [...held.effects as JsonValue[], ...value.effects as JsonValue[]] };
          continue;
        }
        if (key in facts) no(`a second ${key}`);
        facts[key] = value;
      }
    } catch (error) {
      if (!(error instanceof NoForm)) throw error;
      fail(`${name}: ${error.message}`);
    }
  };
  const unread = Object.keys(card).find((key) => !ROW.has(key));
  if (unread !== undefined) fail(`its row has an unknown field, ${unread}`);
  const said = (value: JsonValue | undefined): boolean => value !== undefined && value !== null && !(Array.isArray(value) && value.length === 0);
  if (said(card.notes) && note === undefined) fail('it has a note that a person must read');
  // Open points are only closed by a supplied extension. Those with open points of their own are never supplied.
  const extended = card.abilities.some((ability) => isObject(ability) && ability.kind === 'extension');
  if (!extended && isObject(card.provenance)
    && ['newShapes', 'openPoints', 'unsettledClauses'].some((key) => said((card.provenance as Json)[key]))) fail('its translation has open points');
  card.keywords.forEach((keyword, index) => { add(`keyword ${index + 1}`, () => keywordFacts(card, keyword)); });
  const together = whole(card, ids);
  let form: Awakened['form'] | undefined;
  add('its minion form', () => {
    const awake = awakened(card, ids);
    form = awake?.form;
    return awake?.facts ?? {};
  });
  if (card.type === 'site' && form === undefined && [card.stats.attack, card.stats.defense].some(said)) fail('a site with power');
  if (facts.trap === true) {
    add('its abilities', () => trap(card, ids));
  } else if (together) add('its abilities', () => together);
  else if (form === undefined) card.abilities.forEach((ability, index) => { add(`ability ${index + 1}`, () => abilityFacts(card, ability, extensions, note === 'squares-at-once', ids)); });
  if (note === 'squares-at-once' && !JSON.stringify(facts).includes('"damage-grid"')) fail('its note is about damage squares it does not have');
  return reasons.length > 0 ? { card: card.name, reasons, status: 'refused' } : {
    card: card.name, facts, ...(form === undefined ? {} : { forms: Object.fromEntries([form]) }), status: 'converted',
  };
}
