import { raceWithAbortSignal } from '@cma/client';
import type { ReadOptions } from '../../api/client';
import type { AgentV2Session, OpenOptions } from './client';
import { createIdentityHandoff, type CurrentUser } from './identityGate';

export interface AgentTransportPreparation {
  /** Transfer this exact preparation to the first navigation load. */
  readonly handoff: () => void;
  /** Ordinary modal cleanup cancels preparation; intended navigation transfers it. */
  readonly release: () => void;
}

export interface AgentOpeningPreparation extends AgentTransportPreparation {
  /**
   * Speculative reads can transfer only with their exact transport selection. An open conversation
   * already has one, so this one ends with the transfer. `false` if they cannot transfer.
   */
  readonly adoptNavigation?: (connected: boolean) => boolean;
  /** Only a classified personal route may admit reads before selection finishes. */
  readonly authorizeRead: (signal: AbortSignal) => Promise<{
    readonly owner: string;
    readonly assertCurrent: () => void;
    readonly registerPreview?: () => ((session: AgentV2Session) => boolean) | undefined;
    readonly selectedEvents?: Promise<AgentV2Session['events'] | undefined>;
  }>;
}

interface PreparedTransport {
  readonly agent: string;
  readonly owner: string;
  readonly request: AbortController;
  readonly result: Promise<AgentV2Session | undefined>;
  readonly identity: Promise<AgentV2Session>;
  readonly leases: Set<object>;
  readonly finalCheck: { started: boolean; openingRead: boolean; preview?: () => boolean };
  admission?: 'selecting' | 'joined';
  transferred: boolean;
}

type LeaseKind = 'basic' | 'opening' | 'navigation';

