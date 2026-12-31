import { z } from 'zod';

import { canonicalJson, type JsonValue } from '../../authority/canonical-json.ts';
import { scenarioSchema, type Scenario } from './scenario.ts';

/** One card's checked translation, as the private verified files store it. */
export type VerifiedCard = Readonly<{
  name: string;
  type: string;
  stats: Json;
  keywords: readonly JsonValue[];
  abilities: readonly JsonValue[];
  /** What the notation could not say. */
  notes?: JsonValue;
  provenance?: JsonValue;
}>;
type Json = Readonly<Record<string, JsonValue>>;
type Values = Readonly<Record<string, JsonValue>>;

const json = z.json();
const open = z.record(z.string(), json);
/** Fields that a template shares with a scenario. Strings starting with "=" are sums, "@" names a place. */
const body = {
  avatars: open.optional(), mana: json.optional(), affinity: open.optional(), cards: open.default({}),
  realm: z.array(open).default([]), hand: z.array(json).default([]), clear: z.array(json).default([]),
  rubble: z.array(json).default([]),
  picks: z.array(json).default([]), then: open.default({}),
};
const nearMiss = z.strictObject({
  variant: z.string().min(1),
  mana: json.optional(), affinity: open.optional(), cards: open.optional(), realm: z.array(open).optional(),
  hand: z.array(json).optional(), rubble: z.array(json).optional(), picks: z.array(json).optional(),
  /** `refused`: the play must not be offered. `changes`: it is legal, with this result instead. */
  expect: z.enum(['refused', 'changes']),
  then: open.optional(),
}).refine((value) => (value.expect === 'changes') === (value.then !== undefined), 'only "changes" has a result');
const common = { name: z.string().min(1), rules: z.array(z.string().min(1)).min(1), author: z.string().min(1) };

const entryTemplate = z.strictObject({
  ...common, ...body, kind: z.literal('entry'),
  /** `type` is the card type, `ability` the ability without its target and effects. Null: a card with no abilities. */
  match: z.strictObject({ type: z.string(), ability: open.nullable() }),
  places: z.record(z.string(), z.string()),
  /** Omitted when the ability happens by itself after `before`. */
  move: open,
  nearMisses: z.array(nearMiss).default([]),
});
const effectTemplate = z.strictObject({
  ...common, ...body, kind: z.literal('effect'),
  match: z.strictObject({ target: z.array(json).optional(), effect: open }),
  nearMisses: z.array(nearMiss).default([]),
});
const sceneTemplate = z.strictObject({
  ...common, kind: z.literal('scene'),
  match: z.union([
    /** `with` and `without` name other keywords the card must have, or must not have. */
    z.strictObject({ keyword: open, with: z.array(z.string()).optional(), without: z.array(z.string()).optional() }),
    z.strictObject({ type: z.string(), ability: open }),
  ]),
  places: z.record(z.string(), z.string()).default({}),
  scenes: z.array(open).min(1),
});
export const templateSchema = z.discriminatedUnion('kind', [entryTemplate, effectTemplate, sceneTemplate]);
export type Template = z.output<typeof templateSchema>;
type Entry = z.output<typeof entryTemplate>;
type Effect = z.output<typeof effectTemplate>;
type NearMiss = z.output<typeof nearMiss>;

export type GeneratedChecks = Readonly<{
  card: string;
  scenarios: readonly Scenario[];
  /** Parts of the card that no template covers. A card with gaps is never reported as passing. */
  gaps: readonly string[];
  /** Names of the templates used, so that each template's reach can be counted. */
  templates: readonly string[];
}>;

function isObject(value: JsonValue | undefined): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Strict: a detail in the card data that the pattern does not name means no match. "$n" captures a value. */
export function matches(pattern: JsonValue, value: JsonValue | undefined, found: Record<string, JsonValue>): boolean {
  if (typeof pattern === 'string' && pattern.startsWith('$')) {
    if (value === undefined) return false;
    const name = pattern.slice(1);
    if (name in found) return canonicalJson(found[name]!) === canonicalJson(value);
    found[name] = value;
    return true;
  }
  if (Array.isArray(pattern)) {
    if (!Array.isArray(value) || value.length !== pattern.length) return false;
    // Selector terms all have to hold, so their order carries no meaning.
    const unordered = pattern.every((item) => isObject(item) && ('term' in item || 'anyOf' in item));
    if (!unordered) return pattern.every((item, index) => matches(item, value[index], found));
    const left = [...value];
    return pattern.every((item) => {
      const index = left.findIndex((candidate) => {
        const trial = { ...found };
        if (!matches(item, candidate, trial)) return false;
        Object.assign(found, trial);
        return true;
      });
      if (index >= 0) left.splice(index, 1);
      return index >= 0;
    });
  }
  if (isObject(pattern)) {
    if (!isObject(value)) return false;
    const keys = Object.keys(pattern);
    return keys.length === Object.keys(value).length && keys.every((key) => matches(pattern[key]!, value[key], found));
  }
  return pattern === value;
}

