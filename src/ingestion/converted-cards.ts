import { z } from 'zod';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { assertOfficialDetailsCovered, type PrivateCardSnapshot, type ReviewedOfficialDetails } from '../authority/private-cards.ts';
import type { NormalizedCard } from '../authority/schemas.ts';
import { readBoundedWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { tokenDependencies, validateCardDefinition, type GameCardDefinition } from '../engine/game.ts';
import { assertPrintedCardFacts, type PresetCardBinding } from './preset-card-pool.ts';

const identity = { cardId: z.string().min(1).max(256), name: z.string().min(1).max(256) };
/** The file the card converter writes. */
const convertedCardsSchema = z.object({
  schemaVersion: z.literal(1),
  status: z.literal('unreviewed'),
  cards: z.array(z.object({ ...identity, facts: z.record(z.string(), z.unknown()),
    forms: z.record(z.string().min(1).max(256), z.record(z.string(), z.unknown())).optional() })).max(10_000),
  refused: z.array(z.object(identity)).max(10_000),
});

const officialDetailsSchema = z.object({
  cards: z.array(z.object({
    name: identity.name, keywords: z.array(z.string().min(1).max(200)).max(100), umbrellas: z.array(z.string().min(1).max(200)).max(100),
  })).max(10_000),
});
/** Official keywords and umbrellas that someone has read beside the card's text, by card name. */
export type OfficialDetails = ReadonlyMap<string, ReviewedOfficialDetails>;

export function parseOfficialDetails(input: unknown): OfficialDetails {
  const { cards } = officialDetailsSchema.parse(input);
  const details = new Map(cards.map(({ keywords, name, umbrellas }) => [name, { keywords, umbrellas }]));
  if (details.size !== cards.length) throw new Error('a card is listed twice in the file of official details');
  return details;
}

/** What was read for this card, in the snapshot's order. A list that isn't the same words stays as it was read, and is then refused. */
function detailsFor(source: NormalizedCard, details: OfficialDetails | undefined): ReviewedOfficialDetails | undefined {
  const read = details?.get(source.name);
  if (!read) return undefined;
  const order = (field: 'keywords' | 'umbrellas'): readonly string[] => {
    const printed = source.officialDetails?.[field] ?? [];
    return canonicalJson([...printed].sort()) === canonicalJson([...read[field]].sort()) ? printed : read[field];
  };
  return { keywords: order('keywords'), umbrellas: order('umbrellas') };
}

/** Words of a minion's name that some card asks about. No card has them as a subtype. */
const NAME_WORDS = ['Dame', 'Knight', 'Knights', 'Sir', 'Townsfolk'];

export function askedNameWords(name: string): string[] {
  const words = new Set(name.split(/[^\p{L}]+/u));
  return NAME_WORDS.filter((word) => words.has(word));
}

/** Other cards now ask for a card's rarity and name. Older reviewed entries don't say them, and the snapshot does. */
function withAskedFacts(definition: GameCardDefinition, { name, rarity }: NormalizedCard): GameCardDefinition {
  if (!['minion', 'magic', 'aura', 'artifact', 'site'].includes(definition.cardType)) return definition;
  const facts = definition as unknown as Readonly<Record<string, JsonValue | undefined>>;
  const asked = definition.cardType === 'minion' ? askedNameWords(name) : [];
  return {
    ...definition,
    ...(rarity && facts.rarity === undefined ? { rarity, ...(rarity === 'ordinary' ? { ordinary: true } : {}) } : {}),
    ...(asked.length > 0 && facts.nameWords === undefined ? { nameWords: asked } : {}),
  } as GameCardDefinition;
}

/**
 * The reviewed cards that hold for another snapshot too: the card is the same there, its text included, and
 * any official keywords were read. Every other card loses its entry. Nothing here changes the reviewed file.
 */
export function carryReviewedCards(
  existing: ReadonlyMap<string, PresetCardBinding>,
  from: PrivateCardSnapshot,
  to: PrivateCardSnapshot,
  details: OfficialDetails = new Map(),
): ReadonlyMap<string, PresetCardBinding> {
  const older = new Map(from.cards.map((card) => [card.stableId, card]));
  const newer = new Map(to.cards.map((card) => [card.stableId, card]));
  // Where a card was printed, and the lists that only newer snapshots have, say nothing about what it does.
  const same = (card: NormalizedCard): string =>
    canonicalJson({ ...card, officialDetails: null, printingSlugs: [] } as unknown as JsonValue);
  return new Map([...existing].filter(([cardId]) => {
    const [before, after] = [older.get(cardId), newer.get(cardId)];
    if (!before || !after || same(before) !== same(after)) return false;
    try {
      assertOfficialDetailsCovered(after, 'carried card', detailsFor(after, details));
      return true;
    } catch { return false; }
  }).map(([cardId, binding]) => [cardId, { ...binding, definition: withAskedFacts(binding.definition, newer.get(cardId)!) }]));
}

/** What the person running the games asked for by exact card name. */
export type ConvertedCardChoices = Readonly<{
  /** Refused cards to play from their older reviewed entry. */
  keepReviewed?: readonly string[];
  /** Converted cards whose attack, defense or mana cost may differ from the snapshot, as after a newer printing. */
  allowPrintedDifference?: readonly string[];
  /** Needed for a snapshot that lists official keywords. */
  officialDetails?: OfficialDetails;
}>;

export type PoolWithUnreviewed = Readonly<{
  pool: ReadonlyMap<string, PresetCardBinding>;
  /** Cards whose engine data nobody has compared with their text. */
  unreviewed: ReadonlySet<string>;
  /** Refused cards that were asked for by name, and so still use their older reviewed entry. */
  kept: ReadonlySet<string>;
  /** What differs from the snapshot in each converted card that differs: allowed numbers, and added subtypes or elements. */
  printedDifferences: ReadonlyMap<string, readonly string[]>;
  /** Cards the file doesn't mention. They still use their reviewed entry. */
  notInFile: ReadonlySet<string>;
}>;

/**
 * Compares a converted card with its printed facts and returns each accepted difference.
 * Attack, defense and mana cost may differ only when asked for by name, as after a newer printing.
 * The snapshot can leave out a subtype, element or artifact rarity, so a card may add one, but never drop or change one.
 */
function printedDifferences(source: NormalizedCard, definition: GameCardDefinition, allowNumbers: boolean, details: ReviewedOfficialDetails | undefined): readonly string[] {
  const facts = definition as unknown as Readonly<Record<string, JsonValue | undefined>>;
  const refuse = (field: string): never => {
    throw new Error(`converted card differs from source ${field}: ${source.name}`);
  };
  // An Automaton is printed as an artifact and plays as a minion that is one too.
  const both = source.cardType === 'artifact' && source.subtypes.includes('Automaton');
  if (definition.cardType !== (both ? 'minion' : source.cardType) || (facts.alsoArtifact === true) !== both) refuse('cardType');
  const accepted: string[] = [];
  const effective: Record<string, unknown> = { ...source, cardType: definition.cardType };
  for (const field of ['attack', 'defense', 'manaCost'] as const) {
    if (facts[field] === undefined || facts[field] === source[field]) continue;
    if (!allowNumbers) refuse(field);
    accepted.push(field);
    effective[field] = facts[field];
  }
  if (definition.cardType !== 'site' && definition.cardType !== 'avatar') {
    // Magic and Auras need no lists, but one they do give is checked.
    const optional = definition.cardType === 'magic' || definition.cardType === 'aura';
    for (const field of ['subtypes', 'elements'] as const) {
      if (optional && facts[field] === undefined) continue;
      const given = (facts[field] ?? []) as readonly string[];
      const printed: readonly string[] = source[field];
      if (printed.some((value) => !given.includes(value))) refuse(field);
      accepted.push(...given.filter((value) => !printed.includes(value)).map((value) => `${field} + ${value}`));
      effective[field] = given;
    }
  }
  if (definition.cardType === 'artifact' && definition.rarity !== (source.rarity ?? undefined)) {
    if (source.rarity !== null) refuse('rarity');
    accepted.push(`rarity + ${definition.rarity}`);
    effective.rarity = definition.rarity;
  }
  if (definition.cardType === 'minion') {
    for (const [flag, name] of [['mortal', 'Mortal'], ['undead', 'Undead'], ['demon', 'Demon']] as const) {
      if (facts[flag] !== undefined && facts[flag] !== (definition.subtypes ?? []).includes(name)) refuse(flag);
    }
  }
  // Other cards may ask for these words of its name.
  if (definition.cardType === 'minion' && canonicalJson(facts.nameWords ?? []) !== canonicalJson(askedNameWords(source.name))) refuse('name');
  // What a spell costs can depend on its rarity.
  if (['minion', 'magic', 'aura', 'site'].includes(definition.cardType) && facts.rarity !== undefined && facts.rarity !== source.rarity) refuse('rarity');
  if ((definition.cardType === 'minion' || definition.cardType === 'site')
    && (facts.ordinary === true) !== (source.rarity === 'ordinary')) refuse('ordinary');
  // Everything else has no exception. Official keywords have to be read first, and a second face is always refused.
  assertPrintedCardFacts(effective as unknown as NormalizedCard, definition, `converted card ${source.name}`, details);
  return accepted;
}

/**
 * Lays converted cards over the reviewed ones. A converted card replaces a reviewed one and is then unreviewed.
 * A refused card loses its reviewed entry, which may be older than the data that was refused, unless it is
 * asked for by name.
 */
export function mergeConvertedCards(
  input: unknown,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  { allowPrintedDifference = [], keepReviewed = [], officialDetails }: ConvertedCardChoices = {},
): PoolWithUnreviewed {
  const sources = new Map(authority.cards.map((card) => [card.stableId, card]));
  const converted = convertedCardsSchema.parse(input);
  const pool = new Map(existing);
  const seen = new Set<string>();
  // Every row must name one card of the snapshot exactly. A refusal that matched nothing would let its card play.
  const find = ({ cardId, name }: Readonly<{ cardId: string; name: string }>, kind: string): NormalizedCard => {
    const source = sources.get(cardId);
    if (source?.name !== name) throw new Error(`${kind} card is not in the card snapshot under that name: ${name}`);
    if (seen.has(cardId)) throw new Error(`card is listed twice in the converted file: ${name}`);
    seen.add(cardId);
    return source;
  };

  const unreviewed = new Set<string>();
  const differences = new Map<string, readonly string[]>();
  const unusedDifference = new Set(allowPrintedDifference);
  for (const row of converted.cards) {
    const source = find(row, 'converted');
    const definition = row.facts as unknown as GameCardDefinition;
    validateCardDefinition(definition, `converted.${row.cardId}`);
    const found = printedDifferences(source, definition, allowPrintedDifference.includes(row.name), detailsFor(source, officialDetails));
    if (found.length > 0) differences.set(row.cardId, found);
    if (found.some((field) => !field.includes('+'))) unusedDifference.delete(row.name);
    pool.set(row.cardId, { definition, presetIds: ['converted-unreviewed'] });
    unreviewed.add(row.cardId);
    for (const [id, facts] of Object.entries(row.forms ?? {})) {
      const form = facts as unknown as GameCardDefinition;
      validateCardDefinition(form, `converted.${id}`);
      if (form.cardType !== 'minion' || form.form !== true || sources.has(id) || pool.has(id) || !tokenDependencies(definition).includes(id)) {
        throw new Error(`not a minion form of this card alone: ${row.name}`);
      }
      // The form is the same card, so its numbers are the ones printed on it.
      if (form.attack !== source.attack || form.defense !== source.defense) throw new Error(`minion form differs from source power: ${row.name}`);
      pool.set(id, { definition: form, presetIds: ['converted-unreviewed'] });
      seen.add(id);
      unreviewed.add(id);
    }
  }
  if (unusedDifference.size > 0) {
    throw new Error(`not a converted card whose numbers differ from the snapshot: ${[...unusedDifference].join(', ')}`);
  }

  const kept = new Set<string>();
  const unusedKeep = new Set(keepReviewed);
  for (const row of converted.refused) {
    find(row, 'refused');
    if (!pool.has(row.cardId)) continue;
    if (keepReviewed.includes(row.name)) {
      kept.add(row.cardId);
      unusedKeep.delete(row.name);
    } else pool.delete(row.cardId);
  }
  if (unusedKeep.size > 0) throw new Error(`not a refused card with a reviewed entry: ${[...unusedKeep].join(', ')}`);
  const notInFile = new Set([...pool.keys()].filter((id) => !seen.has(id)));
  return { kept, notInFile, pool, printedDifferences: differences, unreviewed };
}

export async function loadConvertedCards(
  authorityRoot: string,
  path: string,
  authority: PrivateCardSnapshot,
  existing: ReadonlyMap<string, PresetCardBinding>,
  choices: ConvertedCardChoices = {},
): Promise<PoolWithUnreviewed> {
  const read = await readBoundedWithinAuthorityRoot(authorityRoot, path, 16_777_216);
  if (read.status !== 'ok') throw new Error('converted cards must be a private JSON file of at most 16 MiB');
  return mergeConvertedCards(parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')),
    authority, existing, choices);
}
