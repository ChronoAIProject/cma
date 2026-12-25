import { parseRecord, type TransportRecord } from './journalRecord';
import type { ControlRecord } from './controlRecord';
import { IdentityChangedError } from './identity';
import type { V2AgentEventItem } from '@cma/client';
import { tabRecords, type TabStorage } from './tabRecords';
import { clearOwnerDrafts } from '../draftStorage';
import {
  promptIntentJournal,
  settingsIntentJournal,
  type RetainedSettingsEditor,
} from '../settingsIntent';

const PREFIX = 'cma:agent-transport:v1:';
const IDENTITY = `${PREFIX}identity`;
export type AgentTransport = 'agui' | 'responses_v2';

function storageFailure(): Error {
  return new Error(
    'Your pending message could not be recovered. Restore browser storage before sending.',
  );
}

function readIdentity(storage: TabStorage): { user: string; epoch: string } | undefined {
  const source = storage.getItem(IDENTITY);
  if (source === null) return undefined;
  const value: unknown = JSON.parse(source);
  if (typeof value !== 'object' || value === null) throw storageFailure();
  const row = value as Record<string, unknown>;
  if (
    typeof row.user !== 'string' ||
    !row.user ||
    typeof row.epoch !== 'string' ||
    !row.epoch ||
    Object.keys(row).some((key) => key !== 'user' && key !== 'epoch')
  )
    throw storageFailure();
  return { user: row.user, epoch: row.epoch };
}

/** A speculative account read cannot replace an identity established while it waited. */
export function guardAgentTransportIdentity(storage: TabStorage): () => void {
  const identity = readIdentity(storage);
  return () => {
    const current = readIdentity(storage);
    if (current?.user !== identity?.user || current?.epoch !== identity?.epoch)
      throw new IdentityChangedError();
  };
}

/** Clear only this tab's Agent transport state after logout or an account change. */
export function clearAgentTransport(storage: TabStorage): void {
  // Memory first. A failed deletion must not leave the previous account's text on screen.
  tabRecords(storage, PREFIX).forget();
  const keys: string[] = [];
  for (let index = 0; index < storage.length; index += 1) {
    const key = storage.key(index);
    if (key?.startsWith(PREFIX)) keys.push(key);
  }
  // Removing identity first invalidates outstanding journal handles, even if a
  // subsequent storage deletion fails. An old asynchronous callback cannot write.
  storage.removeItem(IDENTITY);
  for (const key of keys) storage.removeItem(key);
}

/** Bind retained requests to one authenticated account and local sign-in epoch. */
export function agentTransportJournal(
  storage: TabStorage,
  user: string,
  agent: string,
  makeKey: () => string = () => crypto.randomUUID(),
): AgentTransportJournal {
  if (!user || !agent) throw new Error('Sign in and select an Agent before sending.');
  const records = tabRecords(storage, PREFIX);
  let identity = readIdentity(storage);
  if (identity?.user !== user) {
    clearAgentTransport(storage);
    identity = { user, epoch: makeKey() };
    storage.setItem(IDENTITY, JSON.stringify(identity));
  }
  records.load();
  return new AgentTransportJournal(records.stored, identity, agent, records.remembered);
}

export function readRetainedPromptIntent(storage: TabStorage, user: string, agent: string) {
  const identity = readIdentity(storage);
  if (!user || !agent || identity?.user !== user) return undefined;
  return new AgentTransportJournal(storage, identity, agent).promptSettingsIntent().read();
}

type StopRecovery =
  | {
      readonly phase: 'pending' | 'sending' | 'refused';
      readonly sourceCommandId?: string;
      readonly retryAt?: number;
    }
  /** The server's receipt, kept but not shown until this account is verified again. */
  | {
      readonly phase: 'accepted';
      readonly commandId: string;
      readonly sourceCommandId?: undefined;
      readonly retryAt?: undefined;
    };

const liveStopDispatches = new Set<string>();

/**
 * What this tab has saved about Stop and approvals for one Agent, from memory. Rendering reads only
 * this. The messages have a record of their own.
 */
export interface SavedCommands {
  selected(): AgentTransport | undefined;
  readControl(): ControlRecord | null;
  readStopRecovery(control: ControlRecord): StopRecovery | undefined;
  stopRepeatableAt(control: ControlRecord): number | undefined;
}

export class AgentTransportJournal implements SavedCommands {
  private readonly key: string;
  private invalidated = false;
  /** The same records from memory, including the account they belong to. */
  readonly saved: SavedCommands;

  constructor(
    private readonly storage: TabStorage,
    private readonly identity: { readonly user: string; readonly epoch: string },
    private readonly agent: string,
    remembered?: TabStorage,
  ) {
    this.saved = remembered ? new AgentTransportJournal(remembered, identity, agent) : this;
    this.key = `${PREFIX}${encodeURIComponent(identity.user)}:${encodeURIComponent(agent)}`;
  }

  get agentId(): string {
    return this.agent;
  }

  /**
   * This tab's record about the Agent: its place, its name and the sign-in it belongs to. Whoever
   * writes it uses this storage, because `saved` never looks at another one.
   */
  get record(): { readonly storage: TabStorage; readonly key: string; readonly epoch: string } {
    return { storage: this.storage, key: this.key, epoch: this.identity.epoch };
  }

