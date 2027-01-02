import { createHash } from 'node:crypto';
import { mkdir, readdir, readFile, writeFile } from 'node:fs/promises';
import { relative, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

import { canonicalJson, parseJsonWithDuplicateKeyCheck, type JsonValue } from '../authority/canonical-json.ts';
import { loadPrivateCardSnapshot } from '../authority/private-cards.ts';
import { readBoundedWithinAuthorityRoot, resolveWithinAuthorityRoot } from '../authority/validate-bundle.ts';
import { tokenDependencies } from '../engine/game.ts';
import { RustSessionClient, type PinnedSessionJsonExecutable } from '../engine/rust-engine.ts';
import { buildPresetCardPool, type PresetCardBinding } from '../ingestion/preset-card-pool.ts';
import { loadReviewedCardBindings } from '../ingestion/reviewed-card-bindings.ts';
import { checkPrintedNumbers, runScenario, type CheckResult } from './card-checks/check.ts';
import { generateChecks, templateSchema, type Template, type VerifiedCard } from './card-checks/generate.ts';
import type { ConvertedCards } from './convert-cards.ts';
import { loadPrivateScenarioCatalog } from './run-private-game-check.ts';

const REPOSITORY_ROOT = resolve(import.meta.dirname, '..', '..');
const TEMPLATES = resolve(import.meta.dirname, 'card-checks', 'templates');
const MAX_BYTES = 16 * 1_048_576;

type Json = Readonly<Record<string, JsonValue>>;
export type CardStatus = 'pass' | 'fail' | 'unsupported' | 'incomplete';
export type CardReport = Readonly<{
  card: string;
  /** `incomplete`: what ran passed, but some of the card was not checked. */
  status: CardStatus;
  gaps: readonly string[];
  results: readonly CheckResult[];
  templates: readonly string[];
}>;

export function cardStatus(results: readonly CheckResult[], gaps: readonly string[]): CardStatus {
  if (results.some(({ status }) => status === 'fail')) return 'fail';
  if (results.some(({ status }) => status === 'unsupported')) return 'unsupported';
  return results.length > 0 && gaps.length === 0 && results.every(({ status }) => status === 'pass') ? 'pass' : 'incomplete';
}

export async function readTemplates(directory: string): Promise<readonly Template[]> {
  const files = (await readdir(directory)).filter((name) => name.endsWith('.json')).sort();
  const templates = await Promise.all(files.map(async (name) => {
    const value = parseJsonWithDuplicateKeyCheck(await readFile(resolve(directory, name), 'utf8'));
    const parsed = templateSchema.array().safeParse(value);
    if (!parsed.success) throw new Error(`${name}: ${parsed.error.message}`);
    return parsed.data;
  }));
  const all = templates.flat();
  const names = all.map(({ name }) => name);
  const twice = names.find((name, index) => names.indexOf(name) !== index);
  if (twice !== undefined) throw new Error(`two templates are called "${twice}"`);
  return all;
}

/** Tokens a card makes are part of its engine data. Absent when any of them has none. */
function tokensFor(
  definition: Json, pool: ReadonlyMap<string, PresetCardBinding>, converted?: ReadonlyMap<string, Json>,
): Readonly<Record<string, Json>> {
  const tokens: Record<string, Json> = {};
  const queue = [...tokenDependencies(definition as unknown as PresetCardBinding['definition'])];
  while (queue.length > 0) {
    const id = queue.pop()!;
    // A minion form is in no pool. It comes with the converted card.
    const token = pool.get(id)?.definition as unknown as Json | undefined ?? converted?.get(id);
    if (id in tokens || !token) continue;
    tokens[id] = token;
    queue.push(...tokenDependencies(token as unknown as PresetCardBinding['definition']));
  }
  return tokens;
}

export async function checkCard(
  start: () => Promise<RustSessionClient>,
  card: VerifiedCard,
  templates: readonly Template[],
  definition: Json | undefined,
  tokens: Readonly<Record<string, Json>> = {},
): Promise<CardReport> {
  const { gaps, scenarios, templates: used } = generateChecks(card, templates);
  const results: CheckResult[] = [];
  if (definition === undefined) {
    for (const { id, pieces, variant } of scenarios) {
      results.push({ id, pieces, variant, status: 'unsupported', problems: ['the engine has no data for this card'] });
    }
  } else {
    results.push(checkPrintedNumbers(`${card.name}/numbers`, card.stats, definition));
    const client = await start();
    try {
      for (const scenario of scenarios) results.push(await runScenario(client, scenario, definition, tokens));
    } finally {
      await client.close();
    }
  }
  const status = definition === undefined ? 'unsupported' : cardStatus(results, gaps);
  return { card: card.name, gaps, results, status, templates: used };
}

/** Data from the converter, by card ID, with the minion forms under theirs. A card it refused has none, whatever older data exists. */
async function readConverted(authorityRoot: string, path: string): Promise<ReadonlyMap<string, Json>> {
  const read = await readBoundedWithinAuthorityRoot(authorityRoot, path, MAX_BYTES);
  if (read.status !== 'ok') throw new Error('--facts must be a private file from the converter');
  const file = parseJsonWithDuplicateKeyCheck(Buffer.from(read.bytes).toString('utf8')) as unknown as ConvertedCards;
  if (file.status !== 'unreviewed' || file.schemaVersion !== 1) throw new Error('--facts is not a file from the converter');
  return new Map(file.cards.flatMap(({ cardId, facts, forms }) => [[cardId, facts] as const, ...Object.entries(forms ?? {})]));
}

export async function pinned(path: string | undefined): Promise<PinnedSessionJsonExecutable | undefined> {
  if (path === undefined) return undefined;
  const executablePath = resolve(path);
  return { executablePath, expectedSha256: createHash('sha256').update(await readFile(executablePath)).digest('hex') };
}

export async function main(argv: readonly string[]): Promise<string> {
  const { values } = parseArgs({
    args: [...argv], allowPositionals: false, strict: true,
    options: {
      cards: { type: 'string' }, decks: { type: 'string' }, engine: { type: 'string' }, facts: { type: 'string' }, only: { type: 'string' },
      'output-id': { type: 'string' }, templates: { type: 'string', default: TEMPLATES },
    },
  });
  if (values.cards === undefined) throw new TypeError('--cards must name a verified card file under .local/authority');
  const outputId = values['output-id'];
  if (outputId === undefined || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/u.test(outputId)) {
    throw new TypeError('--output-id must be a single path segment starting with a letter or digit');
  }
  const authorityRoot = resolve(REPOSITORY_ROOT, '.local', 'authority');
  const read = await readBoundedWithinAuthorityRoot(authorityRoot, values.cards, MAX_BYTES);
  if (read.status !== 'ok') throw new Error('--cards must be a private JSON Lines file of at most 16 MiB');
  const only = values.only?.split(',');
  const decks = values.decks?.split(',');
  const cards = Buffer.from(read.bytes).toString('utf8').split('\n').filter((line) => line.trim() !== '')
    .map((line) => parseJsonWithDuplicateKeyCheck(line) as unknown as VerifiedCard & { cardId: string; decks?: readonly string[] })
    .filter((card) => (only === undefined || only.includes(card.name))
      && (decks === undefined || card.decks?.some((deck) => decks.includes(deck))));
  const authority = await loadPrivateCardSnapshot(resolve(authorityRoot, 'scenarios/vanilla-constructed.json'), REPOSITORY_ROOT);
  const pool = await loadReviewedCardBindings(authorityRoot, authority,
    buildPresetCardPool(authority, await loadPrivateScenarioCatalog()));
  const converted = values.facts === undefined ? undefined : await readConverted(authorityRoot, values.facts);
  const templates = await readTemplates(resolve(values.templates));
  const engine = await pinned(values.engine);

  const reports: CardReport[] = [];
  const queue = [...cards];
  await Promise.all(Array.from({ length: 2 }, async () => {
    for (let card = queue.shift(); card !== undefined; card = queue.shift()) {
      const definition = converted ? converted.get(card.cardId)
        : pool.get(card.cardId)?.definition as unknown as Json | undefined;
      reports.push(await checkCard(() => RustSessionClient.start(engine), card, templates, definition,
        definition === undefined ? {} : tokensFor(definition, pool, converted)));
    }
  }));
  reports.sort((a, b) => a.card < b.card ? -1 : 1);

  await mkdir(resolve(authorityRoot, 'reports', 'card-checks'), { recursive: true });
  const directory = await resolveWithinAuthorityRoot(authorityRoot, 'reports/card-checks');
  const path = resolve(directory, `${outputId}.json`);
  await writeFile(path, canonicalJson({ reports, schemaVersion: 1 } as unknown as JsonValue) + '\n', { flag: 'wx', mode: 0o600 });
  const named = (status: CardStatus): readonly string[] => reports.filter((row) => row.status === status).map(({ card }) => card);
  return canonicalJson({
    cards: { fail: named('fail'), incomplete: named('incomplete'), pass: named('pass'), unsupported: named('unsupported') },
    data: converted ? 'converted' : 'reviewed',
    checks: reports.flatMap(({ results }) => results).reduce<Record<string, number>>((count, { status }) =>
      ({ ...count, [status]: (count[status] ?? 0) + 1 }), {}),
    outputPath: relative(REPOSITORY_ROOT, path).replaceAll('\\', '/'),
    reach: Object.fromEntries(templates.map(({ name }) => [name, reports.filter((row) => row.templates.includes(name)).length])),
  } as unknown as JsonValue);
}

if (process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main(process.argv.slice(2)).then((line) => process.stdout.write(line + '\n')).catch((error: unknown) => {
    process.stderr.write(`${error instanceof Error ? error.message : 'card checks failed'}\n`);
    process.exitCode = 1;
  });
}
