import { ApiError, type Cma } from '@cma/client';
import type { ReadOptions } from '../../api/client';
import {
  agentTransportJournal,
  guardAgentTransportIdentity,
  type AgentTransportJournal,
} from './journal';
import { IdentityChangedError } from './identity';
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
  readonly events: Cma['agentEventsV2'];
  readonly responses: Cma['responsesV2'];
  readonly findOlderInput: Cma['agui']['findInputReceipt'];
  private entryHandoff?: () => boolean;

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
    this.findOlderInput = (request, options) => sdk.agui.findInputReceipt(request, options);
  }

  get owner(): string {
    return this.user;
  }

  async authorize(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity(this.options.currentUser, signal);
  }

  /** A message must not wait for the check of a background read either. */
  async authorizeInput(signal?: AbortSignal): Promise<void> {
    return this.checkIdentity(this.inputUser, signal);
  }

  /** The conversation, its stream and Stop never wait for this check. */
  async authorizeBackground(signal?: AbortSignal): Promise<void> {
    const { currentUser } = this.options;
    return this.checkIdentity((attempt) => currentUser(attempt, { background: true }), signal);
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
    this.journal.requireCurrent();
    const current = await currentUser(signal);
    signal?.throwIfAborted();
    this.assertOwner(current);
  }

  assertOwner(current: string | undefined): void {
    this.journal.requireCurrent();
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
    this.journal.requireCurrent();
    const handoff = this.entryHandoff;
    this.discardEntryHandoff();
    if (!handoff?.()) await this.authorize(signal);
    signal.throwIfAborted();
    this.journal.requireCurrent();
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
