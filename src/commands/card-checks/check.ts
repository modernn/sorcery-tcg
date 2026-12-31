import { canonicalJson, type JsonValue } from '../../authority/canonical-json.ts';
import { RustSessionRpcError, type RustSessionClient } from '../../engine/rust-engine.ts';
import type { Expectation, Scenario } from './scenario.ts';
import { scenarioManifest, SetupError, Table, type Observation } from './table.ts';

export type CheckResult = Readonly<{
  id: string;
  pieces: readonly string[];
  variant: string;
  /** `not-checked` means the board or template could not express it. It is never counted as a pass. */
  status: 'pass' | 'fail' | 'unsupported' | 'not-checked';
  problems: readonly string[];
}>;

type Json = Readonly<Record<string, JsonValue>>;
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
    await table.open(scenarioManifest(scenario, subject, tokens));
    await table.setUp();
    const before = await table.observe();
    const misplaced = scenario.realm.filter(({ name, at }) => before[`${name}.at`] !== at).map(({ name }) => name);
    if (misplaced.length > 0) return finish('not-checked', [`starting board is wrong for ${misplaced.join(', ')}`]);
    settingUp = false;

    const problems: string[] = [];
    for (const move of scenario.offers) {
      if (await table.route(move) === null) problems.push(`should be offered but is not: ${JSON.stringify(move)}`);
    }
    for (const move of scenario.refuses) {
      if (await table.route(move) !== null) problems.push(`should be refused but is offered: ${JSON.stringify(move)}`);
    }
    if (scenario.when.length > 0) {
      for (const move of scenario.when) {
        if (await table.route(move) === null) {
          return finish('fail', [...problems, `the play is not available: ${JSON.stringify(move)}`]);
        }
        await table.perform(move);
      }
      const pending = await table.pendingChoice();
      if (pending !== null) problems.push(`the engine asks for a choice nothing predicts: ${pending}`);
      problems.push(...compare(before, await table.observe(), scenario.then));
      if (!await client.verifyReplay()) problems.push('the check did not replay identically');
    }
    return finish(problems.length === 0 ? 'pass' : 'fail', problems);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    const unsupported = UNSUPPORTED.test(message)
      || (error instanceof RustSessionRpcError && error.sessionEffect === 'unsupported');
    if (unsupported) return finish('unsupported', [message]);
    if (settingUp || error instanceof SetupError) return finish('not-checked', [message]);
    return finish('fail', [message]);
  }
}
