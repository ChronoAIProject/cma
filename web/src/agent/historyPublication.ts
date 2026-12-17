import { useEffect, useRef, type Dispatch, type RefObject, type SetStateAction } from 'react';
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
import { firstTaskTerminalObserved, matchesFirstTask } from './firstTaskEvidence';
import type { ConversationHydration } from './transport/hydration';

/** Late history pages carry the opening snapshot, not subsequent resource updates. */
function retainCurrentMetadata(ready: ReadyAgent, current: AgentResourceState): ReadyAgent {
  return current.status === 'ready' &&
    current.v2 === ready.v2 &&
    current.detail.id === ready.detail.id &&
    current.detail.createdAt === ready.detail.createdAt &&
    current.detail.worktree.id === ready.detail.worktree.id &&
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
  | { readonly kind: 'history'; readonly ready: ReadyAgent; readonly preserveEmpty?: boolean }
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

export function useOpenAgent({
  agentId,
  viewerId,
  client,
  lineage,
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
  const { subject, epoch, enabled } = useResourceAuthority();
  const owner = subject ?? viewerId ?? null;
  const visit = JSON.stringify([owner, epoch, agentId, revision, lineage]);
  const loaded = useRef<{ client: CmaWebClient; visit: string }>(undefined);
  const historyScope = JSON.stringify([owner, epoch, agentId]);
  const hydrationScope = useRef<{ client: CmaWebClient; historyScope: string }>(undefined);
  useEffect(() => {
    if (suspended || !enabled) return;
    setPending(undefined);
    if (agentId === undefined) {
      loaded.current = undefined;
      setState({ status: 'idle' });
      return;
    }
    if (
      loaded.current?.client === client &&
      loaded.current.visit === visit &&
      stateRef.current.status === 'ready'
    )
      return;

    const retained = stateRef.current;
    const repairing = retained.status === 'ready' && retained.historyUnavailable === true;
    const reopening =
      retained.status === 'ready' && !retained.historyLoading && !retained.historyUnavailable;
    const sameScope =
      hydrationScope.current?.client === client &&
      hydrationScope.current.historyScope === historyScope;
    if (!sameScope || (!repairing && !(retained.status === 'ready' && retained.historyLoading))) {
      const previousPreview = retained.status === 'ready' && retained.v2 !== undefined;
      hydration.current.reset(
        reopening || previousPreview ? retained.conversation : undefined,
        previousPreview && !reopening ? agentId : undefined,
      );
      hydrationScope.current = { client, historyScope };
    }
    if (reopening) liveCursorRef.current = retained.conversation.cursor;
    setActionError(undefined);
    setStreamError(undefined);
    const metadataAtStart = metadataVersion.current;
    const observer = watchRecovery<OpeningRead>(
      readRuntime,
      {
        identity: [
          owner,
          epoch,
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
        notBefore: agentReadRetryAt(retained) || undefined,
      },
      async (signal, publish, last) => {
        const repairHistory =
          repairing ||
          (last?.kind === 'failed' && last.repairHistory) ||
          (last?.kind === 'history' && last.ready.historyUnavailable === true);
        const failures = last?.kind === 'failed' ? last.failures + 1 : 1;
        const operation = new AbortController();
        const lifetime = AbortSignal.any([signal, operation.signal]);
        let partial = false;
        const publishPartial = (ready: ReadyAgent, preserveEmpty: boolean) => {
          partial = true;
          publish({ kind: 'history', ready, preserveEmpty });
        };
        try {
          if (reopening && !repairHistory) {
            const { detail, workspace } = await reopenAgent(client, retained, lifetime, lineage);
            publish({ kind: 'reopened', detail, workspace });
            return;
          }
          const ready = await loadAgent(
            client,
            agentId,
            lifetime,
            !repairHistory,
            repairHistory ? undefined : (ready) => publishPartial(ready, false),
            lineage,
            (ready) => publishPartial(ready, true),
          );
          publish({ kind: 'history', ready });
          if (ready.historyUnavailable) return { next: 5000, cooldown: 5000, failed: true };
        } catch (error) {
          signal.throwIfAborted();
          operation.abort();
          const delay = transientReadFailure(error)
            ? repairHistory
              ? rateLimitDelay(error, Math.min(5000 * 2 ** Math.min(failures, 3), 30_000), failures)
              : retrySchedule(error, failures).next
            : undefined;
          publish({
            kind: 'failed',
            error,
            retryAt: delay === undefined ? undefined : Date.now() + delay,
            failures,
            repairHistory: repairHistory || partial || reopening,
          });
          if (delay !== undefined) return { next: delay, cooldown: delay, failed: true };
        }
      },
      (value) => {
        const preserveMetadata = metadataVersion.current !== metadataAtStart;
        switch (value.kind) {
          case 'history': {
            const { ready, preserveEmpty } = value;
            if (!ready.historyLoading && !ready.historyUnavailable)
              loaded.current = { client, visit };
            setState((current) => {
              const snapshot = ready.conversation;
              const sameAgent =
                current.status === 'ready' &&
                current.detail.id === ready.detail.id &&
                current.detail.createdAt === ready.detail.createdAt &&
                current.detail.worktree.id === ready.detail.worktree.id &&
                current.workspace.id === ready.workspace.id &&
                current.detail.sandbox.id === ready.detail.sandbox.id &&
                current.v2?.owner === ready.v2?.owner;
              // A transcript can arrive without a V2 head. Its saved rows belong to
              // the creation identity confirmed by both authorized detail reads.
              if (current.status === 'ready' && !sameAgent) hydration.current.reset();
              const incomplete = ready.historyLoading || ready.historyUnavailable;
              const conversation =
                preserveEmpty &&
                sameAgent &&
                snapshot.agentCursor === undefined &&
                snapshot.cursor === 0 &&
                snapshot.messages.length === 0
                  ? current.conversation
                  : hydration.current.merge(snapshot, agentId, !incomplete);
              const previousTurn = sameAgent ? current.recordedFirstTask : undefined;
              const first = ready.detail.firstMessage;
              const incarnation = conversation.agentIncarnation;
              const recordedFirstTask =
                ready.recordedFirstTask ??
                (incarnation !== undefined &&
                first?.purpose === 'task' &&
                firstTaskTerminalObserved(first, conversation.turnOutcomes)
                  ? { incarnation, first }
                  : undefined) ??
                (incomplete &&
                matchesFirstTask(previousTurn, first) &&
                (incarnation === undefined || incarnation === previousTurn?.incarnation)
                  ? previousTurn
                  : undefined);
              liveCursorRef.current = conversation.cursor;
              return {
                status: 'ready',
                ...(preserveMetadata ? retainCurrentMetadata(ready, current) : ready),
                conversation,
                recordedFirstTask,
              };
            });
            break;
          }
          case 'reopened':
            loaded.current = { client, visit };
            if (!preserveMetadata)
              setState((current) =>
                current.status === 'ready'
                  ? { ...current, detail: value.detail, workspace: value.workspace }
                  : current,
              );
            break;
          case 'failed': {
            if (transientReadFailure(value.error)) {
              setState((current) => {
                const retained = retainHistoryOnFailure(value.error, current, agentId);
                return retained?.status === 'ready'
                  ? { ...retained, historyRetryAt: value.retryAt }
                  : agentReadFailure(value.error, value.retryAt);
              });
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
    enabled,
    epoch,
    owner,
    visit,
    historyScope,
    client,
    lineage,
    metadataVersion,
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