/** Sums and differences of whole numbers and captured names, such as "=n+1" or "=-cost". "=cost|3" is the larger. */
export function calculate(text: string, values: Values): number {
  if (text.includes('|')) return Math.max(...text.split('|').map((part) => calculate(part, values)));
  const terms = text.match(/[+-]?[^+-]+/gu) ?? [];
  if (terms.join('') !== text || terms.length === 0) throw new Error(`cannot read "=${text}"`);
  return terms.reduce((total, term) => {
    const sign = term.startsWith('-') ? -1 : 1;
    const name = term.replace(/^[+-]/u, '').trim();
    const value = /^\d+$/u.test(name) ? Number(name) : values[name];
    if (typeof value !== 'number') throw new Error(`"${name}" is not a number in this card's data`);
    return total + sign * value;
  }, 0);
}

function fill(value: JsonValue, values: Values, places: Readonly<Record<string, string>>): JsonValue {
  if (typeof value === 'string') {
    if (value.startsWith('=')) return calculate(value.slice(1), values);
    if (value.startsWith('$')) {
      const found = values[value.slice(1)];
      if (found === undefined) throw new Error(`nothing captured for "${value}"`);
      return found;
    }
    return value.replace(/^@([a-zA-Z]+)/u, (_, name: string) => {
      const place = places[name];
      if (place === undefined) throw new Error(`the entry has no place called "${name}"`);
      return place;
    });
  }
  if (Array.isArray(value)) return value.map((item) => fill(item, values, places));
  if (isObject(value)) return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, fill(item, values, places)]));
  return value;
}

/** Two effects may both move a number. Anything else touching the same thing needs a hand-made scene. */
function combine(results: readonly Json[]): Json {
  const total: Record<string, JsonValue> = {};
  for (const result of results) {
    for (const [path, want] of Object.entries(result)) {
      const have = total[path];
      if (have === undefined) total[path] = want;
      else if (isObject(have) && isObject(want) && typeof have.by === 'number' && typeof want.by === 'number') {
        total[path] = { by: have.by + want.by };
      } else throw new Error(`two parts of the card both change ${path}`);
    }
  }
  return total;
}

function unite(parts: readonly Json[], what: string): Json {
  const all: Record<string, JsonValue> = {};
  for (const [name, value] of parts.flatMap((part) => Object.entries(part))) {
    if (name in all && canonicalJson(all[name]!) !== canonicalJson(value)) throw new Error(`two parts of the card need a different ${what} "${name}"`);
    all[name] = value;
  }
  return all;
}

function numbers(card: VerifiedCard): Record<string, JsonValue> {
  const { cost, attack, defense, life, threshold } = card.stats;
  return {
    cost: typeof cost === 'number' ? cost : 0,
    ...(typeof attack === 'number' ? { attack } : {}), ...(typeof defense === 'number' ? { defense } : {}),
    ...(typeof life === 'number' ? { life } : {}),
    threshold: threshold ?? {},
  };
}

function slug(text: string): string {
  return text.normalize('NFKD').toLowerCase().replaceAll(/[^a-z0-9]+/gu, '-').replaceAll(/^-|-$/gu, '');
}

