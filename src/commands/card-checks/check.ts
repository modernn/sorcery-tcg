import { canonicalJson, type JsonValue } from '../../authority/canonical-json.ts';
import { RustSessionRpcError, type RustSessionClient } from '../../engine/rust-engine.ts';
import type { Expectation, Scenario } from './scenario.ts';
import { scenarioManifest, OpeningHandError, SetupError, Table, type Observation } from './table.ts';

export type CheckResult = Readonly<{
  id: string;
  pieces: readonly string[];
  variant: string;
  /** `not-checked` means the board or template could not express it. It is never counted as a pass. */
  status: 'pass' | 'fail' | 'unsupported' | 'not-checked';
  problems: readonly string[];
}>;

type Json = Readonly<Record<string, JsonValue>>;
/** Full attempts at a board, and quick looks at an opening hand. */
const MAX_ATTEMPTS = 60;
const MAX_SHUFFLES = 400;
/** Tries at something random, before a result that never came up counts as one that can't. */
const MAX_RANDOM_RUNS = 60;
const UNSUPPORTED = /not yet supported|unsupported/u;

const show = (value: JsonValue | undefined): string => value === undefined ? 'absent' : JSON.stringify(value);
const same = (left: JsonValue | undefined, right: JsonValue | undefined): boolean =>
  left === right || (left !== undefined && right !== undefined && canonicalJson(left) === canonicalJson(right));

/** Compares two observations with the written expectation. Any change nobody predicted is a problem. */
export function compare(
  before: Observation,
  after: Observation,
  expected: Readonly<Record<string, Expectation>>,
): readonly string[] {
  const problems: string[] = [];
  for (const [path, want] of Object.entries(expected)) {
    const [was, now] = [before[path], after[path]];
    if ('to' in want) {
      if (!same(now, want.to)) problems.push(`${path}: expected ${show(want.to)}, got ${show(now)} (was ${show(was)})`);
    } else if (typeof was !== 'number' || typeof now !== 'number') {
      problems.push(`${path}: expected a change of ${want.by}, got ${show(now)} (was ${show(was)})`);
    } else if (now - was !== want.by) {
      problems.push(`${path}: expected a change of ${want.by}, got ${now - was} (${was} to ${now})`);
    }
  }
  const leaves = (path: string): boolean => {
    const name = path.slice(0, path.indexOf('.'));
    const zone = expected[`${name}.zone`];
    // Damage, position and marks of a card that was expected to change zone go with it.
    return zone !== undefined && 'to' in zone && same(after[`${name}.zone`], zone.to)
      && (before[path] === undefined || after[path] === undefined) && !path.endsWith('.zone');
  };
  for (const path of [...new Set([...Object.keys(before), ...Object.keys(after)])].sort()) {
    if (path in expected || same(before[path], after[path]) || leaves(path)) continue;
    problems.push(`${path}: changed from ${show(before[path])} to ${show(after[path])}, which nothing predicts`);
  }
  return problems;
}

/** Plays the check once from a board that stands, and says which of the allowed results it had. */
async function play(
  client: RustSessionClient, table: Table, scenario: Scenario, before: Observation,
): Promise<Readonly<{ matched: number; problems: readonly string[] }>> {
  const problems: string[] = [];
  for (const move of scenario.offers) {
    if (await table.route(move) === null) problems.push(`should be offered but is not: ${JSON.stringify(move)}`);
  }
  for (const move of scenario.refuses) {
    if (await table.route(move) !== null) problems.push(`should be refused but is offered: ${JSON.stringify(move)}`);
  }
  if (scenario.when.length === 0) return { matched: 0, problems };
  for (const [index, { refuses, ...move }] of scenario.when.entries()) {
    for (const other of refuses ?? []) {
      if (await table.route(other) !== null) problems.push(`should be refused before ${JSON.stringify(move)} but is offered: ${JSON.stringify(other)}`);
    }
    if (await table.route(move) === null) return { matched: 0, problems: [...problems, `the play is not available: ${JSON.stringify(move)}`] };
    await table.perform(move);
    await table.settle(scenario.when[index + 1]);
  }
  const pending = await table.pendingChoice();
  if (pending !== null) problems.push(`the engine asks for a choice nothing predicts: ${pending}`);
  const after = await table.observe();
  const differences = (scenario.oneOf ?? [{}]).map((result) => compare(before, after, { ...scenario.then, ...result }));
  // When none fits, the closest one says the most about what went wrong.
  const least = Math.min(...differences.map(({ length }) => length));
  const matched = differences.findIndex(({ length }) => length === least);
  for (const problem of differences[matched]!) {
    const causes = table.causes(problem.slice(0, problem.indexOf(': ')));
    problems.push(causes.length === 0 ? problem : `${problem}. Changed by: ${causes.join('; ')}`);
  }
  if (!await client.verifyReplay()) problems.push('the check did not replay identically');
  return { matched, problems };
}

