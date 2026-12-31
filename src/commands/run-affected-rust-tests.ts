import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPOSITORY_ROOT = resolve(import.meta.dirname, '..', '..');
const ENGINE = 'crates/sorcery-engine';
// An identifier named by more test files than this says nothing about which are affected.
const COMMON_IDENTIFIER_LIMIT = 25;
// The same for a single word in test file names, such as `site`.
const COMMON_WORD_LIMIT = 12;

export type ChangedFile = Readonly<{
  path: string;
  /** Text of the added and removed lines. */
  lines: readonly string[];
  /** One-based new-side line numbers next to a change. */
  positions: readonly number[];
}>;

export type AffectedTests = Readonly<{
  /** Set when only the full suite can answer; `tests` is then empty. */
  fullSuiteReason: string | null;
  tests: readonly string[];
  /** Changed names and words shared by too many test files to select on. */
  tooCommon: readonly string[];
}>;

export function parseDiff(diff: string): readonly ChangedFile[] {
  const files: { path: string; lines: string[]; positions: number[] }[] = [];
  let current: (typeof files)[number] | undefined;
  let position = 0;
  let inHunk = false;
  for (const line of diff.split('\n')) {
    if (line.startsWith('diff --git ')) {
      inHunk = false;
      // Without renames the header is `a/PATH b/PATH`, so both halves must agree.
      const header = line.slice('diff --git '.length);
      const path = header.slice(2, 2 + (header.length - 5) / 2);
      if (header !== `a/${path} b/${path}`) throw new Error(`cannot read the path in: ${line}`);
      current = { path, lines: [], positions: [] };
      files.push(current);
      continue;
    }
    const hunk = /^@@ -\S+ \+(\d+)/u.exec(line);
    if (hunk?.[1] !== undefined) {
      inHunk = true;
      position = Number(hunk[1]);
      current?.positions.push(position);
    } else if (inHunk && current !== undefined && /^[+-]/u.test(line)) {
      current.lines.push(line.slice(1));
      if (line.startsWith('+')) {
        current.positions.push(position);
        position += 1;
      }
    }
  }
  return files;
}

function snakeCase(identifier: string): string {
  return identifier.replace(/([a-z0-9])([A-Z])/gu, '$1_$2').toLowerCase();
}

/** Compound identifiers only: `TapTarget`, `tapTarget` and `tap_target` compare equal. */
export function identifiers(text: string): ReadonlySet<string> {
  const code = text.replace(/^\s*\/\/.*$/gmu, '');
  return new Set((code.match(/[A-Za-z][A-Za-z0-9_]*/gu) ?? []).map(snakeCase).filter((name) => name.includes('_')));
}

/** Words that can match a test file name: `is_water_site` gives `water` and `site`. */
function words(text: string): ReadonlySet<string> {
  return new Set(
    (text.match(/[A-Za-z][A-Za-z0-9_]*/gu) ?? [])
      .flatMap((name) => snakeCase(name).split('_'))
      .filter((word) => word.length >= 4),
  );
}

/** The function and match arms that enclose a changed line, which often name the effect. */
export function enclosingContext(source: readonly string[], position: number): string {
  const context: string[] = [];
  let depth = Infinity;
  for (let index = Math.min(position, source.length) - 1; index >= 0; index -= 1) {
    const line = source[index] ?? '';
    const indent = line.search(/\S/u);
    // These continue a multi-line signature; its `fn` line is still above.
    if (indent < 0 || indent >= depth || /^\s*(?:[){]|where\b)/u.test(line)) continue;
    depth = indent;
    const name = /^\s*(?:pub(?:\([a-z]+\))? )?(?:const )?fn (\w+)/u.exec(line)?.[1];
    if (name !== undefined) {
      context.push(name, name.replace(/^(?:apply|append|resolve|finish|begin)_/u, ''));
      break;
    }
    if (/=>|::/u.test(line)) context.push(line);
  }
  return context.join('\n');
}

