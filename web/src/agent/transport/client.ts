import {
  ApiError,
  type Cma,
  type V2ResponseReceipt,
  type V2ResponseControls,
  type AnswerContext,
} from '@cma/client';
import type { ReadOptions } from '../../api/client';
import { currentTransportUser } from '../../auth/retryMetadata';
import { foregroundAccount, readAuthority, type ReadRuntime } from '../../data/readRuntime';
import {
  agentTransportJournal,
  guardAgentTransportIdentity,
  type AgentTransportJournal,
} from './journal';
import { IdentityChangedError } from './identity';
import { inputRetryAt, recoverAgentInput, submitAgentInput } from './submit';
import { createTransportPreparation } from './preparation';
import { withRequestRecovery, type RecoveryPolicy, type RequestRecovery } from './requestRecovery';
import {
  createIdentityGate,
  createIdentityHandoff,
  IDENTITY_HANDOFF_ENABLED,
  type CurrentUser,
} from './identityGate';

export interface AgentTransportOptions {
  readonly storage: Storage;
  /** Recheck the authenticated account before requests and before exposing reads. */
  readonly currentUser: CurrentUser;
  /** Replica recovery is opt-in; the browser build supplies the approved policy. */
  readonly recovery?: RecoveryPolicy;
}

export class AgentV2Session {
  private static readonly usedFirstReplyControls = new WeakSet<V2ResponseControls>();
  private approvalProjectionInvalidated = false;

  invalidateApprovalProjection() {
    this.approvalProjectionInvalidated = true;
  }
  get approvalProjectionAvailable() {
    return !this.approvalProjectionInvalidated;
  }

  readonly events: Cma['agentEventsV2'];
  readonly responses: Cma['responsesV2'];
  private firstReplyControls?: V2ResponseControls;
  private entryHandoff?: () => boolean;
  private lastReplay?: { epoch: number; at: number };
  private admissions = {
    entries: new Map<string, { receipt: V2ResponseReceipt; input: string }>(),
    count: 0,
  };

  recordAcceptedInput(receipt: V2ResponseReceipt, input: string): void {
    const previous = this.admissions.entries.get(receipt.commandId);
    if (previous && previous.receipt.responseId !== receipt.responseId)
      throw new Error('Command response changed.');
    if (!previous) this.admissions.count += 1;
    this.admissions.entries.set(receipt.commandId, { receipt, input });
    try {
      this.journal.queuedInputs.remember([receipt]);
    } catch {
      // Status reconciliation retains the in-memory receipt and retries persistence.
    }
  }

  knownInputs() {
    return this.admissions.entries.values();
  }

  forgetAcceptedInput(commandId: string, responseId: string | undefined) {
    const previous = this.admissions.entries.get(commandId);
    if (previous?.receipt.responseId === responseId) this.admissions.entries.delete(commandId);
  }

  retainedQueueCommands() {
    const { interruption, queuedInputs, queuedCancellation } = this.journal;
    const latest = this.journal.read();
    const cancellation = queuedCancellation.read();
    return new Set([
      latest?.state === 'accepted' ? latest.receipt.commandId : undefined,
      interruption.read()?.receipt?.commandId,
      cancellation?.commandId === null ? cancellation.body.source_command_id : undefined,
      ...[...queuedInputs.read(), ...queuedInputs.unappliedEdits()].map(
        (intent) => intent.commandId,
      ),
    ]);
  }

  /** Control receipts rerender the view but do not admit another queued input. */
  get admittedInputCount() {
    return this.admissions.count;
  }

  constructor(
    private readonly sdk: Cma,
    readonly journal: AgentTransportJournal,
    private readonly user: string,
    private readonly options: AgentTransportOptions,
    private readonly cancelUser: CurrentUser = options.currentUser,
    private readonly inputUser: CurrentUser = options.currentUser,
  ) {
    this.events = sdk.agentEventsV2;
    this.responses = sdk.responsesV2;
  }

