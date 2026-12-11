import {
  useCallback,
  useEffect,
  useRef,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from 'react';
import type { AgentCommand, AgentResourceState } from './controllerTypes';
import {
  loadAgent,
  transientReadFailure,
  type AgentLoadLineage,
  type ReadyAgent,
} from './loadAgent';
import type { CmaWebClient } from '../api/client';
import { watchRecovery, useReadRuntime } from '../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../data/resourceQuery';
import { rateLimitDelay, retrySchedule } from './transport/readRetry';
import { agentReadFailure, agentReadRetryAt, retainHistoryOnFailure } from './controllerError';
import { reopenAgent } from './reopenAgent';
import type { ConversationHydration } from './transport/hydration';

/** History publications reconcile hydration with events already received on the live stream. */
export function useHistoryPublication(
  agentId: string | undefined,
  setState: Dispatch<SetStateAction<AgentResourceState>>,
  hydration: RefObject<ConversationHydration>,
  liveCursor: RefObject<number>,
) {
  return useCallback(
    (ready: ReadyAgent, preserveEmpty = false, retainMetadata = false) => {
      if (agentId === undefined) return;
      setState((current) => {
        const conversation =
          preserveEmpty &&
          current.status === 'ready' &&
          ready.conversation.agentCursor === undefined &&
          ready.conversation.cursor === 0 &&
          ready.conversation.messages.length === 0
            ? current.conversation
            : hydration.current.merge(
                ready.conversation,
                agentId,
                !ready.historyLoading && !ready.historyUnavailable,
              );
        liveCursor.current = conversation.cursor;
        return {
          status: 'ready',
          ...(retainMetadata ? retainCurrentMetadata(ready, current) : ready),
          conversation,
        };
      });
    },
    [agentId, setState, hydration, liveCursor],
  );
}

/** Late history pages carry the opening snapshot, not subsequent resource updates. */
export function retainCurrentMetadata(ready: ReadyAgent, current: AgentResourceState): ReadyAgent {
  return current.status === 'ready' &&
    current.v2 === ready.v2 &&
    current.detail.id === ready.detail.id &&
    current.workspace.id === ready.workspace.id &&
    current.detail.sandbox.id === ready.detail.sandbox.id
    ? {
        ...ready,
        detail: current.detail,
        workspace: current.workspace,
        ...(current.workspaceUnavailable ? { workspaceUnavailable: true } : {}),
      }
    : ready;
}

/** Retrying unavailable history is independent of resource-triggered metadata refreshes. */
export function useHistoryRetry({
  agentId,
  client,
  suspended,
  historyUnavailable,
  publishHistory,
  setState,
  stateRef,
  actionAbortRef,
  replayAbortRef,
  hydration,
  metadataVersion,
}: {
  readonly agentId?: string;
  readonly client: CmaWebClient;
  readonly suspended: boolean;
  readonly historyUnavailable: boolean;
  readonly publishHistory: ReturnType<typeof useHistoryPublication>;
  readonly setState: Dispatch<SetStateAction<AgentResourceState>>;
  readonly stateRef: RefObject<AgentResourceState>;
  readonly actionAbortRef: RefObject<AbortController | undefined>;
  readonly replayAbortRef: RefObject<AbortController | undefined>;
  readonly hydration: RefObject<ConversationHydration>;
  readonly metadataVersion: RefObject<number>;
}) {
  const readRuntime = useReadRuntime();
  const authority = useResourceAuthority();
  useEffect(() => {
    if (suspended || !historyUnavailable || agentId === undefined) return;
    let failures = 0;
    let fallback = 5000;
    const observer = watchRecovery(
      readRuntime,
      {
        identity: [
          authority.subject ?? null,
          authority.epoch,
          'manager',
          'agent',
          agentId,
          'history-recovery',
          resourceScopeId(client),
        ],
        notBefore:
          stateRef.current.status === 'ready' && stateRef.current.historyRetryAt
            ? stateRef.current.historyRetryAt
            : Date.now() + 5000,
      },
      async (signal) => {
        const metadataAtStart = metadataVersion.current;
        try {
          const ready = await loadAgent(client, agentId, signal);
          if (!signal.aborted)
            publishHistory(ready, false, metadataVersion.current !== metadataAtStart);
        } catch (error) {
          if (signal.aborted) return;
          if (transientReadFailure(error)) {
            fallback = Math.min(fallback * 2, 30000);
            const next = rateLimitDelay(error, fallback, ++failures);
            return { next, cooldown: next, failed: true };
          }
          actionAbortRef.current?.abort();
          replayAbortRef.current?.abort();
          hydration.current.reset();
          setState(agentReadFailure(error));
        }
      },
    );
    return () => observer.dispose();
  }, [
    agentId,
    client,
    historyUnavailable,
    publishHistory,
    setState,
    stateRef,
    suspended,
    metadataVersion,
    actionAbortRef,
    replayAbortRef,
    hydration,
    readRuntime,
    authority.subject,
    authority.epoch,
  ]);
}

export function useOpenAgent({
  agentId,
  client,
  lineage,
  publishHistory,
  revision,
  setActionError,
  setPending,
  setState,
  setStreamError,
  stateRef,
  suspended,
  metadataVersion,
  hydration,
  liveCursor,
  actionAbortRef,
  replayAbortRef,
}: {
  readonly agentId: string | undefined;
  readonly client: CmaWebClient;
  readonly lineage: AgentLoadLineage | undefined;
  readonly publishHistory: ReturnType<typeof useHistoryPublication>;
  readonly revision: number;
  readonly setActionError: Dispatch<SetStateAction<string | undefined>>;
  readonly setPending: Dispatch<SetStateAction<AgentCommand | undefined>>;
  readonly setState: Dispatch<SetStateAction<AgentResourceState>>;
  readonly setStreamError: Dispatch<SetStateAction<string | undefined>>;
  readonly stateRef: RefObject<AgentResourceState>;
  readonly suspended: boolean;
  readonly metadataVersion: RefObject<number>;
  readonly hydration: RefObject<ConversationHydration>;
  readonly liveCursor: RefObject<number>;
  readonly actionAbortRef: RefObject<AbortController | undefined>;
  readonly replayAbortRef: RefObject<AbortController | undefined>;
}) {
  const readRuntime = useReadRuntime();
  const authority = useResourceAuthority();
  const loaded = useRef<
    | { client: CmaWebClient; agentId?: string; revision: number; lineage?: AgentLoadLineage }
    | undefined
  >(undefined);
  useEffect(() => {
    if (suspended) return;
    if (agentId === undefined) {
      loaded.current = undefined;
      setState({ status: 'idle' });
      return;
    }
    let failures = 0;
    const observer = watchRecovery(
      readRuntime,
      {
        identity: [
          authority.subject ?? null,
          authority.epoch,
          'manager',
          'agent',
          agentId,
          'initial-load',
          resourceScopeId(client),
          // Opening publishes into this controller's hydration and retained state.
          resourceScopeId(stateRef),
        ],
        notBefore: agentReadRetryAt(stateRef.current),
      },
      async (lifetimeSignal) => {
        const metadataAtStart = metadataVersion.current;
        const operation = new AbortController();
        const signal = AbortSignal.any([lifetimeSignal, operation.signal]);
        setActionError(undefined);
        setStreamError(undefined);
        setPending(undefined);
        if (
          loaded.current?.client === client &&
          loaded.current.agentId === agentId &&
          loaded.current.revision === revision &&
          loaded.current.lineage === lineage &&
          stateRef.current.status === 'ready'
        )
          return;
        const retained = stateRef.current;
        const reopen =
          retained.status === 'ready' && !retained.historyLoading && !retained.historyUnavailable;
        hydration.current.reset(reopen ? retained.conversation : undefined);
        if (!reopen && retained.status !== 'ready') setState({ status: 'loading' });
        else if (reopen) liveCursor.current = retained.conversation.cursor;
        return (
          reopen
            ? reopenAgent(client, retained, signal, lineage)
            : loadAgent(
                client,
                agentId,
                signal,
                true,
                (ready) => {
                  if (!signal.aborted)
                    publishHistory(ready, false, metadataVersion.current !== metadataAtStart);
                },
                lineage,
                (ready) => {
                  if (!signal.aborted)
                    publishHistory(ready, true, metadataVersion.current !== metadataAtStart);
                },
              )
        )
          .then((ready) => {
            if (signal.aborted) return;
            loaded.current = { client, agentId, revision, lineage };
            setState((current) => {
              const conversation =
                reopen && current.status === 'ready'
                  ? current.conversation
                  : hydration.current.merge(ready.conversation, agentId, !ready.historyUnavailable);
              liveCursor.current = conversation.cursor;
              return {
                status: 'ready',
                ...(metadataVersion.current === metadataAtStart
                  ? ready
                  : retainCurrentMetadata(ready, current)),
                conversation,
              };
            });
            return undefined;
          })
          .catch((error: unknown) => {
            if (!lifetimeSignal.aborted) {
              operation.abort();
              const schedule = transientReadFailure(error)
                ? retrySchedule(error, ++failures)
                : undefined;
              const retained = retainHistoryOnFailure(error, stateRef.current, agentId);
              if (retained !== undefined) {
                setState({
                  ...retained,
                  ...(schedule ? { historyRetryAt: Date.now() + schedule.next } : {}),
                });
                return undefined;
              }
              actionAbortRef.current?.abort();
              replayAbortRef.current?.abort();
              hydration.current.reset();
              setState(agentReadFailure(error, schedule ? Date.now() + schedule.next : undefined));
              return schedule;
            }
            return undefined;
          });
      },
    );
    return () => observer.dispose();
  }, [
    agentId,
    authority.epoch,
    authority.subject,
    client,
    lineage,
    metadataVersion,
    publishHistory,
    readRuntime,
    revision,
    setActionError,
    setPending,
    setStreamError,
    setState,
    stateRef,
    suspended,
    actionAbortRef,
    replayAbortRef,
    hydration,
    liveCursor,
  ]);
}
