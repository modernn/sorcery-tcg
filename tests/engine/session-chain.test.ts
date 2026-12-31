import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { chmod, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import { canonicalJson, type JsonValue } from '../../src/authority/canonical-json.ts';
import { identityHash } from '../../src/authority/hash.ts';
import { createGameManifest, type GameManifest } from '../../src/engine/game.ts';
import { RustSessionClient, type RustLegalAction, type RustStepResult } from '../../src/engine/rust-engine.ts';
import { SessionChain } from '../../src/engine/session-chain.ts';
import { newDeckEvidence, playCoverageGame } from '../../src/simulator/card-coverage.ts';

const thresholds = { air: 0, earth: 0, fire: 0, water: 0 };
const deck = { avatar: 'avatar', atlas: Array<string>(16).fill('site'), spellbook: Array<string>(36).fill('minion') };
const manifest: GameManifest = createGameManifest({
  authority: { mode: 'private-local', contentHash: `sha256:${'0'.repeat(64)}`, revisionId: 'synthetic-chain' },
  cards: {
    avatar: { cardType: 'avatar', attack: 1, defense: 1, life: 20, drawSpell: false },
    minion: { cardType: 'minion', attack: 1, defense: 1, manaCost: 0, thresholds },
    site: { cardType: 'site', elements: ['earth'] },
  },
  decks: { north: deck, south: deck }, firstSeat: 'north', seed: 1,
});
const text = canonicalJson(manifest as unknown as JsonValue);

test('a real game links up, and any reply from elsewhere is refused', async () => {
  const client = await RustSessionClient.start();
  try {
    const opened = await client.newSession(text);
    assert.throws(() => new SessionChain(manifest, { ...opened, manifestId: 'sha256:other' }), /different game/);
    assert.throws(() => new SessionChain(manifest, { ...opened, stateVersion: 3 }), /at its start/);
    const chain = new SessionChain(manifest, opened);
    const first = await client.publicView('north');
    chain.view(first, 'north');
    assert.throws(() => chain.view(first, 'south'), /different position/);
    const [action] = await client.legalActions('north') as [RustLegalAction];
    chain.action(action);
    assert.throws(() => chain.action({ ...action, descriptor: { kind: 'played', cardId: 'minion' } }), /identity/);
    assert.throws(() => chain.action({ ...action, seat: 'south' }), /identity/);
    assert.throws(() => chain.advance(action, { accepted: false, rejection: { code: 'stale_version', message: 'late' } }),
      /rejected an action it had issued: stale_version: late/);

    const step = await client.step(action);
    const receipt = step.receipt as Record<string, JsonValue>;
    const altered = (change: Record<string, JsonValue>): RustStepResult => {
      const body: Record<string, JsonValue> = { ...receipt, ...change };
      delete body.receiptId;
      return { accepted: true, receipt: { ...body, receiptId: identityHash(body as JsonValue) } as JsonValue };
    };
    const event = (receipt.events as JsonValue[])[0] as Record<string, JsonValue>;
    for (const bad of [
      { accepted: true }, altered({ preStateHash: receipt.postStateHash! }), altered({ receiptSequence: 2 }),
      altered({ actionId: `sha256:${'1'.repeat(64)}` }), altered({ events: null }), altered({ seat: 'south' }),
      altered({ nextStateVersion: 0 }), altered({ nextStateVersion: 1.5 }), altered({ nextStateVersion: null }),
      altered({ events: [{ ...event, cause: { actionId: `sha256:${'1'.repeat(64)}`, receiptSequence: 1 } }] }),
      { accepted: true, receipt: { ...receipt, events: [] } },
    ] as RustStepResult[]) assert.throws(() => chain.advance(action, bad), JSON.stringify(bad).slice(0, 200));

    // An action with a trigger can raise the version by two, and the next view must agree.
    const triggered = new SessionChain(manifest, opened);
    triggered.advance(action, altered({ nextStateVersion: 2 }));
    const after = await client.publicView('north');
    const twoOn = { ...after, view: { ...after.view as Record<string, JsonValue>, stateVersion: 2 } };
    assert.throws(() => triggered.view(after, 'north'), /different position/);
    triggered.view(twoOn, 'north');

    chain.advance(action, step);
    assert.throws(() => chain.view(twoOn, 'north'), /different position/);
    assert.throws(() => chain.advance(action, step), /something else/);
    assert.throws(() => chain.view(first, 'north'), /different position/);
    chain.view(await client.publicView('north'), 'north');
  } finally { await client.close(); }
  assert.equal(client.failure, undefined);
});

test('an earlier game\'s finished view cannot finish the next game', async () => {
  const client = await RustSessionClient.start();
  const tallies = () => ({ chosen: new Map(), north: newDeckEvidence(), south: newDeckEvidence() });
  try {
    const view = client.publicView.bind(client);
    let last: Awaited<ReturnType<typeof view>> | undefined;
    client.publicView = async (seat) => (last = await view(seat));
    assert.equal((await playCoverageGame(client, manifest, tallies(), 900)).status, 'finished');
    const stale = last!;
    client.publicView = async () => stale;
    const next = await playCoverageGame(client, manifest, tallies(), 900);
    assert.ok(next.status === 'stopped' && next.sessionLost);
    assert.match(next.error, /different position/);
  } finally { await client.close(); }
});

test('a session failure after the last reply is kept for the caller', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'sorcery-late-failure-'));
  const executablePath = join(directory, 'session-json');
  try {
    for (const [tail, expected] of [
      ["process.stdout.write('{broken\\n')", /invalid_json/], ['process.exitCode=3', /exited with code 3/], ['', undefined],
    ] as const) {
      await writeFile(executablePath, `#!/usr/bin/env node
import { createInterface } from 'node:readline';
createInterface({input:process.stdin}).on('line',line=>{
 process.stdout.write(JSON.stringify({id:JSON.parse(line).id,schemaVersion:1,result:{verified:true}})+'\\n');
 ${tail}
});
`);
      await chmod(executablePath, 0o755);
      const expectedSha256 = createHash('sha256').update(await readFile(executablePath)).digest('hex');
      const client = await RustSessionClient.start({ executablePath, expectedSha256 });
      assert.equal(await client.verifyReplay(), true);
      await client.close();
      if (expected) assert.match(client.failure?.message ?? '', expected);
      else assert.equal(client.failure, undefined);
    }
  } finally { await rm(directory, { force: true, recursive: true }); }
});