export function generateChecks(card: VerifiedCard, templates: readonly Template[]): GeneratedChecks {
  const scenarios: Scenario[] = [];
  const gaps: string[] = [];
  const used = new Set<string>();
  const stats = numbers(card);

  const add = (label: string, variant: string, pieces: readonly string[], author: string, rules: readonly string[], parts: JsonValue): void => {
    const base = [slug(card.name), label, slug(variant)].join('/');
    // Two sets of boards may use the same words for a variant.
    const same = scenarios.filter(({ id: used }) => used === base || used.startsWith(`${base}/`)).length;
    const id = same === 0 ? base : `${base}/${same + 1}`;
    scenarios.push(scenarioSchema.parse({
      version: 1, id, pieces, variant, subject: 'subject', provenance: { author, rules: [...new Set(rules)] }, ...(parts as Json),
    }));
  };

  const compose = (label: string, entry: Entry, effects: readonly Readonly<{ template: Effect; values: Values }>[], entryValues: Values): void => {
    const { places } = entry;
    const all = [{ template: entry as Entry | Effect, values: entryValues }, ...effects];
    const pieces = all.map(({ template }) => template.name);
    const rules = all.flatMap(({ template }) => template.rules);
    const affinity = entry.affinity ?? stats.threshold as Json;
    /** Fills every part, with at most one part swapped for its near miss. */
    const build = (variant: string, changed?: Readonly<{ at: number; miss: NearMiss }>): void => {
      const part = <K extends 'cards' | 'realm' | 'hand' | 'picks' | 'rubble' | 'then'>(key: K) => all.map(({ template, values }, index) =>
        fill((changed?.at === index ? changed.miss[key] : undefined) ?? template[key], values, places));
      const single = (key: 'mana' | 'affinity', fallback: JsonValue): JsonValue => {
        const miss = changed?.miss[key];
        return miss === undefined ? fill(fallback, entryValues, places) : fill(miss, all[changed!.at]!.values, places);
      };
      const seats = part('realm').flat() as Json[];
      const cards = unite(part('cards') as Json[], 'card');
      const move = { ...fill(entry.move, entryValues, places) as Json, picks: part('picks').flat() };
      const mana = Math.max(1, Number(single('mana', entry.mana ?? '=cost')));
      const refused = changed?.miss.expect === 'refused';
      add(label, variant, pieces, entry.author, rules, {
        ...(entry.avatars === undefined ? {} : { avatars: entry.avatars }),
        mana, affinity: single('affinity', affinity), cards,
        realm: seats, hand: part('hand').flat(), clear: fill(entry.clear, entryValues, places), rubble: part('rubble').flat(),
        ...(refused ? { refuses: [move] } : { when: [move], then: combine(part('then') as Json[]) }),
      });
    };
    build('works');
    all.forEach(({ template }, at) => template.nearMisses.forEach((miss) => {
      // With no mana cost there is no smaller payment to refuse.
      if (miss.mana !== undefined && Number(fill(miss.mana, all[at]!.values, places)) < 1) return;
      build(miss.variant, { at, miss });
    }));
    for (const { template } of all) used.add(template.name);
  };

  const attempt = (label: string, run: () => void): void => {
    const kept = scenarios.length;
    try {
      run();
    } catch (error) {
      scenarios.length = kept;
      gaps.push(`${label}: ${error instanceof Error ? error.message : String(error)}`);
    }
  };
  const scenes = (label: string, test: (template: Extract<Template, { kind: 'scene' }>, found: Record<string, JsonValue>) => boolean): boolean => {
    // Every set of boards that fits is run. A later one adds to an earlier one and never replaces it.
    let any = false;
    for (const template of templates) {
      if (template.kind !== 'scene') continue;
      const found = { ...stats };
      if (!test(template, found)) continue;
      attempt(label, () => {
        for (const scene of template.scenes) {
          const { variant, ...rest } = fill(scene, found, template.places) as Json;
          add(label, String(variant), [template.name], template.author, template.rules, { affinity: stats.threshold ?? {}, ...rest });
        }
        used.add(template.name);
      });
      any = true;
    }
    return any;
  };
  const entryFor = (ability: Json | null): Readonly<{ entry: Entry; values: Values }> | undefined => {
    for (const template of templates) {
      const values = { ...stats };
      if (template.kind === 'entry' && template.match.type === card.type
        && (ability === null ? template.match.ability === null
          : template.match.ability !== null && matches(template.match.ability, ability, values))) return { entry: template, values };
    }
    return undefined;
  };

  // The card itself: what it costs and what enters. Spells do nothing apart from their ability.
  if (card.type !== 'magic' && card.type !== 'avatar') {
    const plain = entryFor(null);
    const quiet = !card.abilities.some((ability) => isObject(ability) && ability.kind !== 'activated' && ability.kind !== 'static');
    if (!plain) gaps.push(`entering play as ${card.type}: no template`);
    else if (quiet) attempt('enters', () => compose('enters', plain.entry, [], plain.values));
  }
  const has = (name: string): boolean => card.keywords.some((keyword) => isObject(keyword) && keyword.keyword === name);
  card.keywords.forEach((keyword, index) => {
    const label = `keyword-${index + 1}`;
    if (!scenes(label, (template, found) => 'keyword' in template.match && matches(template.match.keyword, keyword, found)
      && (template.match.with ?? []).every(has) && !(template.match.without ?? []).some(has))) {
      gaps.push(`keyword ${isObject(keyword) ? String(keyword.keyword) : 'unknown'}: no template`);
    }
  });
  card.abilities.forEach((ability, index) => {
    const label = `ability-${index + 1}`;
    if (!isObject(ability)) { gaps.push(`${label}: unreadable`); return; }
    if (scenes(label, (template, found) => 'ability' in template.match && template.match.type === card.type
      && matches(template.match.ability, ability, found))) return;
    const { effects, target, ...shell } = ability;
    const entry = entryFor(shell);
    if (!entry) gaps.push(`${label} (${String(shell.kind)}): no template for how it starts`);
    const chosen: { template: Effect; values: Values }[] = [];
    let complete = entry !== undefined;
    for (const effect of Array.isArray(effects) ? effects : []) {
      const found = templates.flatMap((template) => {
        const values = { ...stats };
        return template.kind === 'effect' && matches(template.match.effect, effect, values)
          && (template.match.target === undefined ? target === undefined || chosen.length > 0
            : matches(template.match.target, target, values)) ? [{ template, values }] : [];
      })[0];
      if (found) chosen.push(found);
      else {
        complete = false;
        const name = isObject(effect) ? String(effect.op ?? Object.keys(effect)[0]) : 'unknown';
        gaps.push(`${label} ${name}: no template for this form`);
      }
    }
    if (complete && entry) {
      if (chosen.length === 0) gaps.push(`${label}: no effects to check`);
      else attempt(label, () => compose(label, entry.entry, chosen, entry.values));
    }
  });
  return { card: card.name, scenarios, gaps, templates: [...used].sort() };
}
