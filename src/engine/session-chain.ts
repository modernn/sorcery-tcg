import type { JsonValue } from '../authority/canonical-json.ts';
import { identityHash } from '../authority/hash.ts';
import { opaqueActionId, type EngineReceipt } from './contract.ts';
import type { GameManifest } from './game.ts';
import type { RustLegalAction, RustStepResult } from './rust-engine.ts';

type Row = Readonly<Record<string, unknown>>;

const isRow = (value: unknown): value is Row =>
  typeof value === 'object' && value !== null && !Array.isArray(value);
const isHash = (value: unknown): value is string => typeof value === 'string' && /^sha256:[0-9a-f]{64}$/u.test(value);

/**
 * Follows one game through a session, so that each reply is shown to belong to this game at this point.
 * Every check throws: a reply that does not link up is not evidence of anything.
 */
export class SessionChain {
  private readonly engineVersion: string;
  private sequence = 0;
  private stateHash: string;
  private stateVersion: number;

  constructor(
    manifest: Pick<GameManifest, 'engineVersion' | 'manifestId'>,
    opened: Readonly<{ manifestId: string; stateHash: string; stateVersion: number }>,
  ) {
    if (opened.manifestId !== manifest.manifestId) throw new Error('the session opened a different game');
    if (opened.stateVersion !== 0) throw new Error('the session did not open the game at its start');
    this.engineVersion = manifest.engineVersion;
    this.stateHash = opened.stateHash;
    this.stateVersion = opened.stateVersion;
  }

  /** Returns the view once it is known to show the current position to the seat that asked. */
  view(viewed: Readonly<{ stateHash: string; view: JsonValue }>, viewer: 'north' | 'south'): Readonly<Record<string, JsonValue>> {
    const { view } = viewed;
    if (viewed.stateHash !== this.stateHash || !isRow(view) || view.stateVersion !== this.stateVersion
      || view.viewer !== viewer) {
      throw new Error('the engine showed a different position');
    }
    return view as Readonly<Record<string, JsonValue>>;
  }

  /** An action's identity covers its description, seat and position, so a wrong description cannot pass. */
  action(action: RustLegalAction): void {
    if (action.stateVersion !== this.stateVersion
      || opaqueActionId(this.engineVersion, action.seat, action.stateVersion,
        action.descriptor as Parameters<typeof opaqueActionId>[3]) !== action.actionId) {
      throw new Error('the engine described an action that does not match its identity');
    }
  }

  /** Moves on to the position after `action`, and returns the receipt that proves it. */
  advance(action: RustLegalAction, step: RustStepResult): EngineReceipt {
    if (!step.accepted) {
      const { code, message } = isRow(step.rejection) ? step.rejection : {};
      throw new Error(['the engine rejected an action it had issued', code, message]
        .filter((part) => typeof part === 'string').join(': '));
    }
    const receipt: unknown = step.receipt;
    if (step.rejection !== undefined || !isRow(receipt) || receipt.actionId !== action.actionId
      || receipt.seat !== action.seat || receipt.stateVersion !== this.stateVersion
      // One action can move the version on by more than one, as when a trigger resolves before the turn ends.
      || !Number.isSafeInteger(receipt.nextStateVersion) || (receipt.nextStateVersion as number) <= this.stateVersion
      || receipt.preStateHash !== this.stateHash
      || !isHash(receipt.postStateHash) || receipt.receiptSequence !== this.sequence + 1
      || !Array.isArray(receipt.events) || !Array.isArray(receipt.randomDraws)) {
      throw new Error('the engine returned a receipt for something else');
    }
    for (const event of receipt.events as readonly unknown[]) {
      if (!isRow(event) || !isRow(event.cause) || event.cause.actionId !== receipt.actionId
        || event.cause.receiptSequence !== receipt.receiptSequence || typeof event.type !== 'string'
        || !isRow(event.payload)) {
        throw new Error('the engine returned an event for something else');
      }
    }
    const { receiptId, ...body } = receipt;
    if (identityHash(body as JsonValue) !== receiptId) throw new Error('the engine returned an altered receipt');
    this.sequence += 1;
    this.stateHash = receipt.postStateHash;
    this.stateVersion = receipt.nextStateVersion as number;
    return receipt as unknown as EngineReceipt;
  }
}
