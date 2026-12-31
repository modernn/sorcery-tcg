import { type ChildProcessWithoutNullStreams, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants } from 'node:fs';
import { access, readFile, realpath } from 'node:fs/promises';
import { createInterface, type Interface } from 'node:readline';
import { isAbsolute } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  canonicalJson,
  parseJsonWithDuplicateKeyCheck,
  type JsonValue,
} from '../authority/canonical-json.ts';
import {
  parseBatchClassification,
  parseEligibilityReport,
  type BatchClassification,
  type EligibilityReport,
} from './eligibility.ts';

const REPOSITORY_ROOT = fileURLToPath(new URL('../..', import.meta.url));
const MAX_OUTPUT_BYTES = 16 * 1_048_576;
/** One position can offer thousands of multi-step moves, each listing its whole path. */
const MAX_SESSION_REPLY_NODES = 5_000_000;
const MAX_SESSION_REPLY_STRING_BYTES = 64 * 1_048_576;
/** An idle session exits as soon as its input ends. */
const CLOSE_TIMEOUT_MS = 5_000;
const HASH_PATTERN = /^sha256:[0-9a-f]{64}$/;
const DIGEST_PATTERN = /^[0-9a-f]{64}$/;

export function sessionJsonLaunch(): Readonly<{ args: readonly string[]; command: string }> {
  return {
    args: [
      'run', '--release', '--locked', '--quiet', '-p', 'sorcery-engine',
      '--bin', 'session-json',
    ],
    command: 'cargo',
  };
}

export type Sha256Hash = `sha256:${string}`;

export type RustSessionLaunchIdentity = Readonly<{
  mode: 'development';
  command: string;
  args: readonly string[];
} | {
  mode: 'pinned';
  executablePath: string;
  sha256: Sha256Hash;
}>;

export type PinnedSessionJsonExecutable = Readonly<{
  executablePath: string;
  expectedSha256: string;
}>;

async function verifyPinnedExecutable(
  input: PinnedSessionJsonExecutable,
): Promise<Readonly<{ executablePath: string; sha256: Sha256Hash }>> {
  if (!isAbsolute(input.executablePath)) {
    throw new Error('pinned session-json executable path must be absolute');
  }
  if (!DIGEST_PATTERN.test(input.expectedSha256)) {
    throw new Error('pinned session-json expectedSha256 must be 64 lowercase hex characters');
  }
  const executablePath = await realpath(input.executablePath);
  await access(executablePath, constants.X_OK);
  const bytes = await readFile(executablePath);
  const digest = createHash('sha256').update(bytes).digest('hex');
  if (digest !== input.expectedSha256) {
    throw new Error(`pinned session-json SHA-256 mismatch: expected ${input.expectedSha256}, got ${digest}`);
  }
  return Object.freeze({ executablePath, sha256: `sha256:${digest}` });
}

export type RustDeterministicGameReport = Readonly<{
  acceptedActionCount: number;
  classification: BatchClassification;
  fightCount: number;
  finalStateHash: Sha256Hash;
  replayVerified: boolean;
  terminal: Readonly<{
    loser: 'north' | 'south';
    reason: string;
    status: 'finished';
    winner: 'north' | 'south';
  }>;
  transcriptHash: Sha256Hash;
  turnCount: number;
}>;

export type RustGameRecord = Readonly<{
  acceptedActionCount: number;
  classification: BatchClassification;
  coverage: Readonly<{
    committedActionKinds: readonly string[];
    committedEventTypes: readonly string[];
    offeredActionKinds: readonly string[];
  }>;
  eligibility: EligibilityReport;
  eventJsonl: string;
  eventsHash: Sha256Hash;
  fightCount: number;
  finalStateHash: Sha256Hash;
  manifest: JsonValue;
  manifestId: Sha256Hash;
  replayVerified: boolean;
  schemaVersion: 1;
  terminal: RustDeterministicGameReport['terminal'];
  transcript: readonly JsonValue[];
  transcriptHash: Sha256Hash;
  turnCount: number;
}>;

export type RustLegalAction = Readonly<{
  actionId: string;
  descriptor: Readonly<Record<string, JsonValue>>;
  label: string;
  seat: 'north' | 'south';
  stateVersion: number;
}>;

