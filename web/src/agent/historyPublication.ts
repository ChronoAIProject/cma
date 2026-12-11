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
import { watchRead, useReadRuntime, type ReadResult } from '../data/readScheduler';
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
    const metadataAtStart = metadataVersion.current;
    const observer = watchRead(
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
        resourceClass: 'conversation',
        activity: 'pending',
        enabled: true,
        forgetOnDispose: true,
        notBefore: agentReadRetryAt(stateRef.current) || Date.now() + 5000,
        read: async (signal): Promise<ReadResult<OpeningRead>> => {
          try {
            return openingResult({
              kind: 'ready',
              ready: await loadAgent(client, agentId, signal),
            });
          } catch (error) {
            signal.throwIfAborted();
            if (transientReadFailure(error)) {
              fallback = Math.min(fallback * 2, 30000);
              const next = rateLimitDelay(error, fallback, ++failures);
              return openingResult({ kind: 'retrying' }, Date.now() + next);
            }
            return openingResult({ kind: 'failed', error });
          }
        },
      },
      (observation) => {
        if (observation.kind !== 'ready' || observation.refreshing) return;
        const value = observation.result.value;
        if (value.kind === 'ready') {
          publishHistory(value.ready, false, metadataVersion.current !== metadataAtStart);
        } else if (value.kind === 'failed') {
          actionAbortRef.current?.abort();
          replayAbortRef.current?.abort();
          hydration.current.reset();
          setState(agentReadFailure(value.error));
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

type OpeningRead =
  | { readonly kind: 'partial'; readonly ready: ReadyAgent; readonly preserveEmpty: boolean }
  | { readonly kind: 'ready'; readonly ready: ReadyAgent }
  | {
      readonly kind: 'reopened';
      readonly detail: ReadyAgent['detail'];
      readonly workspace: ReadyAgent['workspace'];
    }
  | { readonly kind: 'failed'; readonly error: unknown; readonly retryAt?: number }
  | { readonly kind: 'retrying' };

function openingResult(value: OpeningRead, retryAt?: number): ReadResult<OpeningRead> {
  return {
    value,
    recovery:
      retryAt === undefined ? { kind: 'settled' } : { kind: 'pending', nextAt: retryAt, retryAt },
  };
}

export function useOpenAgent({
  agentId,
  viewerId,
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
  liveCursorRef,
  actionAbortRef,
  replayAbortRef,
}: {
  readonly agentId: string | undefined;
  readonly viewerId?: string;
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
  readonly liveCursorRef: RefObject<number>;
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
    if (
      loaded.current?.client === client &&
      loaded.current.agentId === agentId &&
      loaded.current.revision === revision &&
      loaded.current.lineage === lineage &&
      stateRef.current.status === 'ready'
    )
      return;

    const retained = stateRef.current;
    const reopening =
      retained.status === 'ready' && !retained.historyLoading && !retained.historyUnavailable;
    hydration.current.reset(reopening ? retained.conversation : undefined);
    if (reopening) liveCursorRef.current = retained.conversation.cursor;
    setActionError(undefined);
    setStreamError(undefined);
    setPending(undefined);
    const metadataAtStart = metadataVersion.current;
    let failures = 0;
    let delivered: OpeningRead | undefined;
    const observerDispose: { current?: () => void } = {};
    const observer = watchRead(
      readRuntime,
      {
        identity: [
          authority.subject ?? viewerId ?? null,
          authority.epoch,
          'manager',
          'agent',
          agentId,
          reopening ? 'reopen-metadata' : 'initial-load',
          resourceScopeId(client),
          revision,
          lineage?.workspaceId ?? (reopening ? retained.workspace.id : null),
          lineage?.sandboxId ?? (reopening ? retained.detail.sandbox.id : null),
          reopening ? retained.v2 !== undefined : false,
        ],
        resourceClass: 'conversation',
        activity: 'pending',
        enabled: true,
        forgetOnDispose: true,
        notBefore: agentReadRetryAt(retained),
        read: async (signal, publish): Promise<ReadResult<OpeningRead>> => {
          const operation = new AbortController();
          const lifetime = AbortSignal.any([signal, operation.signal]);
          try {
            if (reopening) {
              const { detail, workspace } = await reopenAgent(client, retained, lifetime, lineage);
              return openingResult({ kind: 'reopened', detail, workspace });
            }
            const ready = await loadAgent(
              client,
              agentId,
              lifetime,
              true,
              (ready) => publish({ kind: 'partial', ready, preserveEmpty: false }),
              lineage,
              (ready) => publish({ kind: 'partial', ready, preserveEmpty: true }),
            );
            return openingResult({ kind: 'ready', ready });
          } catch (error) {
            signal.throwIfAborted();
            operation.abort();
            const retryAt = transientReadFailure(error)
              ? Date.now() + retrySchedule(error, ++failures).next
              : undefined;
            return openingResult({ kind: 'failed', error, retryAt }, retryAt);
          }
        },
      },
      (observation) => {
        if (observation.kind !== 'ready') return;
        const value = observation.result.value;
        if (value === delivered) return;
        delivered = value;
        const preserveMetadata = metadataVersion.current !== metadataAtStart;
        switch (value.kind) {
          case 'partial':
            publishHistory(value.ready, value.preserveEmpty, preserveMetadata);
            break;
          case 'ready':
            loaded.current = { client, agentId, revision, lineage };
            publishHistory(value.ready, false, preserveMetadata);
            break;
          case 'reopened':
            loaded.current = { client, agentId, revision, lineage };
            if (!preserveMetadata)
              setState((current) =>
                current.status === 'ready'
                  ? { ...current, detail: value.detail, workspace: value.workspace }
                  : current,
              );
            break;
          case 'failed': {
            const retained = retainHistoryOnFailure(value.error, stateRef.current, agentId);
            if (retained?.status === 'ready') {
              setState({ ...retained, historyRetryAt: value.retryAt });
              observerDispose.current?.();
              break;
            }
            actionAbortRef.current?.abort();
            replayAbortRef.current?.abort();
            hydration.current.reset();
            setState(agentReadFailure(value.error, value.retryAt));
            break;
          }
        }
      },
    );
    observerDispose.current = observer.dispose;
    if (
      stateRef.current.status === 'ready' &&
      stateRef.current.historyUnavailable &&
      delivered?.kind === 'failed'
    )
      observer.dispose();
    return observer.dispose;
  }, [
    agentId,
    authority.epoch,
    authority.subject,
    viewerId,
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
    liveCursorRef,
  ]);
}
