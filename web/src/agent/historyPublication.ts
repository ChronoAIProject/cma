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

type OpeningRead =
  | { readonly kind: 'partial'; readonly ready: ReadyAgent; readonly preserveEmpty: boolean }
  | { readonly kind: 'ready'; readonly ready: ReadyAgent }
  | {
      readonly kind: 'reopened';
      readonly detail: ReadyAgent['detail'];
      readonly workspace: ReadyAgent['workspace'];
    }
  | {
      readonly kind: 'failed';
      readonly error: unknown;
      readonly retryAt?: number;
      readonly failures: number;
      readonly repairHistory: boolean;
    };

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
    const repairing = retained.status === 'ready' && retained.historyUnavailable === true;
    const reopening =
      retained.status === 'ready' && !retained.historyLoading && !retained.historyUnavailable;
    if (!repairing) hydration.current.reset(reopening ? retained.conversation : undefined);
    if (reopening) liveCursorRef.current = retained.conversation.cursor;
    setActionError(undefined);
    setStreamError(undefined);
    setPending(undefined);
    const metadataAtStart = metadataVersion.current;
    let delivered: OpeningRead | undefined;
    const observer = watchRead(
      readRuntime,
      {
        identity: [
          authority.subject ?? viewerId ?? null,
          authority.epoch,
          'manager',
          'agent',
          agentId,
          reopening ? 'reopen-metadata' : repairing ? 'history-recovery' : 'initial-load',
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
        notBefore: agentReadRetryAt(retained) || (repairing ? Date.now() + 5000 : undefined),
        read: async (signal, publish, previous): Promise<ReadResult<OpeningRead>> => {
          const last = previous?.value;
          const repairHistory =
            repairing ||
            (last?.kind === 'failed' && last.repairHistory) ||
            (last?.kind === 'ready' && last.ready.historyUnavailable === true);
          const failures = last?.kind === 'failed' ? last.failures + 1 : 1;
          const operation = new AbortController();
          const lifetime = AbortSignal.any([signal, operation.signal]);
          let partial = false;
          const publishPartial = (ready: ReadyAgent, preserveEmpty: boolean) => {
            partial = true;
            publish({ kind: 'partial', ready, preserveEmpty });
          };
          try {
            if (reopening && !repairHistory) {
              const { detail, workspace } = await reopenAgent(client, retained, lifetime, lineage);
              return openingResult({ kind: 'reopened', detail, workspace });
            }
            const ready = await loadAgent(
              client,
              agentId,
              lifetime,
              !repairHistory,
              repairHistory ? undefined : (ready) => publishPartial(ready, false),
              lineage,
              repairHistory ? undefined : (ready) => publishPartial(ready, true),
            );
            return openingResult(
              { kind: 'ready', ready },
              ready.historyUnavailable ? Date.now() + 5000 : undefined,
            );
          } catch (error) {
            signal.throwIfAborted();
            operation.abort();
            let retryAt: number | undefined;
            if (transientReadFailure(error)) {
              const delay = repairHistory
                ? rateLimitDelay(
                    error,
                    Math.min(5000 * 2 ** Math.min(failures, 3), 30_000),
                    failures,
                  )
                : retrySchedule(error, failures).next;
              retryAt = Date.now() + delay;
            }
            return openingResult(
              {
                kind: 'failed',
                error,
                retryAt,
                failures,
                repairHistory: repairHistory || partial || reopening,
              },
              retryAt,
            );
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
            if (!value.ready.historyUnavailable)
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