  /** Fails once this tab belongs to another account or sign-in. */
  requireCurrent(): void {
    if (this.invalidated) throw new IdentityChangedError();
    const identity = readIdentity(this.storage);
    if (identity?.user !== this.identity.user || identity.epoch !== this.identity.epoch)
      throw new IdentityChangedError();
  }

  settingsIntent<Body>(
    kind: RetainedSettingsEditor,
    parseBody: (value: unknown) => Body | undefined,
  ) {
    return settingsIntentJournal(
      this.storage,
      `${this.key}:configuration:${kind}:${this.identity.epoch}`,
      () => this.requireCurrent(),
      parseBody,
    );
  }

  promptSettingsIntent() {
    return promptIntentJournal(
      this.storage,
      `${this.key}:configuration:prompt-fingerprint:${this.identity.epoch}`,
      () => this.requireCurrent(),
    );
  }

  private current(): TransportRecord | undefined {
    this.requireCurrent();
    const source = this.storage.getItem(this.key);
    return source === null ? undefined : parseRecord(source, this.agent, this.identity.epoch);
  }

  /** An old request must never erase a newer account's journal. */
  invalidate(): void {
    this.current();
    this.invalidated = true;
    try {
      try {
        clearOwnerDrafts(this.identity.user, this.storage);
      } finally {
        clearAgentTransport(this.storage);
      }
    } catch (cause) {
      throw new IdentityChangedError({ cause });
    }
  }

  private save(value: TransportRecord): void {
    const previous = this.current()?.control;
    // Validate before writing, and save before any caller may perform network IO.
    const bytes = JSON.stringify(value);
    parseRecord(bytes, this.agent, this.identity.epoch);
    this.storage.setItem(this.key, bytes);
    if (
      previous?.body.command.type === 'cancel' &&
      previous.commandId === null &&
      (value.control?.key !== previous.key || value.control.commandId !== null)
    ) {
      try {
        this.storage.removeItem(this.savedStopKey(previous));
      } catch {
        // A stale entry cannot match another request.
      }
    }
  }

  /** Selection is stable across reloads, flag changes and capability outages. */
  select(enabled: boolean): AgentTransport {
    const current = this.current();
    if (current !== undefined) return current.transport;
    const transport = enabled ? 'responses_v2' : 'agui';
    this.save({
      agent: this.agent,
      epoch: this.identity.epoch,
      transport,
      input: null,
      control: null,
    });
    return transport;
  }

  selected(): AgentTransport | undefined {
    return this.current()?.transport;
  }

  readControl(): ControlRecord | null {
    return this.current()?.control ?? null;
  }

  private savedStopKey({ key, responseId, body }: ControlRecord): string {
    const target = JSON.stringify([
      key,
      responseId,
      body.turn_sequence,
      body.expected_agent_revision,
    ]);
    return `${this.key}:stop-recovery:${this.identity.epoch}:${encodeURIComponent(target)}`;
  }

  private retainsStop(control: ControlRecord): boolean {
    const current = this.readControl();
    return (
      current?.body.command.type === 'cancel' &&
      current.commandId === null &&
      this.savedStopKey(current) === this.savedStopKey(control)
    );
  }

  /** Record the send before it leaves. The returned callback records an answer that was not an acceptance. */
  beginStopDispatch(control: ControlRecord) {
    const saved = this.readStopRecovery(control);
    if (
      !this.retainsStop(control) ||
      (saved && (saved.phase !== 'pending' || (saved.retryAt ?? 0) > Date.now()))
    )
      throw new Error('The retained control changed while its receipt was being recovered.');
    const dispatch = this.savedStopKey(control);
    this.writeStopRecovery(control, { ...saved, phase: 'sending' });
    liveStopDispatches.add(dispatch);
    return (phase?: 'pending' | 'refused', retryAt?: number) => {
      liveStopDispatches.delete(dispatch);
      if (phase && this.retainsStop(control))
        this.writeStopRecovery(control, { ...saved, phase, retryAt });
    };
  }

  /**
   * Keep a receipt as soon as the server gives it. `readControl` still reports the
   * request as unconfirmed, so nobody sees the result before the account is verified.
   */
  keepStopReceipt(control: ControlRecord, commandId: string): void {
    if (!this.retainsStop(control)) return;
    try {
      this.writeStopRecovery(control, { phase: 'accepted', commandId });
    } catch {
      // Without storage the receipt stays on the server, under the same key.
    }
  }

  /**
   * No acceptance was found, so a press may send the same key and body again. The
   * server returns the first receipt for a key it already has. False while this tab
   * is still sending the request.
   */
  releaseStop(control: ControlRecord): boolean {
    if (liveStopDispatches.has(this.savedStopKey(control))) return false;
    const saved = this.readStopRecovery(control);
    if (saved?.phase === 'sending' && this.retainsStop(control))
      this.writeStopRecovery(control, { ...saved, phase: 'pending' });
    return true;
  }