  get owner(): string {
    return this.user;
  }

  /** Only the current view may offer a single-use first-reply revision. */
  offerFirstReplyControls(observed: V2ResponseControls) {
    if (AgentV2Session.usedFirstReplyControls.has(observed)) return;
    this.firstReplyControls = observed;
    return () => {
      if (this.firstReplyControls === observed) this.firstReplyControls = undefined;
    };
  }

  takeFirstReplyControls() {
    const observed = this.firstReplyControls;
    this.firstReplyControls = undefined;
    if (observed) AgentV2Session.usedFirstReplyControls.add(observed);
    return observed;
  }

  /** A fresh replay handle keeps the tab's selection and pending-input journal. */
  forSnapshotRefresh(): AgentV2Session {
    const refreshed = new AgentV2Session(
      this.sdk,
      this.journal,
      this.user,
      this.options,
      this.cancelUser,
      this.inputUser,
    );
    refreshed.admissions = this.admissions;
    return refreshed;
  }

  async authorize(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity(this.options.currentUser, signal);
  }

  async authorizeReplay(runtime: ReadRuntime, epoch: number, signal: AbortSignal) {
    const previous = this.lastReplay;
    this.lastReplay = { epoch, at: Date.now() };
    return previous?.epoch === epoch && previous.at < foregroundAccount(runtime).after
      ? this.authorizeForeground(runtime, epoch, signal)
      : this.authorize(signal);
  }

  async authorizeForeground(runtime: ReadRuntime, epoch: number, signal: AbortSignal) {
    const { provider, after } = foregroundAccount(runtime);
    if (!provider) return this.authorize(signal);
    const authority = readAuthority(runtime, [
      this.owner,
      epoch,
      'responses',
      'agent',
      this.journal.agentId,
      'replay',
    ]);
    if (!authority.canRead()) throw new DOMException('Read unavailable', 'AbortError');
    await this.checkIdentity(currentTransportUser(provider, after), signal);
    if (!authority.canRead()) throw new DOMException('Read unavailable', 'AbortError');
  }

  /** A message must not wait for the check of a background read either. */
  async authorizeInput(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity(this.inputUser, signal);
  }

  /** Cancel must not wait for an unrelated projection's identity request. */
  async authorizeCancel(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity((attempt) => this.cancelUser(attempt, { manual: true }), signal);
  }

  /** The same check for a lookup that nobody asked for. After a failure it waits like a poll. */
  async authorizeStopLookup(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity(this.cancelUser, signal);
  }

  async requireStopAccess(signal: AbortSignal, timeoutMs?: number): Promise<void> {
    const access = await this.sdk.resourceAccess.effective('agent', this.journal.agentId, {
      signal,
      timeoutMs,
    });
    if (!access.capabilities.includes('operate_agent'))
      throw new ApiError(403, 'You do not have access to this Agent.');
  }

  private async checkIdentity(currentUser: CurrentUser, signal?: AbortSignal): Promise<void> {
    this.discardEntryHandoff();
    signal?.throwIfAborted();
    this.journal.read();
    const current = await currentUser(signal);
    signal?.throwIfAborted();
    this.assertOwner(current);
  }

  assertOwner(current: string | undefined): void {
    this.journal.read();
    if (current !== this.user) {
      this.journal.invalidate();
      throw new IdentityChangedError();
    }
  }

  retainEntryHandoff(): void {
    this.entryHandoff = createIdentityHandoff(IDENTITY_HANDOFF_ENABLED);
  }

  discardEntryHandoff(): void {
    this.entryHandoff = undefined;
  }

  async authorizeLoad(signal: AbortSignal): Promise<void> {
    signal.throwIfAborted();
    this.journal.read();
    const handoff = this.entryHandoff;
    this.discardEntryHandoff();
    if (!handoff?.()) await this.authorize(signal);
    signal.throwIfAborted();
    this.journal.read();
  }