export type RustActionRequest = Readonly<{
  actionId: string;
  seat: 'north' | 'south';
  stateVersion: number;
}>;

export type RustStepResult = Readonly<{
  accepted: boolean;
  receipt?: JsonValue;
  rejection?: JsonValue;
}>;

export type RustReplayStep = Readonly<{
  actionId: Sha256Hash;
  eventTypes: readonly string[];
  index: number;
  nextStateVersion: number;
  postStateHash: Sha256Hash;
  preStateHash: Sha256Hash;
  seat: 'north' | 'south';
  stateVersion: number;
}>;

export type RustReplayStepsReport = Readonly<{
  chained: boolean;
  classification: BatchClassification;
  finalStateHash?: Sha256Hash;
  schemaVersion: 1;
  stepCount: number;
  steps: readonly RustReplayStep[];
}>;

export type RustNoveltyProbe = Readonly<{
  actionId: string;
  actionKind: string;
  eventTypes: readonly string[];
  newActionKind: boolean;
  newEventCount: number;
  postStateHash: Sha256Hash;
  selectedByFallback: boolean;
}>;

export type RustNoveltyStep = Readonly<{
  probes: readonly RustNoveltyProbe[];
  selectedIndex: number;
  tooWide: boolean;
}>;

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function requireHash(value: unknown, label: string): Sha256Hash {
  if (typeof value !== 'string' || !HASH_PATTERN.test(value)) {
    throw new Error(`Rust engine ${label} was not a sha256 hash`);
  }
  return value as Sha256Hash;
}

function parseNoveltyProbe(value: unknown): RustNoveltyProbe {
  if (!isRecord(value)
    || typeof value.actionId !== 'string'
    || typeof value.actionKind !== 'string'
    || !Array.isArray(value.eventTypes)
    || !value.eventTypes.every((eventType) => typeof eventType === 'string')
    || typeof value.newActionKind !== 'boolean'
    || !Number.isSafeInteger(value.newEventCount)
    || typeof value.selectedByFallback !== 'boolean') {
    throw new Error('Rust session novelty probe was invalid');
  }
  return Object.freeze({
    actionId: value.actionId,
    actionKind: value.actionKind,
    eventTypes: Object.freeze(value.eventTypes.slice() as string[]),
    newActionKind: value.newActionKind,
    newEventCount: value.newEventCount as number,
    postStateHash: requireHash(value.postStateHash, 'postStateHash'),
    selectedByFallback: value.selectedByFallback,
  });
}

export type RustEmittedResult = Readonly<{
  emittedCheckpoints: readonly JsonValue[];
  result: JsonValue;
}>;

function parseEmittedResult(payload: unknown, method: string): RustEmittedResult {
  if (!isRecord(payload)
    || !Array.isArray(payload.emittedCheckpoints)
    || payload.result === undefined) {
    throw new Error(`Rust session ${method} result was invalid`);
  }
  return Object.freeze({
    emittedCheckpoints: Object.freeze(payload.emittedCheckpoints.slice() as JsonValue[]),
    result: payload.result as JsonValue,
  });
}

function parseNoveltyStep(value: unknown): RustNoveltyStep {
  if (!isRecord(value)
    || !Array.isArray(value.probes)
    || typeof value.selectedIndex !== 'number'
    || !Number.isSafeInteger(value.selectedIndex)
    || typeof value.tooWide !== 'boolean') {
    throw new Error('Rust session probeNovelty result was invalid');
  }
  const probes = value.probes.map((probe) => parseNoveltyProbe(probe));
  const selectedIndex = value.selectedIndex;
  if (selectedIndex < 0 || selectedIndex >= probes.length) {
    throw new Error('Rust session probeNovelty selectedIndex was out of range');
  }
  return Object.freeze({
    probes: Object.freeze(probes),
    selectedIndex,
    tooWide: value.tooWide,
  });
}