  /** The time the server named for an unanswered Stop, while it lies ahead. */
  stopRepeatableAt(control: ControlRecord): number | undefined {
    const retryAt = this.readStopRecovery(control)?.retryAt ?? 0;
    return retryAt > Date.now() ? retryAt : undefined;
  }

  readStopRecovery(control: ControlRecord): StopRecovery | undefined {
    this.requireCurrent();
    if (control.body.command.type !== 'cancel' || control.commandId !== null) return;
    const raw = this.storage.getItem(this.savedStopKey(control));
    if (raw === null) return;
    const data = JSON.parse(raw) as Partial<
      Record<'phase' | 'commandId' | 'sourceCommandId' | 'retryAt', unknown>
    > | null;
    const phase = typeof data?.phase === 'string' ? data.phase.trimEnd() : '';
    if (phase === 'accepted' && typeof data?.commandId === 'string' && data.commandId.trim())
      return { phase, commandId: data.commandId };
    if (
      !data ||
      !['pending', 'sending', 'refused', 'conflict', 'retry', 'reconciled'].includes(phase) ||
      (data.sourceCommandId !== undefined &&
        (typeof data.sourceCommandId !== 'string' || !data.sourceCommandId.trim())) ||
      (data.retryAt !== undefined && !Number.isSafeInteger(Number(data.retryAt)))
    )
      throw storageFailure();
    return {
      sourceCommandId: data.sourceCommandId,
      phase: phase === 'sending' || phase === 'refused' ? phase : 'pending',
      retryAt: Number(data.retryAt ?? 0),
    };
  }

  private writeStopRecovery(control: ControlRecord, recovery: StopRecovery): void {
    this.storage.setItem(
      this.savedStopKey(control),
      JSON.stringify(
        recovery.phase === 'accepted'
          ? recovery
          : // Leave enough room before dispatch to persist a Retry-After even at quota.
            { ...recovery, retryAt: String(recovery.retryAt ?? 0).padStart(16, '0') },
      ),
    );
  }

  retainControl(control: ControlRecord, sourceCommandId?: string): ControlRecord {
    const current = this.current();
    if (current?.transport !== 'responses_v2')
      throw new Error('This Agent has not selected the Responses transport.');
    if (current.control?.commandId === null) {
      if (
        current.control.responseId !== control.responseId ||
        JSON.stringify(current.control.body) !== JSON.stringify(control.body)
      )
        throw new Error('Recover your pending action before requesting a different action.');
      return current.control;
    }
    if (control.body.command.type === 'cancel' && sourceCommandId !== undefined)
      this.writeStopRecovery(control, { sourceCommandId, phase: 'pending' });
    this.save({ ...current, control });
    return this.readControl()!;
  }

  acceptedControl(key: string, commandId: string): void {
    const current = this.current();
    const control = current?.control;
    if (
      current === undefined ||
      control === null ||
      control === undefined ||
      control.key !== key ||
      (control.commandId !== null && control.commandId !== commandId)
    )
      throw new Error('The action receipt does not match the retained request.');
    this.save({ ...current, control: { ...control, commandId } });
  }

  /** A durable turn end satisfies only a standalone Stop, never an accompanying input. */
  settleStop(
    responseId: string,
    turnSequence: number,
    snapshot?: readonly V2AgentEventItem[],
  ): boolean {
    const current = this.current();
    const control = current?.control;
    if (!current || control?.commandId !== null || control.body.command.type !== 'cancel')
      return false;
    if (control.responseId !== responseId || control.body.turn_sequence !== turnSequence) {
      // A reopened snapshot can contain several completed replies after the lost Stop.
      const target = control.body.turn_sequence;
      let bound = false;
      const closed = snapshot?.some(({ kind, response_binding }) => {
        if (kind?.type === 'turn_started')
          bound =
            kind.turn_sequence === target &&
            response_binding?.turn_sequence === target &&
            response_binding.response_id === control.responseId;
        return (
          bound &&
          (kind?.type === 'turn_completed' ||
            kind?.type === 'turn_cancelled' ||
            kind?.type === 'turn_failed') &&
          kind.turn_sequence === target
        );
      });
      if (!closed) return false;
    }
    try {
      this.save({ ...current, control: null });
    } catch (error) {
      if (error instanceof IdentityChangedError) throw error;
      // A failed local write must not discard the terminal replay or the retained request.
      return false;
    }
    return true;
  }

  updatePendingStop(key: string, next: ControlRecord | null, sourceCommandId?: string): boolean {
    const current = this.current();
    const stop = current?.control;
    if (
      !current ||
      stop?.key !== key ||
      stop.commandId !== null ||
      stop.body.command.type !== 'cancel'
    )
      return false;
    if (next !== null && sourceCommandId !== undefined)
      this.writeStopRecovery(next, { sourceCommandId, phase: 'pending' });
    this.save({ ...current, control: next });
    return true;
  }

  /** Only an authoritative refusal of this exact pending intent permits replacement. */
  refusedControl(key: string): void {
    const current = this.current();
    if (current?.control?.key !== key || current.control.commandId !== null)
      throw new Error('The refusal does not match the pending action.');
    this.save({ ...current, control: null });
  }
}