  pending(): {
    readonly input?: string;
    readonly accepted?: string;
    readonly acceptedSteering?: string;
    readonly acceptedInterruption?: string;
    readonly interrupting?: boolean;
    readonly control?: boolean;
    readonly inputRetryAt?: number;
  } {
    try {
      const { saved } = this.journal;
      const input = saved.read();
      const control = saved.readControl();
      const interruption = saved.interruption.read();
      return {
        accepted: input?.state === 'accepted' ? input.input : undefined,
        acceptedSteering:
          control?.commandId != null && control.body.command.type === 'steer'
            ? control.body.command.text
            : undefined,
        input: input?.state === 'pending' ? input.input : undefined,
        acceptedInterruption: interruption?.receipt != null ? interruption.body.text : undefined,
        interrupting: interruption?.receipt === null,
        inputRetryAt: inputRetryAt(saved),
        control: control?.commandId === null || interruption?.receipt === null,
      };
    } catch {
      // A stale view may finish rendering while sign-out invalidates its journal.
      // Every mutation still rechecks identity and refuses a stale handle.
      return {};
    }
  }

  async send(
    input: string,
    onAccepted: (receipt: V2ResponseReceipt) => void,
    signal?: AbortSignal,
    onReceiptObserved?: (receipt: V2ResponseReceipt) => void,
    answerContext?: AnswerContext,
    onRetained?: (key: string) => void,
    beforeSubmit?: () => number | undefined,
    onDispatch?: () => void,
  ) {
    return this.withRecovery(signal, async (recovery) => {
      await recovery.retry(() => this.checkIdentity(this.inputUser, recovery.signal));
      const afterTurnSequence = beforeSubmit?.();
      return submitAgentInput(this.sdk, this.journal, input, {
        onAccepted: (receipt) => {
          this.recordAcceptedInput(receipt, input);
          onAccepted(receipt);
        },
        onReceiptObserved,
        onRetained,
        onDispatch,
        answerContext,
        afterTurnSequence,
        signal: recovery.signal,
        recovery,
        authorize: () => this.checkIdentity(this.inputUser, recovery.signal),
      });
    });
  }

  async recover(
    onAccepted: (receipt: V2ResponseReceipt) => void,
    signal?: AbortSignal,
    retryAborted = false,
    canRetryAborted?: () => boolean,
  ) {
    return this.withRecovery(signal, async (recovery) => {
      await recovery.retry(() => this.checkIdentity(this.inputUser, recovery.signal));
      const input = this.journal.read()?.input;
      return recoverAgentInput(
        this.sdk,
        this.journal,
        {
          onAccepted: (receipt) => {
            if (input !== undefined) this.recordAcceptedInput(receipt, input);
            onAccepted(receipt);
          },
          signal: recovery.signal,
          recovery,
          authorize: () => this.checkIdentity(this.inputUser, recovery.signal),
          canRetryAborted,
        },
        retryAborted,
      );
    });
  }

  async recoverLegacySuggestion(signal?: AbortSignal) {
    return this.withRecovery(signal, async (recovery) => {
      await recovery.retry(() => this.checkIdentity(this.inputUser, recovery.signal));
      const input = this.journal.legacySuggestion.read();
      if (!input || input.state !== 'pending') return input?.receipt?.runId;
      const receipt = await recovery.retry(() =>
        this.sdk.agui.findInputReceipt(
          {
            threadId: this.journal.agentId,
            runId: input.key,
            forwardedProps: { answerContext: input.answerContext },
            messages: [{ role: 'user', content: input.input }],
          },
          {
            idempotencyKey: input.key,
            signal: recovery.signal,
            timeoutMs: recovery.timeoutMs ?? 5000,
          },
        ),
      );
      if (!receipt?.runId) return undefined;
      await recovery.retry(() => this.checkIdentity(this.inputUser, recovery.signal));
      recovery.signal.throwIfAborted();
      this.journal.legacySuggestion.accepted(input.key, receipt.runId);
      return receipt.runId;
    });
  }

