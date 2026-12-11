import {
  useEffect,
  useMemo,
  useState,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentDetail, SandboxEvent } from '../api/types';
import { readSandboxHistory } from '../sandbox/eventHistory';
import type { AgentCommand, AgentResourceState } from './controllerTypes';
import { watchRecovery, useReadRuntime } from '../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../data/resourceQuery';
import { retrySchedule } from './transport/readRetry';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import { loadAgent } from './loadAgent';
import { loadV2Agent } from './transport/load';
import { isIdentityChanged } from './transport/identity';
import { refreshConversation } from './reopenAgent';
import { WORKSPACE_READ_RECONNECTING } from './controllerError';

/** Observe startup without repeatedly loading the still-empty conversation. */
export async function prepareAgentSnapshot(
  client: CmaWebClient,
  agentId: string,
  signal: AbortSignal,
  current: AgentResourceState,
  publish: (detail: AgentDetail) => void,
  onAuthorizedRead?: (startedAt: number) => void,
) {
  if (current.status !== 'ready' || current.detail.id !== agentId) return;
  const lineage = {
    agentId,
    workspaceId: current.detail.workspace.id,
    sandboxId: current.detail.sandbox.id,
  };
  let publishPreparation: (() => void) | undefined;
  // V2 has durable replay for an active first message. Retained legacy tabs
  // still need their JSON reconciliation while first-message delivery is pending.
  if (
    current.detail.status === 'starting' ||
    (current.v2 !== undefined && current.detail.firstMessage !== undefined)
  ) {
    await current.v2?.authorize(signal);
    signal.throwIfAborted();
    const startedAt = performance.now();
    const detail = await client.readAgent(agentId, { signal });
    signal.throwIfAborted();
    if (
      detail.id !== agentId ||
      detail.workspace.id !== lineage.workspaceId ||
      detail.sandbox.id !== lineage.sandboxId ||
      detail.worktree.id !== current.detail.worktree.id
    )
      throw new Error('Agent projections changed identity.');
    onAuthorizedRead?.(startedAt);
    if (
      detail.status === current.detail.status &&
      detail.sandbox.status === current.detail.sandbox.status &&
      JSON.stringify(detail.firstMessage) === JSON.stringify(current.detail.firstMessage)
    )
      return undefined;
    // Keep the pending preparation view alive during history hydration.
    if (
      detail.firstMessage &&
      !['completed', 'failed', 'recovery_required'].includes(detail.firstMessage.state)
    )
      publishPreparation = () => publish(detail);
  }
  // Keep the selected transport and journal, with a fresh handle so live replay
  // restarts at the new snapshot cursor. Loading still checks current authority.
  if (current.v2 === undefined) {
    publishPreparation?.();
    return loadAgent(client, agentId, signal, false, undefined, lineage);
  }
  return loadV2Agent(
    client,
    agentId,
    signal,
    current.v2.forSnapshotRefresh(),
    false,
    undefined,
    lineage,
    undefined,
    publishPreparation,
  );
}

export function preparationBackoff(attempt: number) {
  return Math.min(1000 * 2 ** Math.min(attempt, 3), 5000) * (0.9 + Math.random() * 0.2);
}

type PreparationEvidence =
  | { kind: 'authorized'; startedAt: number }
  | { kind: 'progress'; detail: AgentDetail; startedAt?: number }
  | {
      kind: 'ready';
      next: NonNullable<Awaited<ReturnType<typeof prepareAgentSnapshot>>>;
      events: readonly SandboxEvent[];
      startedAt?: number;
    }
  | { kind: 'failed'; error: unknown };

const PREPARATION_RECONNECTING = 'Preparation progress could not be refreshed. Reconnecting.';

interface Options {
  agentId?: string;
  client: CmaWebClient;
  pending?: AgentCommand;
  provisioning: boolean;
  stateRef: RefObject<AgentResourceState>;
  setState: Dispatch<SetStateAction<AgentResourceState>>;
  setActionError: Dispatch<SetStateAction<string | undefined>>;
  liveCursor: RefObject<number>;
  hierarchyChanged: RefObject<(() => void) | undefined>;
  onIdentityChange: (error: unknown) => boolean;
  hintRef?: RefObject<(() => void) | undefined>;
  authority?: { readonly viewerId?: string; readonly authEpoch?: number };
}

