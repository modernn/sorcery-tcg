import { type JsonValue } from '../../authority/canonical-json.ts';
import { matches, type VerifiedCard } from './generate.ts';

type Json = Readonly<Record<string, JsonValue>>;
type Found = Readonly<Record<string, JsonValue>>;

export type Conversion = Readonly<{ card: string }> & (
  | Readonly<{ status: 'converted'; facts: Json }>
  /** Every part that has no engine form. The card must not be loaded. */
  | Readonly<{ status: 'refused'; reasons: readonly string[] }>
);

/** An ability shell, its target and its effects each match one rule exactly, or the card is refused. */
export type EffectRule = Readonly<{ effect: JsonValue; ops: (found: Found) => readonly Json[] }>;
export type TargetRule = Readonly<{ target: JsonValue; selection: Json }>;
export type AbilityRule = Readonly<{
  types: readonly string[];
  ability: Json;
  /** Facts for the whole ability, when its effects have no program form. */
  facts: (found: Found) => Json;
}>;
export type EntryRule = Readonly<{ type: string; ability: Json; place: (program: Json, found: Found) => Json }>;
export type Rules = Readonly<{
  abilities: readonly AbilityRule[];
  effects: readonly EffectRule[];
  entries: readonly EntryRule[];
  keywords: readonly Readonly<{ keyword: Json; facts: (found: Found) => Json }>[];
  targets: readonly TargetRule[];
}>;

const STATS = new Set(['attack', 'cost', 'defense', 'elements', 'life', 'rarity', 'subtypes', 'threshold']);
const ELEMENTS = ['earth', 'fire', 'water', 'air'];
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
  const number = (key: string): number => {
    const value = stats[key];
    if (typeof value === 'number' && Number.isInteger(value) && value >= 0) return value;
    fail(`${key} is blank or not a whole number`);
    return 0;
  };
  const threshold = isObject(stats.threshold) ? { ...NONE, ...stats.threshold } : NONE;
  if (Object.keys(threshold).length !== 4 || Object.values(threshold).some((value) => !Number.isInteger(value))) fail('threshold is unreadable');
  const words = (key: string): string[] => {
    const value = stats[key] ?? [];
    if (!Array.isArray(value) || value.some((item) => typeof item !== 'string')) { fail(`${key} is unreadable`); return []; }
    return value as string[];
  };
  const elements = words('elements').map((element) => element.toLowerCase()).filter((element) => element !== 'none');
  if (elements.some((element) => !ELEMENTS.includes(element))) fail('elements are unreadable');
  const inOrder = ELEMENTS.filter((element) => elements.includes(element));
  const subtypes = [...new Set(words('subtypes'))].sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  const ordinary = String(stats.rarity).toLowerCase() === 'ordinary' ? { ordinary: true } : {};
  switch (type) {
    case 'minion': return {
      attack: number('attack'), cardType: type, defense: number('defense'), elements: inOrder, manaCost: number('cost'),
      ...ordinary, subtypes, thresholds: threshold,
    };
    case 'site': return { cardType: type, elements: inOrder, ...ordinary, ...(subtypes.length > 0 ? { subtypes } : {}) };
    case 'avatar': return {
      attack: number('attack'), cardType: type, defense: number('defense'), drawSpell: false,
      ...(typeof stats.life === 'number' ? { life: stats.life } : {}),
    };
    case 'magic': case 'aura': return { cardType: type, manaCost: number('cost'), thresholds: threshold };
    case 'artifact': fail('artifacts have no converter yet'); return {};
    default: fail(`unknown card type ${type}`); return {};
  }
}

export function convertCard(card: VerifiedCard, rules: Rules): Conversion {
  const reasons: string[] = [];
  const fail = (reason: string): void => { reasons.push(reason); };
  const facts: Record<string, JsonValue> = { ...characteristics(card, fail) };
  const merge = (added: Json, from: string): void => {
    for (const [key, value] of Object.entries(added)) {
      if (key in facts) fail(`${from}: two parts of the card both need ${key}`);
      else facts[key] = value;
    }
  };

  for (const keyword of card.keywords) {
    const found = {};
    const rule = rules.keywords.find((candidate) => matches(candidate.keyword, keyword, found));
    if (rule) merge(rule.facts(found), label(keyword));
    else fail(`keyword ${label(keyword)}: no engine form`);
  }

  card.abilities.forEach((ability, index) => {
    const name = `ability ${index + 1}`;
    if (!isObject(ability)) { fail(`${name} is unreadable`); return; }
    for (const rule of rules.abilities) {
      const found = {};
      if (rule.types.includes(card.type) && matches(rule.ability, ability, found)) { merge(rule.facts(found), name); return; }
    }
    const { effects, target, ...shell } = ability;
    const shellFound = {};
    const entry = rules.entries.find((rule) => rule.type === card.type && matches(rule.ability, shell, shellFound));
    if (!entry) fail(`${name} (${label(shell)}): no engine form for how it starts`);
    const selected = target === undefined ? undefined : rules.targets.find((rule) => matches(rule.target, target, {}));
    if (target !== undefined && !selected) fail(`${name}: no engine form for its target`);
    const ops: Json[] = [];
    for (const effect of Array.isArray(effects) ? effects : []) {
      const found = {};
      const rule = rules.effects.find((candidate) => matches(candidate.effect, effect, found));
      if (rule) ops.push(...rule.ops(found));
      else fail(`${name} ${label(effect)}: no engine form`);
    }
    if (ops.length === 0 && reasons.length === 0) fail(`${name} has no effects`);
    // A target that no operation uses would quietly change what the card does.
    if (selected && !JSON.stringify(ops).includes('"target"') && !JSON.stringify(ops).includes('"location"')) {
      fail(`${name}: its target is not used by its effects`);
    }
    if (entry && ops.length > 0) {
      const program: Json = { ...(selected ? { selection: selected.selection } : {}), effects: ops };
      merge(entry.place(program, shellFound), name);
    }
  });
  return reasons.length > 0 ? { card: card.name, reasons, status: 'refused' } : { card: card.name, facts, status: 'converted' };
}