  withRecovery<T>(
    signal: AbortSignal | undefined,
    operation: (context: RequestRecovery) => Promise<T>,
    eligible = true,
  ) {
    return withRequestRecovery(
      signal,
      eligible && this.options.recovery
        ? this.options.recovery
        : { enabled: false, delay: () => 0 },
      operation,
    );
  }
}

export interface OpenOptions extends ReadOptions {
  /** The account that the page shows. Nothing is saved or read for another one. */
  readonly owner?: string;
}

/** The authenticated server flag selects a new tab; retained v2 work keeps its transport. */
export function createAgentTransport(sdk: Cma, options: AgentTransportOptions) {
  const gate = createIdentityGate(options.currentUser);
  // Shared across every Agent: at most one extra fresh identity read, even when
  // many tabs cancel concurrently. All gates retain the same journal authority.
  const cancelGate = createIdentityGate(options.currentUser);
  // Send and receipt/recovery checks cannot wait for background observation.
  // Keep Cancel independent too: three bounded gates, never one per Agent.
  const inputGate = createIdentityGate(options.currentUser);
  const gatedOptions = { ...options, currentUser: gate.check };
  const sessions = new Map<string, AgentV2Session>();
  const select = async (
    agent: string,
    read: OpenOptions = {},
    expectedOwner?: string,
    onIdentity?: (session: AgentV2Session) => void,
    onFinalCheck?: () => void,
  ): Promise<AgentV2Session | undefined> => {
    read.signal?.throwIfAborted();
    const checkIdentity =
      expectedOwner === undefined ? undefined : guardAgentTransportIdentity(options.storage);
    const user = await gate.check(read.signal);
    read.signal?.throwIfAborted();
    checkIdentity?.();
    if (expectedOwner !== undefined && user !== expectedOwner) throw new IdentityChangedError();
    if (user === undefined) throw new Error('Sign in to open this Agent.');
    if (read.owner !== undefined && user !== read.owner) throw new IdentityChangedError();
    const journal = agentTransportJournal(options.storage, user, agent);
    const session = new AgentV2Session(
      sdk,
      journal,
      user,
      gatedOptions,
      cancelGate.check,
      inputGate.check,
    );
    onIdentity?.(session);
    let selected = journal.selected();
    let enabled = false;
    if (selected === undefined) {
      try {
        const eligibility = await sdk.agentEventsV2.readTransportEligibility({
          signal: read.signal,
        });
        enabled = eligibility.enabled && eligibility.live_fragments;
      } catch (error) {
        read.signal?.throwIfAborted();
        // A throttled selection must remain retryable, never pin legacy transport.
        if (error instanceof ApiError && (error.status === 429 || error.retryAfterMs !== undefined))
          throw error;
        // Older or unavailable servers cannot select a new v2 tab.
      }
    }
    // Eligibility crosses an IO boundary, so only an existing v2 selection can
    // reuse the immediately preceding account check. Legacy semantics stay intact.
    if (!IDENTITY_HANDOFF_ENABLED || selected !== 'responses_v2') {
      onFinalCheck?.();
      await session.authorize(read.signal);
    }
    selected ??= journal.select(enabled);
    if (selected === 'responses_v2') session.retainEntryHandoff();
    sessions.set(agent, session);
    return selected === 'responses_v2' ? session : undefined;
  };
  const open = (agent: string, read: OpenOptions = {}) => select(agent, read);
  const legacySession = (agent: string | undefined, owner: string | undefined) => {
    const session = agent === undefined ? undefined : sessions.get(agent);
    if (session?.owner !== owner) return undefined;
    try {
      return session?.journal.saved.selected() === 'agui' ? session : undefined;
    } catch {
      return undefined;
    }
  };
  return {
    open,
    legacySession,
    identityFence: () => guardAgentTransportIdentity(options.storage),
    ...createTransportPreparation(select, open, gate.check),
  };
}