export function usePreparationProgress({
  agentId,
  client,
  pending,
  provisioning,
  stateRef,
  setState,
  setActionError,
  liveCursor: liveCursorRef,
  hierarchyChanged,
  onIdentityChange,
  hintRef,
  authority,
}: Options) {
  const { viewerId, authEpoch } = authority ?? {};
  const scope = useMemo(
    () => ({ client, agentId, viewerId, authEpoch }),
    [client, agentId, viewerId, authEpoch],
  );
  const [lastRead, setLastRead] = useState<{ scope: typeof scope; startedAt: number }>();
  const readRuntime = useReadRuntime();
  const authorityContext = useResourceAuthority();
  useEffect(() => {
    if (!provisioning || agentId === undefined || pending !== undefined) return;
    let failures = 0;
    let unchanged = 0;
    let events: readonly SandboxEvent[] = [];
    let observedStatus: string | undefined;
    const initial = stateRef.current;
    const lineage = initial.status === 'ready' ? initial.detail : undefined;
    const observer = watchRecovery<PreparationEvidence>(
      readRuntime,
      {
        identity: [
          viewerId ?? authorityContext.subject ?? null,
          authorityContext.epoch,
          'manager',
          'agent',
          agentId,
          'preparation',
          resourceScopeId(client),
          lineage?.workspace.id ?? null,
          lineage?.sandbox.id ?? null,
          initial.status === 'ready' && initial.v2 !== undefined,
        ],
      },
      async (signal, publish) => {
        let startedAt: number | undefined;
        try {
          const snapshot = stateRef.current;
          const next = await prepareAgentSnapshot(
            client,
            agentId,
            signal,
            snapshot,
            (detail) => publish({ kind: 'progress', detail, startedAt }),
            (at) => {
              startedAt = at;
              publish({ kind: 'authorized', startedAt: at });
            },
          );
          failures = 0;
          if (!next) return { next: preparationBackoff(unchanged++), cooldown: 1000 };
          unchanged = 0;
          events = await readSandboxHistory(client, next.detail.sandbox.id, signal, events);
          publish({ kind: 'ready', next, events, startedAt });
          return { next: 1500, cooldown: 1500 };
        } catch (error) {
          signal.throwIfAborted();
          publish({ kind: 'failed', error });
          if (!isIdentityChanged(error)) return retrySchedule(error, ++failures, 5000);
        }
      },
      (evidence) => {
        if (
          'startedAt' in evidence &&
          evidence.startedAt !== undefined &&
          scope.viewerId !== undefined &&
          scope.authEpoch !== undefined
        )
          setLastRead({ scope, startedAt: evidence.startedAt });
        switch (evidence.kind) {
          case 'authorized':
            break;
          case 'progress': {
            const { detail } = evidence;
            setState((current) =>
              current.status === 'ready' &&
              current.detail.id === detail.id &&
              current.detail.workspace.id === detail.workspace.id &&
              current.detail.sandbox.id === detail.sandbox.id &&
              current.detail.worktree.id === detail.worktree.id &&
              Date.parse(current.detail.updatedAt) <= Date.parse(detail.updatedAt)
                ? { ...current, detail }
                : current,
            );
            break;
          }
          case 'ready': {
            const { next, events } = evidence;
            setState((current) => {
              if (current.status !== 'ready' || current.detail.id !== agentId) return current;
              if (
                current.detail.sandbox.id !== next.detail.sandbox.id ||
                current.detail.workspace.id !== next.detail.workspace.id ||
                current.detail.worktree.id !== next.detail.worktree.id
              )
                return current;
              const conversation = refreshConversation(current.conversation, next);
              liveCursorRef.current = conversation.cursor;
              return { status: 'ready', ...next, conversation, sandboxEvents: events };
            });
            setActionError((current) =>
              current === PREPARATION_RECONNECTING || current === WORKSPACE_READ_RECONNECTING
                ? undefined
                : current,
            );
            if (next.detail.status !== 'starting' && observedStatus !== next.detail.status)
              hierarchyChanged.current?.();
            observedStatus = next.detail.status;
            break;
          }
          case 'failed':
            if (!onIdentityChange(evidence.error))
              setActionError(
                evidence.error instanceof WorkspaceReadUnavailable
                  ? WORKSPACE_READ_RECONNECTING
                  : PREPARATION_RECONNECTING,
              );
            break;
        }
      },
    );
    if (hintRef) hintRef.current = () => observer.refresh('event');
    return () => {
      if (hintRef) hintRef.current = undefined;
      observer.dispose();
    };
  }, [
    agentId,
    client,
    pending,
    provisioning,
    setState,
    stateRef,
    setActionError,
    liveCursorRef,
    hierarchyChanged,
    onIdentityChange,
    hintRef,
    scope,
    readRuntime,
    authorityContext.subject,
    authorityContext.epoch,
    viewerId,
  ]);
  return provisioning && lastRead?.scope === scope ? lastRead : undefined;
}
