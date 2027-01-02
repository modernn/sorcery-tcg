import { createHash } from 'node:crypto';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { loadPrivateCardSnapshot } from '../authority/private-cards.ts';
import { readBoundedWithinAuthorityRoot, resolveWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { tokenDependencies, validateCardDefinition, type GameCardDefinition } from '../engine/game.ts';
import { RustSessionClient } from '../engine/rust-engine.ts';
import { assertPrintedCardFacts, buildPresetCardPool, type PresetCardBinding } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';
import { convertCard, nameKey, type Extensions, type NoteMeaning } from './card-checks/convert.ts';
import type { VerifiedCard } from './card-checks/generate.ts';
import { scenarioManifest } from './card-checks/table.ts';
import { pinned } from './run-card-checks.ts';
import { loadPrivateScenarioCatalog } from './run-private-game-check.ts';

const REPOSITORY_ROOT = resolve(import.meta.dirname, '..', '..');
const MAX_BYTES = 16 * 1_048_576;

type Json = Readonly<Record<string, JsonValue>>;

function isObject(value: JsonValue | undefined): value is Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Only shapes with nothing left open. A card that needs one of the others stays refused. */
export function settledExtensions(value: JsonValue): Extensions {
  if (!isObject(value) || !isObject(value.shapes)) throw new Error('the extension file has no shapes');
  return Object.fromEntries(Object.entries(value.shapes).flatMap(([name, entry]) =>
    isObject(entry) && isObject(entry.shape) && Array.isArray(entry.open) && entry.open.length === 0
      ? [[name, entry.shape] as const] : []));
}

/** Cards whose agreed shape still has open points. They are held even when their own row converts. */
export function heldCards(value: JsonValue): ReadonlySet<string> {
  if (!isObject(value) || !isObject(value.shapes)) throw new Error('the extension file has no shapes');
  return new Set(Object.values(value.shapes).flatMap((entry) =>
    isObject(entry) && !(Array.isArray(entry.open) && entry.open.length === 0) && typeof entry.card === 'string' ? [entry.card] : []));
}

/** Notes that a person has read. Each names the exact note, so a changed one has to be read again. */
export function readNotes(value: JsonValue): (row: VerifiedCard) => NoteMeaning | undefined {
  if (!isObject(value)) throw new Error('the file of read notes is not an object');
  for (const entry of Object.values(value)) {
    if (!isObject(entry) || (entry.means !== 'squares-at-once' && entry.means !== 'nothing-more') || Object.keys(entry).length !== 2) throw new Error('unknown meaning for a note');
  }
  return ({ name, notes }) => {
    const entry = value[name];
    const hash = createHash('sha256').update(JSON.stringify(notes) ?? '').digest('hex');
    return isObject(entry) && entry.notesSha256 === hash ? entry.means as NoteMeaning : undefined;
  };
}

/** The engine reads the card in a real game before anyone else may. Its own words say why not. */
export async function engineRefusal(client: RustSessionClient, facts: Json, forms: Readonly<Record<string, Json>> = {}): Promise<string | undefined> {
  const avatar = facts.cardType === 'avatar';
  const manifest = scenarioManifest({
    affinity: {}, avatars: avatar ? { north: 'card' } : {}, cards: {}, hand: avatar ? [] : ['card'], mana: 0, realm: [], rubble: [], subject: 'card', top: { atlas: [], spellbook: [] }, when: [],
  }, facts, forms);
  try {
    // The TypeScript side has its own field table, and the game commands read cards through it.
    validateCardDefinition(facts as unknown as GameCardDefinition, 'card');
    for (const [id, form] of Object.entries(forms)) validateCardDefinition(form as unknown as GameCardDefinition, id);
    await client.newSession(canonicalJson(manifest));
    return undefined;
  } catch (error) {
    return `the engine refuses it: ${error instanceof Error ? error.message : 'no reason given'}`;
  }
}

export type ConvertedCard = Readonly<{ cardId: string; facts: Json; forms?: Readonly<Record<string, Json>>; name: string }>;
export type ConvertedCards = Readonly<{
  /** Always. Nobody has compared this data with the card. */
  status: 'unreviewed';
  schemaVersion: 1;
  sources: Json;
  cards: readonly ConvertedCard[];
  refused: readonly Readonly<{ cardId: string; name: string; reasons: readonly string[] }>[];
}>;

/** Cards that other cards may name: their ids by name, and the engine data of those that have it. */
export type NamedCards = Readonly<{ ids: Readonly<Record<string, string>>; facts: Readonly<Record<string, Json>> }>;

export async function convertCards(
  client: RustSessionClient,
  rows: readonly (VerifiedCard & Readonly<{ cardId: string }>)[],
  extensions: Extensions,
  notes: (row: VerifiedCard) => NoteMeaning | undefined = () => undefined,
  held: ReadonlySet<string> = new Set(),
  named: NamedCards = { facts: {}, ids: {} },
): Promise<Pick<ConvertedCards, 'cards' | 'refused'>> {
  const cards: ConvertedCard[] = [];
  const refused: { cardId: string; name: string; reasons: readonly string[] }[] = [];
  const own = Object.fromEntries(rows.map((row) => [nameKey(row.name), row.cardId]));
  const ids = { ...named.ids, ...own };
  if (Object.keys(own).length !== rows.length) throw new Error('two rows are of the same card');
  for (const row of rows) {
    const result = convertCard(row, extensions, notes(row), ids);
    const reasons = result.status === 'refused' ? result.reasons
      : held.has(row.name) ? ['on hold: a rules point or a check is still open']
      : [await engineRefusal(client, result.facts, { ...tokensOf(result.facts, named), ...result.forms })].filter((reason) => reason !== undefined);
    if (result.status === 'converted' && reasons.length === 0) cards.push({
      cardId: row.cardId, facts: result.facts, ...(result.forms ? { forms: result.forms } : {}), name: row.name,
    });
    else refused.push({ cardId: row.cardId, name: row.name, reasons });
  }
  // Nothing in the official data shows the mark. Without a row that states it, such a card would quietly do nothing.
  const asks = ({ facts }: ConvertedCard): boolean => JSON.stringify(facts).includes('"cast-marked-from-collection"');
  if (cards.some(({ facts }) => facts.collectionMark === true)) return { cards, refused };
  return {
    cards: cards.filter((card) => !asks(card)),
    refused: [...refused, ...cards.filter(asks).map(({ cardId, name }) => ({ cardId, name, reasons: ['no row says which cards carry the printed mark'] }))],
  };
}

/** A card that makes tokens can only be read beside them. */
function tokensOf(facts: Json, named: NamedCards): Readonly<Record<string, Json>> {
  return Object.fromEntries(tokenDependencies(facts as unknown as GameCardDefinition)
    .flatMap((id) => named.facts[id]?.token === true ? [[id, named.facts[id]] as const] : []));
}

/** Fields that are not the same in the data someone already reviewed. */
function differences(facts: Json, existing: PresetCardBinding | undefined): readonly string[] {
  if (existing === undefined) return [];
  const other = existing.definition as unknown as Json;
  return [...new Set([...Object.keys(facts), ...Object.keys(other)])].sort()
    .filter((key) => facts[key] === undefined || other[key] === undefined || canonicalJson(facts[key]) !== canonicalJson(other[key]));
}

export async function main(argv: readonly string[]): Promise<string> {
  const { values } = parseArgs({
    args: [...argv], allowPositionals: false, strict: true,
    options: {
      cards: { type: 'string' }, engine: { type: 'string' }, extensions: { type: 'string' }, hold: { type: 'string', multiple: true }, notes: { type: 'string' }, 'output-id': { type: 'string' },
    },
  });
  if (values.cards === undefined) throw new TypeError('--cards must name a verified card file under .local/authority');
  const outputId = values['output-id'];
  if (outputId === undefined || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/u.test(outputId)) {
    throw new TypeError('--output-id must be a single path segment starting with a letter or digit');
  }
  const authorityRoot = resolve(REPOSITORY_ROOT, '.local', 'authority');
  const hashes: Record<string, string> = {};
  const read = async (path: string, name: string): Promise<string> => {
    const found = await readBoundedWithinAuthorityRoot(authorityRoot, path, MAX_BYTES);
    if (found.status !== 'ok') throw new Error(`--${name} must be a private file of at most 16 MiB`);
    hashes[name] = createHash('sha256').update(found.bytes).digest('hex');
    return Buffer.from(found.bytes).toString('utf8');
  };
  const rows = (await read(values.cards, 'cards')).split('\n').filter((line) => line.trim() !== '')
    .map((line) => parseJsonWithDuplicateKeyCheck(line) as unknown as VerifiedCard & { cardId: string });
  const shapes = values.extensions === undefined ? { shapes: {} } : parseJsonWithDuplicateKeyCheck(await read(values.extensions, 'extensions'));
  const hold = values.hold ?? [];
  const unknown = hold.find((name) => !rows.some((row) => row.name === name));
  if (unknown !== undefined) throw new Error(`--hold names no card in the file: ${unknown}`);
  const notes = values.notes === undefined ? undefined : readNotes(parseJsonWithDuplicateKeyCheck(await read(values.notes, 'notes')));
  const engine = await pinned(values.engine);
  if (engine) hashes.engine = createHash('sha256').update(await readFile(engine.executablePath)).digest('hex');
  const authority = await loadPrivateCardSnapshot(resolve(authorityRoot, 'scenarios/vanilla-constructed.json'), REPOSITORY_ROOT);
  const pool = await loadReviewedCardBindings(authorityRoot, authority,
    buildPresetCardPool(authority, await loadPrivateScenarioCatalog()));
  const named: NamedCards = {
    facts: Object.fromEntries([...pool].map(([id, { definition }]) => [id, definition as unknown as Json])),
    ids: Object.fromEntries(authority.cards.map(({ name, stableId }) => [nameKey(name), stableId])),
  };
  const client = await RustSessionClient.start(engine);
  let result: Pick<ConvertedCards, 'cards' | 'refused'>;
  try {
    result = await convertCards(client, rows, settledExtensions(shapes), notes, new Set([...heldCards(shapes), ...hold]), named);
  } finally {
    await client.close();
  }

  const sources = new Map(authority.cards.map((card) => [card.stableId, card]));
  const snapshot = result.cards.filter(({ cardId, facts }) => {
    const source = sources.get(cardId);
    try {
      if (source) assertPrintedCardFacts(source, facts as unknown as PresetCardBinding['definition'], 'converted card');
      return source === undefined;
    } catch { return true; }
  }).map(({ name }) => name);

  await mkdir(resolve(authorityRoot, 'converted-cards'), { recursive: true });
  const directory = await resolveWithinAuthorityRoot(authorityRoot, 'converted-cards');
  const path = resolve(directory, `${outputId}.json`);
  const output: ConvertedCards = { ...result, schemaVersion: 1, sources: hashes, status: 'unreviewed' };
  await writeFile(path, canonicalJson(output as unknown as JsonValue) + '\n', { flag: 'wx', mode: 0o600 });
  return canonicalJson({
    converted: result.cards.map(({ name }) => name),
    differsFromReviewed: Object.fromEntries(result.cards.map(({ cardId, facts, name }) => [name, differences(facts, pool.get(cardId))] as const)
      .filter(([, fields]) => fields.length > 0)),
    differsFromSnapshot: snapshot,
    outputPath: relative(REPOSITORY_ROOT, path).replaceAll('\\', '/'),
    refused: Object.fromEntries(result.refused.map(({ name, reasons }) => [name, reasons])),
    // An older entry must not stand in for these: nobody has shown that it agrees with the verified data.
    refusedWithOlderEntry: result.refused.filter(({ cardId }) => pool.has(cardId)).map(({ name }) => name),
    status: 'unreviewed',
  } as unknown as JsonValue);
}

if (process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main(process.argv.slice(2)).then((line) => process.stdout.write(line + '\n')).catch((error: unknown) => {
    process.stderr.write(`${error instanceof Error ? error.message : 'card conversion failed'}\n`);
    process.exitCode = 1;
  });
}