export async function runScenario(
  client: RustSessionClient,
  scenario: Scenario,
  subject?: Json,
  tokens: Readonly<Record<string, Json>> = {},
): Promise<CheckResult> {
  const { id, pieces, variant } = scenario;
  const finish = (status: CheckResult['status'], problems: readonly string[] = []): CheckResult =>
    ({ id, pieces, variant, status, problems });
  const table = new Table(client, scenario);
  let settingUp = true;
  try {
    const cost = subject !== undefined && scenario.realm.some(({ name, seat }) => name === scenario.subject && seat === 'north') ? Number(subject.manaCost ?? 0) : 0;
    if (cost > scenario.mana) return finish('not-checked', [`the board has ${scenario.mana} mana, but the card costs ${cost}`]);
    const named = scenario.realm.filter(({ name, seat }) => seat === 'north'
      && (name === scenario.subject ? subject?.cardType : scenario.cards[name]?.cardType) === 'site');
    if (named.length > scenario.mana) return finish('not-checked', ['the board names more sites than its mana allows']);
    let seed = 0;
    /** Another shuffle often reaches a board that the first one could not. */
    const reach = async (): Promise<readonly string[] | undefined> => {
      const stopped = new Map<string, number>();
      let attempts = 0;
      for (let shuffles = 1; ; shuffles += 1) {
        seed += 1;
        try {
          await table.open(scenarioManifest(scenario, subject, tokens, seed));
          await table.setUp();
          return undefined;
        } catch (error) {
          if (!(error instanceof SetupError)) throw error;
          stopped.set(error.message, (stopped.get(error.message) ?? 0) + 1);
          if (!(error instanceof OpeningHandError)) attempts += 1;
          if (attempts >= MAX_ATTEMPTS || shuffles >= MAX_SHUFFLES) {
            return [...stopped].map(([reason, count]) => `${count} of ${shuffles} shuffles: ${reason}`);
          }
        }
      }
    };
    const results = scenario.oneOf ?? [{}];
    const seen = new Set<number>();
    for (let run = 1; seen.size < results.length; run += 1) {
      if (run > MAX_RANDOM_RUNS) {
        const never = results.filter((_, index) => !seen.has(index)).map((result) => JSON.stringify(result));
        return finish('fail', [`never happened in ${MAX_RANDOM_RUNS} tries: ${never.join('; ')}`]);
      }
      settingUp = true;
      const unreached = await reach();
      if (unreached) return finish('not-checked', unreached);
      const observed = await table.observe();
      // A card tested at the end of the turn comes in that turn and is paid for then. That mana would be lost as the turn
      // ends anyway, so the board counts as having all of it.
      const before = table.paidLate ? { ...observed, 'north.mana': scenario.mana } : observed;
      const misplaced = scenario.realm.filter(({ name, at }) => before[`${name}.at`] !== at).map(({ name }) => name);
      if (misplaced.length > 0) return finish('not-checked', [`starting board is wrong for ${misplaced.join(', ')}`]);
      settingUp = false;
      const { matched, problems } = await play(client, table, scenario, before);
      if (problems.length > 0) return finish('fail', problems);
      seen.add(matched);
    }
    return finish('pass');
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    const unsupported = UNSUPPORTED.test(message)
      || (error instanceof RustSessionRpcError && error.sessionEffect === 'unsupported');
    if (unsupported) return finish('unsupported', [message]);
    if (settingUp || error instanceof SetupError) return finish('not-checked', [message]);
    return finish('fail', [message]);
  }
}

/** The numbers printed on a card, compared directly: playing it shows its cost but not its power. */
export function checkPrintedNumbers(id: string, stats: Json, definition: Json): CheckResult {
  const problems: string[] = [];
  const pairs: readonly (readonly [string, JsonValue | undefined, JsonValue | undefined])[] = [
    ['cost', stats.cost, definition.manaCost], ['attack', stats.attack, definition.attack],
    ['defense', stats.defense, definition.defense], ['life', stats.life, definition.life],
    ['threshold', stats.threshold, definition.thresholds],
  ];
  for (const [name, printed, held] of pairs) {
    const absent = printed === undefined || printed === null;
    // Sites have no cost or threshold of their own, so the engine leaves them out.
    if (absent || (held === undefined && definition.cardType === 'site')) continue;
    // Avatars have no threshold. The card data writes that as all zeros.
    if (held === undefined && typeof printed === 'object' && Object.values(printed).every((count) => count === 0)) continue;
    if (!same(printed, held)) problems.push(`${name}: the card says ${show(printed)}, the engine has ${show(held)}`);
  }
  return { id, pieces: ['printed numbers'], problems, status: problems.length === 0 ? 'pass' : 'fail', variant: 'numbers' };
}