function parseReplayStep(value: unknown, expectedIndex: number): RustReplayStep {
  if (!isRecord(value)
    || (value.seat !== 'north' && value.seat !== 'south')
    || !Number.isSafeInteger(value.index)
    || value.index !== expectedIndex
    || !Number.isSafeInteger(value.stateVersion)
    || !Number.isSafeInteger(value.nextStateVersion)
    || !Array.isArray(value.eventTypes)
    || !value.eventTypes.every((eventType) => typeof eventType === 'string')) {
    throw new Error('Rust replay step did not match the expected contract');
  }
  return Object.freeze({
    actionId: requireHash(value.actionId, 'actionId'),
    eventTypes: Object.freeze((value.eventTypes as string[]).slice()),
    index: value.index,
    nextStateVersion: value.nextStateVersion as number,
    postStateHash: requireHash(value.postStateHash, 'postStateHash'),
    preStateHash: requireHash(value.preStateHash, 'preStateHash'),
    seat: value.seat,
    stateVersion: value.stateVersion as number,
  });
}

export type RustProgramStep = Readonly<{
  ability: string;
  cardId: string;
  instanceId: string;
  operation: string;
  position: number;
}>;

export type RustEventSource = Readonly<{
  code: string;
  eventType: string;
  rule?: string;
  step?: RustProgramStep;
}>;

/** A value missing from `before` was created, and one missing from `after` is gone. A change with
 * `order` has neither: it gives a list's new order by instance id, after the list's other changes. */
export type RustStateChange = Readonly<{
  after?: JsonValue;
  before?: JsonValue;
  order?: readonly string[];
  path: readonly string[];
  rule?: string;
  step?: RustProgramStep;
}>;

export type RustMoveCauses = Readonly<{
  changes: readonly RustStateChange[];
  events: readonly RustEventSource[];
}>;

function validCauseOwner(value: Record<string, unknown>): boolean {
  const { rule, step } = value;
  return (rule === undefined || typeof rule === 'string')
    && (step === undefined || isRecord(step)
      && ['ability', 'cardId', 'instanceId', 'operation'].every((key) => typeof step[key] === 'string')
      && Number.isSafeInteger(step.position) && (step.position as number) >= 0);
}

function parseMoveCauses(value: unknown): RustMoveCauses {
  const validEvent = (event: unknown): boolean => isRecord(event)
    && typeof event.eventType === 'string'
    && typeof event.code === 'string'
    && validCauseOwner(event);
  const validChange = (change: unknown): boolean => isRecord(change)
    && Array.isArray(change.path)
    && change.path.every((key) => typeof key === 'string')
    && (change.order === undefined
      ? change.before !== undefined || change.after !== undefined
      : change.before === undefined && change.after === undefined
        && Array.isArray(change.order) && change.order.every((id) => typeof id === 'string'))
    && validCauseOwner(change);
  if (!isRecord(value)
    || !Array.isArray(value.events) || !value.events.every(validEvent)
    || !Array.isArray(value.changes) || !value.changes.every(validChange)) {
    throw new Error('Rust move causes did not match the expected contract');
  }
  return value as RustMoveCauses;
}

export function parseReplaySteps(value: unknown): RustReplayStepsReport {
  if (!isRecord(value)
    || value.schemaVersion !== 1
    || typeof value.chained !== 'boolean'
    || !Number.isSafeInteger(value.stepCount)
    || !Array.isArray(value.steps)) {
    throw new Error('Rust replay steps report did not match the expected contract');
  }
  const stepCount = value.stepCount as number;
  if (stepCount < 0 || stepCount !== value.steps.length) {
    throw new Error('Rust replay steps report did not match the expected contract');
  }
  const classification = parseBatchClassification(value.classification);
  const steps = Object.freeze(value.steps.map((step, index) => parseReplayStep(step, index)));
  if (stepCount === 0) {
    if (value.finalStateHash !== undefined) {
      throw new Error('empty replay steps must omit finalStateHash');
    }
    return Object.freeze({
      chained: value.chained,
      classification,
      schemaVersion: 1 as const,
      stepCount: 0,
      steps,
    });
  }
  const finalStateHash = requireHash(value.finalStateHash, 'finalStateHash');
  if (finalStateHash !== steps[steps.length - 1]?.postStateHash) {
    throw new Error('replay steps finalStateHash must match the last postStateHash');
  }
  return Object.freeze({
    chained: value.chained,
    classification,
    finalStateHash,
    schemaVersion: 1 as const,
    stepCount,
    steps,
  });
}

