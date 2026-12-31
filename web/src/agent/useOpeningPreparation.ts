import { useTransientRead } from '../data/transientRead';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentOpeningPreparation, OpeningAccountRead } from './transport/preparation';
import type { AgentLoadLineage } from './loadAgent';
import { prepareOpeningReads } from './transport/openingReads';
import { readCooldown } from './readCooldown';

/** Only classified personal routes admit protected reads while selection finishes. */
export function useOpeningPreparation(
  client: CmaWebClient,
  agentId: string | undefined,
  owner: string,
  authorized: boolean,
  refused: boolean,
  lineage?: AgentLoadLineage,
  epoch = 0,
  checkingAccess = false,
) {
  const transport = client.agentTransport;
  const active = useRef<AgentOpeningPreparation | undefined>(undefined);
  const early = useRef<{
    readonly request: AbortController;
    readonly account: OpeningAccountRead;
    transferred: boolean;
  }>(undefined);
  useLayoutEffect(
    () => () => {
      early.current?.request.abort();
      early.current = undefined;
    },
    [client, owner, agentId, epoch],
  );
  useLayoutEffect(() => {
    if (!checkingAccess || !transport || !agentId || early.current) return;
    if (readCooldown(client, owner, agentId) > Date.now()) return;
    const request = new AbortController();
    const account = transport.readOpeningAccount(request.signal);
    // Access may settle as shared or refused without a transport consumer.
    void account.catch(() => undefined);
    early.current = { request, account, transferred: false };
  }, [client, transport, owner, agentId, epoch, checkingAccess]);
  // Access revalidation can return a new object for the same resource hierarchy.
  const { agentId: lineageAgentId, workspaceId, sandboxId } = lineage ?? {};
  const scope = useMemo(
    () => ({
      client,
      owner,
      agentId,
      epoch,
      lineage:
        lineageAgentId !== undefined && workspaceId !== undefined && sandboxId !== undefined
          ? { agentId: lineageAgentId, workspaceId, sandboxId }
          : undefined,
    }),
    [client, owner, agentId, epoch, lineageAgentId, workspaceId, sandboxId],
  );
  const handedOff = useRef<typeof scope>(undefined);
  useLayoutEffect(() => {
    if (refused && !checkingAccess) early.current?.request.abort();
    if (!transport || !agentId || refused || handedOff.current === scope) return;
    // A remounted route must not bypass the controller's retained server floor.
    // Its existing retry owner starts the normal load once that deadline expires.
    if (readCooldown(client, owner, agentId) > Date.now()) return;
    const pending = early.current;
    const account =
      pending && !pending.transferred && !pending.request.signal.aborted
        ? pending.account
        : undefined;
    if (pending) pending.transferred = true;
    const preparation = transport.prepareOpening(agentId, owner, account);
    active.current = preparation;
    return () => {
      preparation.release();
      if (active.current === preparation) active.current = undefined;
    };
  }, [client, transport, agentId, owner, refused, scope, checkingAccess]);
  // Register before the controller's load effect so only a classified personal
  // view consumes this selection. authorizeLoad still makes a fresh request.
  useLayoutEffect(() => {
    if (!authorized || refused || !agentId || !active.current) return;
    active.current.handoff();
    handedOff.current = scope;
    const reads = prepareOpeningReads(client, agentId, active.current, scope.lineage);
    return () => reads.release();
  }, [client, transport, agentId, owner, authorized, refused, scope]);
}

interface NavigationPreparation {
  readonly cancel: () => void;
  preparation?: AgentOpeningPreparation;
  reads?: { readonly release: () => void };
  released: boolean;
}

/**
 * Prepare a personal Agent from the navigation intent without caching access.
 * The access read is deliberately the first operation: a navigation row can
 * represent a shared or revoked Agent, so hover must never admit protected
 * transport reads until the server classifies this exact identity.
 */
export function useNavigationOpeningPreparation(
  client: CmaWebClient,
  owner: string,
  enabled = true,
) {
  const read = useTransientRead();
  const active = useRef(new Map<string, NavigationPreparation>());
  const releaseTimers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  const release = useCallback((agentId: string, entry: NavigationPreparation) => {
    if (entry.released) return;
    entry.released = true;
    entry.cancel();
    entry.reads?.release();
    entry.preparation?.release();
    if (active.current.get(agentId) === entry) active.current.delete(agentId);
  }, []);
  const prepare = useCallback(
    (agentId: string) => {
      const transport = client.agentTransport;
      const resources = client.resourceViews;
      if (!enabled || !transport || !resources || active.current.has(agentId)) return;
      const request = read(owner, (signal) => resources.agents.readAccessible(agentId, { signal }));
      const entry: NavigationPreparation = { cancel: request.cancel, released: false };
      active.current.set(agentId, entry);
      void request.result
        .then((detail) => {
          if (entry.released) return;
          if (
            detail.id !== agentId ||
            detail.access === 'shared' ||
            detail.sandbox.status === 'retired'
          )
            return;
          // Navigation is speculative. The route later takes an opening lease;
          // its dedicated navigation lease lets pointer cancellation leave the
          // route-owned selection alive when activation already began.
          entry.preparation = transport.prepareNavigation(agentId, owner);
          entry.reads = prepareOpeningReads(client, agentId, entry.preparation, {
            agentId: detail.id,
            workspaceId: detail.workspace.id,
            sandboxId: detail.sandbox.id,
          });
        })
        .catch((error: unknown) => {
          if (!entry.released)
            console.debug('[agent.navigation] opening preparation unavailable', {
              reason: error instanceof Error ? error.name : 'unknown',
            });
        });
    },
    [client, enabled, owner, read],
  );
  const onIntent = useCallback(
    (agentId: string, activeIntent: boolean) => {
      clearTimeout(releaseTimers.current.get(agentId));
      if (activeIntent) {
        releaseTimers.current.delete(agentId);
        prepare(agentId);
        return;
      }
      const timer = setTimeout(() => {
        releaseTimers.current.delete(agentId);
        const entry = active.current.get(agentId);
        if (entry !== undefined) release(agentId, entry);
      }, 250);
      releaseTimers.current.set(agentId, timer);
    },
    [prepare, release],
  );
  useEffect(() => {
    const entries = active.current;
    const timers = releaseTimers.current;
    return () => {
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
      for (const [agentId, entry] of entries) release(agentId, entry);
    };
  }, [enabled, read, release]);
  return onIntent;
}