test('a session that has to be stopped counts as failed, and closing answers every open request', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'sorcery-forced-close-'));
  const executablePath = join(directory, 'session-json');
  try {
    for (const [atEnd, expected] of [["process.stdout.write('{broken')", /had to be stopped/], ['process.exit(0)', undefined]] as const) {
      await writeFile(executablePath, `#!/usr/bin/env node
import { createInterface } from 'node:readline';
setInterval(()=>{},1000);
createInterface({input:process.stdin}).on('line',line=>{
 const {id}=JSON.parse(line);
 if(id===1)process.stdout.write(JSON.stringify({id,schemaVersion:1,result:{verified:true}})+'\\n');
}).on('close',()=>{${atEnd}});
`);
      await chmod(executablePath, 0o755);
      const expectedSha256 = createHash('sha256').update(await readFile(executablePath)).digest('hex');
      const client = await RustSessionClient.start({ executablePath, expectedSha256 });
      assert.equal(await client.verifyReplay(), true);
      const open = assert.rejects(client.verifyReplay(), expected ?? /closed before it answered/);
      await client.close();
      await open;
      if (expected) assert.match(client.failure?.message ?? '', expected);
      else assert.equal(client.failure, undefined);
    }
  } finally { await rm(directory, { force: true, recursive: true }); }
});