function parseLegalAction(action: unknown): RustLegalAction {
  if (!isRecord(action)
    || typeof action.actionId !== 'string'
    || typeof action.label !== 'string'
    || (action.seat !== 'north' && action.seat !== 'south')
    || !Number.isSafeInteger(action.stateVersion)
    || !isRecord(action.descriptor)) {
    throw new Error('Rust session legal action was invalid');
  }
  return Object.freeze({
    actionId: action.actionId,
    descriptor: action.descriptor as Readonly<Record<string, JsonValue>>,
    label: action.label,
    seat: action.seat,
    stateVersion: action.stateVersion as number,
  });
}

function parseRustReport(value: unknown): RustDeterministicGameReport {
  if (!isRecord(value)
    || value.replayVerified !== true
    || !Number.isSafeInteger(value.acceptedActionCount)
    || !Number.isSafeInteger(value.fightCount)
    || !Number.isSafeInteger(value.turnCount)
    || !isRecord(value.terminal)
    || value.terminal.status !== 'finished'
    || (value.terminal.winner !== 'north' && value.terminal.winner !== 'south')
    || (value.terminal.loser !== 'north' && value.terminal.loser !== 'south')
    || typeof value.terminal.reason !== 'string') {
    throw new Error('Rust engine report did not match the expected contract');
  }
  return Object.freeze({
    acceptedActionCount: value.acceptedActionCount as number,
    classification: parseBatchClassification(value.classification),
    fightCount: value.fightCount as number,
    finalStateHash: requireHash(value.finalStateHash, 'finalStateHash'),
    replayVerified: true,
    terminal: Object.freeze({
      loser: value.terminal.loser,
      reason: value.terminal.reason,
      status: 'finished' as const,
      winner: value.terminal.winner,
    }),
    transcriptHash: requireHash(value.transcriptHash, 'transcriptHash'),
    turnCount: value.turnCount as number,
  });
}

/** Runs one locked-release `sorcery-engine` subcommand and returns canonical JSON output. */
export function runRustEngineCommand(args: readonly string[]): JsonValue {
  const result = spawnSync('cargo', [
    'run', '--release', '--locked', '--quiet', '-p', 'sorcery-engine',
    '--bin', 'sorcery-engine', '--', ...args,
  ], {
    cwd: REPOSITORY_ROOT,
    encoding: 'utf8',
    maxBuffer: MAX_OUTPUT_BYTES,
  });
  if (result.status !== 0) {
    throw new Error(result.stderr?.trim() || 'Rust engine command failed');
  }
  const text = result.stdout.trim();
  const parsed = parseJsonWithDuplicateKeyCheck(text);
  if (canonicalJson(parsed) !== text) {
    throw new Error('Rust engine output was not canonical JSON');
  }
  return parsed;
}

/** Runs the authoritative synthetic demo rollout for one seed. */
export function runRustSyntheticDemo(
  seed: number,
  artifactsDir?: string,
): RustDeterministicGameReport {
  if (!Number.isSafeInteger(seed) || seed < 0 || seed > 0xffff_ffff) {
    throw new RangeError('seed must be a safe integer between 0 and 4294967295');
  }
  return parseRustReport(runRustEngineCommand(
    artifactsDir === undefined ? ['demo', String(seed)] : ['demo', String(seed), artifactsDir],
  ));
}