export function selectAffectedTests(
  changes: readonly ChangedFile[],
  testSources: ReadonlyMap<string, string>,
  readSource: (path: string) => string,
): AffectedTests {
  const tests = new Set<string>();
  const changedNames = new Set<string>();
  const changedWords = new Set<string>();
  for (const change of changes) {
    if (/(?:^|\/)Cargo\.(?:toml|lock)$/u.test(change.path) || change.path.endsWith('build.rs')) {
      return { fullSuiteReason: `${change.path} changed`, tests: [], tooCommon: [] };
    }
    const test = new RegExp(`^${ENGINE}/tests/([^/]+)\\.rs$`, 'u').exec(change.path)?.[1];
    if (test !== undefined) {
      if (testSources.has(test)) tests.add(test);
    } else if (/^(?:crates\/sorcery-engine\/tests|tests\/engine\/fixtures)\//u.test(change.path)) {
      const file = change.path.slice(change.path.lastIndexOf('/') + 1);
      for (const [name, source] of testSources) {
        const usesModule = file === 'mod.rs' && /^mod common;|common\/mod\.rs/mu.test(source);
        if (usesModule || (file !== 'mod.rs' && source.includes(file))) tests.add(name);
      }
    } else if (change.path.startsWith(`${ENGINE}/src/`)) {
      const source = readSource(change.path).split('\n');
      const context = change.positions.map((position) => enclosingContext(source, position));
      const text = [...change.lines, ...context].join('\n').replace(/^\s*\/\/.*$/gmu, '');
      for (const name of identifiers(text)) changedNames.add(name);
      for (const word of words(text)) changedWords.add(word);
    }
  }

  const tooCommon: string[] = [];
  const named = new Map([...testSources].map(([name, source]) => [name, identifiers(source)]));
  for (const changed of changedNames) {
    const users = [...named].filter(([name, names]) => names.has(changed) || name.includes(changed));
    if (users.length > COMMON_IDENTIFIER_LIMIT) tooCommon.push(changed);
    else for (const [name] of users) tests.add(name);
  }
  for (const word of changedWords) {
    const users = [...testSources.keys()].filter((name) => name.split('_').includes(word));
    if (users.length > COMMON_WORD_LIMIT) tooCommon.push(word);
    else for (const name of users) tests.add(name);
  }
  return { fullSuiteReason: null, tests: [...tests].sort(), tooCommon: [...new Set(tooCommon)].sort() };
}

/** Unit tests live in the library and in the binaries, so both always run. */
export function cargoArguments(tests: readonly string[]): readonly string[] {
  return ['test', '--locked', '--all-features', '--no-fail-fast', '-p', 'sorcery-engine', '--lib', '--bins',
    ...tests.flatMap((test) => ['--test', test])];
}

function git(...args: readonly string[]): string {
  const result = spawnSync('git', args, {
    cwd: REPOSITORY_ROOT,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
  });
  if (result.status !== 0) {
    throw new Error(`git ${args.join(' ')} failed: ${result.stderr}`);
  }
  return result.stdout;
}

function main(args: readonly string[]): number {
  const list = args.includes('--list');
  const base = args.find((argument) => !argument.startsWith('--')) ?? 'origin/master';
  const paths = ['Cargo.toml', 'Cargo.lock', 'crates', 'tests/engine/fixtures'];
  // Every option here overrides personal Git settings that would change the format.
  const diff = git(
    '-c', 'core.quotePath=false', 'diff', '--unified=0', '--inter-hunk-context=0', '--no-renames',
    '--no-color', '--no-ext-diff', '--no-textconv', '--no-relative', '--src-prefix=a/', '--dst-prefix=b/',
    git('merge-base', base, 'HEAD').trim(), '--', ...paths,
  );
  const untracked = git('ls-files', '-z', '--others', '--exclude-standard', '--', ...paths)
    .split('\0').filter(Boolean)
    .map((path): ChangedFile => {
      const lines = readFileSync(resolve(REPOSITORY_ROOT, path), 'utf8').split('\n');
      return { path, lines, positions: lines.map((_, index) => index + 1) };
    });
  const changes = [...parseDiff(diff), ...untracked];
  if (changes.length === 0) {
    console.log(`No Rust changes since ${base}.`);
    return 0;
  }

  const testDirectory = resolve(REPOSITORY_ROOT, ENGINE, 'tests');
  const testSources = new Map(
    readdirSync(testDirectory)
      .filter((file) => file.endsWith('.rs'))
      .map((file) => [file.slice(0, -3), readFileSync(resolve(testDirectory, file), 'utf8')]),
  );
  const affected = selectAffectedTests(changes, testSources, (path) => {
    try {
      return readFileSync(resolve(REPOSITORY_ROOT, path), 'utf8');
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return '';
      throw error;
    }
  });
  if (affected.fullSuiteReason !== null) {
    console.error(`${affected.fullSuiteReason}, which can affect every test. Run: pnpm test:rust:full`);
    return 1;
  }
  console.log(`Unit tests plus ${affected.tests.length} of ${testSources.size} test files, for changes since ${base}:`);
  for (const test of affected.tests) console.log(`  ${test}`);
  if (affected.tooCommon.length > 0) {
    console.log(`Used too widely to narrow down: ${affected.tooCommon.join(', ')}`);
  }
  if (affected.tests.length === 0) {
    console.log('No test file matched, so only unit tests cover this change here.');
  }
  console.log('Files are matched by name, so this can miss some. Run pnpm test:rust:full before merging.');
  if (list) return 0;
  const cargo = spawnSync(
    'cargo',
    cargoArguments(affected.tests),
    { cwd: REPOSITORY_ROOT, stdio: 'inherit' },
  );
  if (cargo.error !== undefined) throw cargo.error;
  return cargo.status ?? 1;
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}