/** One exact-Agent handoff per client, with no cached eligibility or account authority. */
export function createTransportPreparation(
  select: (
    agent: string,
    read: ReadOptions,
    owner: string,
    onIdentity: (session: AgentV2Session) => void,
    onFinalCheck: () => void,
  ) => Promise<AgentV2Session | undefined>,
  open: (agent: string, read: OpenOptions) => Promise<AgentV2Session | undefined>,
  check: CurrentUser,
) {
  let prepared: PreparedTransport | undefined;
  const retain = (value: PreparedTransport, kind: LeaseKind = 'basic'): AgentOpeningPreparation => {
    const lease = {};
    value.leases.add(lease);
    return {
      adoptNavigation:
        kind === 'navigation'
          ? (connected) => {
              if (prepared !== value || value.request.signal.aborted) return false;
              if (connected && !value.transferred) {
                value.transferred = true;
                prepared = undefined;
              }
              return value.transferred;
            }
          : undefined,
      async authorizeRead(signal) {
        const current = AbortSignal.any([signal, value.request.signal]);
        current.throwIfAborted();
        value.finalCheck.openingRead = true;
        if (value.admission === 'selecting') value.admission = 'joined';
        // Register after personal access. Only a selection whose check has not
        // started yet can share this request through the same identity gate.
        const [session, owner] = await Promise.all([
          raceWithAbortSignal(current, () => value.identity),
          check(current),
        ]);
        current.throwIfAborted();
        session.assertOwner(owner);
        const assertCurrent = () => {
          current.throwIfAborted();
          session.journal.requireCurrent();
        };
        // The selection's final check follows eligibility IO. A retained v2
        // selection has no eligibility IO and this admission is already fresh.
        // Waiting for selection prevents speculative v2 reads on legacy routes.
        const selectedEvents = raceWithAbortSignal(current, () => value.result).then((selected) => {
          assertCurrent();
          return selected?.events;
        });
        // The caller may cancel without ever attaching a replay consumer.
        void selectedEvents.catch(() => undefined);
        return {
          owner: session.owner,
          assertCurrent,
          registerPreview() {
            if (value.finalCheck.started) return;
            return (selected) => selected === session && value.finalCheck.preview?.() === true;
          },
          selectedEvents,
        };
      },
      handoff() {
        if (value.leases.has(lease) && prepared === value && !value.request.signal.aborted)
          value.transferred = true;
      },
      release() {
        value.leases.delete(lease);
        // Once consumed, the load owns cancellation. A speculative navigation
        // must keep its selection alive while the activated route still holds
        // a lease, but a cancelled route retains its original abort semantics.
        if (
          kind === 'navigation'
            ? value.transferred || value.leases.size > 0 || prepared !== value
            : kind === 'opening'
              ? prepared !== value
              : value.transferred || value.leases.size > 0
        )
          return;
        value.request.abort();
        if (prepared === value) prepared = undefined;
      },
    };
  };
  const create = (agent: string, owner: string) => {
    prepared?.request.abort();
    const request = new AbortController();
    let identified!: (session: AgentV2Session) => void;
    let failed!: (error: unknown) => void;
    const identity = new Promise<AgentV2Session>((resolve, reject) => {
      identified = resolve;
      failed = reject;
    });
    // Selection failures remain on result; identity has a separate early reader.
    void identity.catch(() => undefined);
    const finalCheck = { started: false, openingRead: false };
    const value: PreparedTransport = {
      agent,
      owner,
      request,
      finalCheck,
      result: select(agent, { signal: request.signal }, owner, identified, () => {
        finalCheck.started = true;
      }).catch((error: unknown) => {
        failed(error);
        throw error;
      }),
      identity,
      leases: new Set(),
      admission: 'selecting',
      transferred: false,
    };
    // Only a selection, access read and load registered synchronously can
    // share the initial proof. Eligibility can still require a later check.
    queueMicrotask(() => {
      value.admission = undefined;
    });
    prepared = value;
    // Preparation can fail before navigation attaches its consumer.
    void value.result.catch(() => undefined);
    return value;
  };
  return {
    prepare: (agent: string, owner: string): AgentTransportPreparation =>
      retain(create(agent, owner)),
    /** Overlap a classified navigation with the route's fresh authorization. */
    prepareNavigation(agent: string, owner: string): AgentOpeningPreparation {
      const value =
        prepared?.agent === agent && prepared.owner === owner && !prepared.request.signal.aborted
          ? prepared
          : create(agent, owner);
      return retain(value, 'navigation');
    },
    /** Overlap route classification without replacing an exact creation handoff. */
    prepareOpening(agent: string, owner: string): AgentOpeningPreparation {
      const value =
        prepared?.agent === agent && prepared.owner === owner && !prepared.request.signal.aborted
          ? prepared
          : create(agent, owner);
      return retain(value, 'opening');
    },
    async openForLoad(agent: string, read: OpenOptions = {}): Promise<AgentV2Session | undefined> {
      read.signal?.throwIfAborted();
      const value = prepared;
      if (value === undefined || !value.transferred) return open(agent, read);
      prepared = undefined;
      if (value.agent !== agent || (read.owner !== undefined && value.owner !== read.owner)) {
        value.request.abort();
        return open(agent, read);
      }
      const simultaneousRead = value.admission === 'joined';
      const pendingOpeningCheck = value.finalCheck.openingRead && !value.finalCheck.started;
      const abort = () => value.request.abort();
      read.signal?.addEventListener('abort', abort, { once: true });
      try {
        const session = await value.result;
        read.signal?.throwIfAborted();
        value.request.signal.throwIfAborted();
        // A route registered while eligibility is pending is already covered
        // by the subsequent account check. Never adopt an in-flight proof.
        const checkedAfterLoad = pendingOpeningCheck && value.finalCheck.started;
        if (checkedAfterLoad && session) value.finalCheck.preview = createIdentityHandoff();
        if (!simultaneousRead && !checkedAfterLoad) session?.discardEntryHandoff();
        return session ?? (await open(agent, read));
      } finally {
        read.signal?.removeEventListener('abort', abort);
      }
    },
  };
}