function parseRustRecord(value: unknown): RustGameRecord {
  if (!isRecord(value)
    || value.replayVerified !== true
    || value.schemaVersion !== 1
    || typeof value.eventJsonl !== 'string'
    || !Array.isArray(value.transcript)
    || !isRecord(value.coverage)
    || !Array.isArray(value.coverage.committedActionKinds)
    || !Array.isArray(value.coverage.committedEventTypes)
    || !Array.isArray(value.coverage.offeredActionKinds)
    || !Number.isSafeInteger(value.acceptedActionCount)
    || !Number.isSafeInteger(value.fightCount)
    || !Number.isSafeInteger(value.turnCount)
    || !isRecord(value.terminal)
    || value.terminal.status !== 'finished'
    || (value.terminal.winner !== 'north' && value.terminal.winner !== 'south')
    || (value.terminal.loser !== 'north' && value.terminal.loser !== 'south')
    || typeof value.terminal.reason !== 'string') {
    throw new Error('Rust engine record did not match the expected contract');
  }
  const classification = parseBatchClassification(value.classification);
  return Object.freeze({
    acceptedActionCount: value.acceptedActionCount as number,
    classification,
    coverage: Object.freeze({
      committedActionKinds: Object.freeze(
        [...value.coverage.committedActionKinds] as string[],
      ),
      committedEventTypes: Object.freeze(
        [...value.coverage.committedEventTypes] as string[],
      ),
      offeredActionKinds: Object.freeze(
        [...value.coverage.offeredActionKinds] as string[],
      ),
    }),
    eligibility: parseEligibilityReport(value.eligibility),
    eventJsonl: value.eventJsonl,
    eventsHash: requireHash(value.eventsHash, 'eventsHash'),
    fightCount: value.fightCount as number,
    finalStateHash: requireHash(value.finalStateHash, 'finalStateHash'),
    manifest: value.manifest as JsonValue,
    manifestId: requireHash(value.manifestId, 'manifestId'),
    replayVerified: true,
    schemaVersion: 1,
    terminal: Object.freeze({
      loser: value.terminal.loser,
      reason: value.terminal.reason,
      status: 'finished' as const,
      winner: value.terminal.winner,
    }),
    transcript: Object.freeze([...(value.transcript as JsonValue[])]),
    transcriptHash: requireHash(value.transcriptHash, 'transcriptHash'),
    turnCount: value.turnCount as number,
  });
}

/** Runs the authoritative synthetic demo and writes its SIM-03 record. */
export function runRustSyntheticRecord(seed: number): RustGameRecord {
  if (!Number.isSafeInteger(seed) || seed < 0 || seed > 0xffff_ffff) {
    throw new RangeError('seed must be a safe integer between 0 and 4294967295');
  }
  return parseRustRecord(runRustEngineCommand(['record', String(seed)]));
}

export type RustSessionEffect = 'unchanged' | 'capacity' | 'unsupported' | 'unknown';

/** Effect belongs only to the correlated failing RPC, never to a later read. */
export class RustSessionRpcError extends Error {
  readonly method: string;
  readonly sessionEffect: RustSessionEffect;

  constructor(message: string, method: string, sessionEffect: RustSessionEffect) {
    super(message);
    this.name = 'RustSessionRpcError';
    this.method = method;
    this.sessionEffect = sessionEffect;
  }
}

type PendingRpc = {
  method: string;
  reject: (error: Error) => void;
  resolve: (value: unknown) => void;
};

/** Persistent line-delimited JSON-RPC client for `session-json`. */
export class RustSessionClient {
  private readonly child: ChildProcessWithoutNullStreams;
  readonly launchIdentity: RustSessionLaunchIdentity;
  private closed = false;
  private fatal: Error | undefined;
  private readonly pending = new Map<number, PendingRpc>();
  private readonly reader: Interface;
  private nextId = 1;
  private stdoutBytes = 0;

  private constructor(child: ChildProcessWithoutNullStreams, launchIdentity: RustSessionLaunchIdentity) {
    this.child = child;
    this.launchIdentity = launchIdentity;
    this.reader = createInterface({ crlfDelay: Infinity, input: child.stdout });
    this.reader.on('line', (line) => this.onLine(line));
    child.stderr.on('data', (chunk: Buffer) => {
      this.stdoutBytes += chunk.length;
      if (this.stdoutBytes > MAX_OUTPUT_BYTES) {
        this.failAll(new Error('Rust session-json stderr exceeded its limit'));
      }
    });
    child.once('exit', (code, signal) => {
      const expected = this.closed && code === 0;
      this.closed = true;
      if (!expected) this.failAll(new Error(`Rust session-json exited with code ${code ?? signal ?? 'null'}`));
    });
  }

  /**
   * The first protocol or process failure, kept even when no request was waiting for a reply.
   * Read it after `close()` to learn whether everything the session said can be trusted.
   */
  get failure(): Error | undefined {
    return this.fatal;
  }

  static async start(
    pinned?: PinnedSessionJsonExecutable, extraEnvironment: Readonly<Record<string, string>> = {},
  ): Promise<RustSessionClient> {
    const launch = pinned === undefined
      ? sessionJsonLaunch()
      : await verifyPinnedExecutable(pinned);
    const launchIdentity: RustSessionLaunchIdentity = 'command' in launch
      ? Object.freeze({ mode: 'development', command: launch.command, args: launch.args })
      : Object.freeze({ mode: 'pinned', ...launch });
    const command = 'command' in launch ? launch.command : launch.executablePath;
    const args = 'args' in launch ? [...launch.args] : [];
    const child = spawn(command, args, {
      ...(launchIdentity.mode === 'development' ? { cwd: REPOSITORY_ROOT } : {}),
      env: { ...process.env, ...extraEnvironment },
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    const client = new RustSessionClient(child, launchIdentity);
    await new Promise<void>((resolve, reject) => {
      child.once('spawn', resolve);
      child.once('error', reject);
    });
    return client;
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    // Output is read to its end, so a failure behind the last reply is still noticed.
    await new Promise<void>((resolve) => {
      const force = setTimeout(() => {
        // Whatever it had left to say is lost, so its earlier replies can't be fully trusted either.
        this.failAll(new Error(`Rust session-json had to be stopped: it did not close within ${CLOSE_TIMEOUT_MS / 1000} seconds`));
        if (this.child.exitCode !== null || this.child.signalCode !== null) return resolve();
        this.child.once('exit', () => resolve());
        this.child.kill('SIGKILL');
      }, CLOSE_TIMEOUT_MS);
      this.child.once('close', () => {
        clearTimeout(force);
        resolve();
      });
      this.child.stdin.end();
    });
    this.reader.close();
    // The caller closed the session itself, so an unanswered request fails without marking the session as failed.
    this.rejectPending(new Error('Rust session-json closed before it answered'));
  }

  async newSession(manifestJson: string): Promise<Readonly<{
    manifestId: string;
    stateHash: Sha256Hash;
    stateVersion: number;
  }>> {
    const result = await this.call('new', { manifestJson });
    if (!isRecord(result)
      || typeof result.manifestId !== 'string'
      || !Number.isSafeInteger(result.stateVersion)) {
      throw new Error('Rust session new result was invalid');
    }
    return Object.freeze({
      manifestId: result.manifestId,
      stateHash: requireHash(result.stateHash, 'stateHash'),
      stateVersion: result.stateVersion as number,
    });
  }

  async legalActions(seat: 'north' | 'south'): Promise<readonly RustLegalAction[]> {
    const result = await this.call('legalActions', { seat });
    if (!isRecord(result) || !Array.isArray(result.actions)) {
      throw new Error('Rust session legalActions result was invalid');
    }
    return Object.freeze(result.actions.map((action) => parseLegalAction(action)));
  }

  async selectPolicyAction(policyBehaviorVersion?: 1 | 2 | 3): Promise<RustLegalAction> {
    const result = await this.call('selectPolicyAction', policyBehaviorVersion === undefined
      ? {}
      : { policyBehaviorVersion });
    if (!isRecord(result)) {
      throw new Error('Rust session selectPolicyAction result was invalid');
    }
    return parseLegalAction(result.action);
  }

  async probeNovelty(input: Readonly<{
    committedActionKinds: readonly string[];
    committedEventTypes: readonly string[];
  }>): Promise<RustNoveltyStep> {
    return parseNoveltyStep(await this.call('probeNovelty', {
      committedActionKinds: [...input.committedActionKinds],
      committedEventTypes: [...input.committedEventTypes],
    }));
  }

  async runCounterfactual(input: Readonly<{
    maxContinuationDecisions: number;
    workers?: number;
  }>): Promise<JsonValue> {
    const payload = await this.call('runCounterfactual', {
      maxContinuationDecisions: input.maxContinuationDecisions,
      ...(input.workers === undefined ? {} : { workers: input.workers }),
    });
    if (!isRecord(payload) || payload.result === undefined) {
      throw new Error('Rust session runCounterfactual result was invalid');
    }
    return payload.result as JsonValue;
  }

  async runNoveltyRollout(input: Readonly<{ maxActions: number }>): Promise<RustEmittedResult> {
    return parseEmittedResult(
      await this.call('runNoveltyRollout', { maxActions: input.maxActions }),
      'runNoveltyRollout',
    );
  }

  async runNoveltyFrontierSearch(input: Readonly<{
    maxActions: number;
    maxBranches: number;
  }>): Promise<RustEmittedResult> {
    return parseEmittedResult(
      await this.call('runNoveltyFrontierSearch', {
        maxActions: input.maxActions,
        maxBranches: input.maxBranches,
      }),
      'runNoveltyFrontierSearch',
    );
  }

  async runNoveltyFromForcedAction(input: Readonly<{
    actionId: string;
    actionKind: string;
    maxActions: number;
    predictedEventTypes: readonly string[];
    predictedStateHash: string;
  }>): Promise<Readonly<{
    emittedCheckpoints: readonly JsonValue[];
    entry: Readonly<{
      actionId: string;
      actionKind: string;
      eventTypes: readonly string[];
      stateHash: Sha256Hash;
    }>;
    result: JsonValue;
  }>> {
    const payload = await this.call('runNoveltyFromForcedAction', {
      actionId: input.actionId,
      actionKind: input.actionKind,
      maxActions: input.maxActions,
      predictedEventTypes: [...input.predictedEventTypes],
      predictedStateHash: input.predictedStateHash,
    });
    const emitted = parseEmittedResult(payload, 'runNoveltyFromForcedAction');
    if (!isRecord(payload)
      || !isRecord(payload.entry)
      || typeof payload.entry.actionId !== 'string'
      || typeof payload.entry.actionKind !== 'string'
      || !Array.isArray(payload.entry.eventTypes)
      || !payload.entry.eventTypes.every((eventType) => typeof eventType === 'string')) {
      throw new Error('Rust session runNoveltyFromForcedAction result was invalid');
    }
    return Object.freeze({
      ...emitted,
      entry: Object.freeze({
        actionId: payload.entry.actionId,
        actionKind: payload.entry.actionKind,
        eventTypes: Object.freeze(payload.entry.eventTypes.slice() as string[]),
        stateHash: requireHash(payload.entry.stateHash, 'stateHash'),
      }),
    });
  }

  async step(request: RustActionRequest): Promise<RustStepResult> {
    return this.takeStep('step', request);
  }

  /** Steps exactly as `step` does and says what caused each event and state change. */
  async stepExplained(request: RustActionRequest): Promise<RustStepResult & Readonly<{ causes?: RustMoveCauses }>> {
    return this.takeStep('stepExplained', request);
  }

  private async takeStep(
    method: 'step' | 'stepExplained', request: RustActionRequest,
  ): Promise<RustStepResult & Readonly<{ causes?: RustMoveCauses }>> {
    const result = await this.call(method, {
      actionId: request.actionId,
      seat: request.seat,
      stateVersion: request.stateVersion,
    });
    const fail = (): never => { throw new Error('Rust session step result was invalid'); };
    if (!isRecord(result) || typeof result.accepted !== 'boolean') return fail();
    const { accepted, receipt, rejection } = result;
    if (!isRecord(accepted ? receipt : rejection) || (accepted ? rejection : receipt) !== undefined) return fail();
    if ((result.causes !== undefined) !== (accepted && method === 'stepExplained')) return fail();
    const causes = result.causes === undefined ? undefined : parseMoveCauses(result.causes);
    if (causes !== undefined) {
      const events = (receipt as Record<string, unknown>).events;
      if (!Array.isArray(events) || events.length !== causes.events.length
        || events.some((event, index) => !isRecord(event) || event.type !== causes.events[index]!.eventType)) return fail();
    }
    return Object.freeze({
      accepted,
      ...(receipt === undefined ? {} : { receipt: receipt as JsonValue }),
      ...(rejection === undefined ? {} : { rejection: rejection as JsonValue }),
      ...(causes === undefined ? {} : { causes }),
    });
  }

  async publicView(seat: 'north' | 'south'): Promise<Readonly<{
    stateHash: Sha256Hash;
    view: JsonValue;
  }>> {
    const result = await this.call('publicView', { seat });
    if (!isRecord(result) || result.view === undefined) {
      throw new Error('Rust session publicView result was invalid');
    }
    return Object.freeze({
      stateHash: requireHash(result.stateHash, 'stateHash'),
      view: result.view as JsonValue,
    });
  }

  async observe(seat: 'north' | 'south'): Promise<JsonValue> {
    const result = await this.call('observe', { seat });
    if (!isRecord(result) || result.observation === undefined) {
      throw new Error('Rust session observe result was invalid');
    }
    return result.observation as JsonValue;
  }

  async verifyReplay(): Promise<boolean> {
    const result = await this.call('verifyReplay', {});
    if (!isRecord(result) || typeof result.verified !== 'boolean') {
      throw new Error('Rust session verifyReplay result was invalid');
    }
    return result.verified;
  }

  /** Replays the session and says what caused each event and state change of every move. */
  async explain(): Promise<readonly RustMoveCauses[]> {
    const result = await this.call('explain', {});
    if (!isRecord(result) || !Array.isArray(result.moves)) {
      throw new Error('Rust session explain result was invalid');
    }
    return result.moves.map(parseMoveCauses);
  }

  async replaySteps(): Promise<RustReplayStepsReport> {
    return parseReplaySteps(await this.call('replaySteps', {}));
  }

  async exportSession(): Promise<JsonValue> {
    const result = await this.call('exportSession', {});
    return result as JsonValue;
  }

  async exportGameRecord(): Promise<RustGameRecord> {
    return parseRustRecord(await this.call('exportGameRecord', {}));
  }

  async checkpoint(): Promise<JsonValue> {
    const result = await this.call('checkpoint', {});
    if (!isRecord(result) || result.checkpoint === undefined) {
      throw new Error('Rust session checkpoint result was invalid');
    }
    return result.checkpoint as JsonValue;
  }

  async resume(checkpoint: JsonValue): Promise<Readonly<{
    expectedSessionHash: Sha256Hash;
    stateHash: Sha256Hash;
    stateVersion: number;
  }>> {
    const result = await this.call('resume', { checkpoint });
    if (!isRecord(result) || !Number.isSafeInteger(result.stateVersion)) {
      throw new Error('Rust session resume result was invalid');
    }
    return Object.freeze({
      expectedSessionHash: requireHash(result.expectedSessionHash, 'expectedSessionHash'),
      stateHash: requireHash(result.stateHash, 'stateHash'),
      stateVersion: result.stateVersion as number,
    });
  }

  private async call(method: string, params: JsonValue): Promise<unknown> {
    if (this.fatal) throw this.fatal;
    if (this.closed) throw new Error('Rust session-json process is closed');
    const id = this.nextId;
    this.nextId += 1;
    const request = canonicalJson({
      id,
      method,
      params,
      schemaVersion: 1,
    } as JsonValue);
    return await new Promise((resolve, reject) => {
      this.pending.set(id, { method, reject, resolve });
      this.child.stdin.write(`${request}\n`, (error) => {
        if (error) {
          this.pending.delete(id);
          reject(error);
        }
      });
    });
  }

  private onLine(line: string): void {
    if (!line) return;
    let parsed: unknown;
    try {
      parsed = parseJsonWithDuplicateKeyCheck(line, {
        maxNodes: MAX_SESSION_REPLY_NODES,
        maxStringBytes: MAX_SESSION_REPLY_STRING_BYTES,
      });
    } catch (error) {
      this.failAll(error instanceof Error ? error : new Error('invalid session-json response'));
      return;
    }
    if (!isRecord(parsed) || !Number.isSafeInteger(parsed.id)) {
      this.failAll(new Error('session-json response lacked an id'));
      return;
    }
    const waiter = this.pending.get(parsed.id as number);
    if (!waiter) return;
    this.pending.delete(parsed.id as number);
    if (parsed.schemaVersion !== 1 || (parsed.error !== undefined && parsed.result !== undefined)) {
      waiter.reject(new Error('Invalid session-json response envelope'));
      return;
    }
    if (parsed.error !== undefined) {
      const message = isRecord(parsed.error) && typeof parsed.error.message === 'string'
        ? parsed.error.message
        : 'Rust session-json request failed';
      const effect = isRecord(parsed.error) && typeof parsed.error.message === 'string'
        ? parsed.error.sessionEffect : undefined;
      waiter.reject(typeof effect === 'string'
        && ['unchanged', 'capacity', 'unsupported', 'unknown'].includes(effect)
        ? new RustSessionRpcError(message, waiter.method, effect as RustSessionEffect)
        : new Error(message));
      return;
    }
    waiter.resolve(parsed.result);
  }

  private failAll(error: Error): void {
    this.fatal ??= error;
    this.rejectPending(error);
  }

  private rejectPending(error: Error): void {
    for (const waiter of this.pending.values()) waiter.reject(error);
    this.pending.clear();
  }
}
