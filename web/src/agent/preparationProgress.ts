import {
  useEffect,
  useMemo,
  useState,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from 'react';
import type { CmaWebClient } from '../api/client';
import type { SandboxEvent } from '../api/types';
import { readSandboxHistory } from '../sandbox/eventHistory';
import type { AgentCommand, AgentResourceState } from './controllerTypes';
import { watchRecovery, useReadRuntime } from '../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../data/resourceQuery';
import { retrySchedule } from './transport/readRetry';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import { readPreparation } from './preparationRead';
import { refreshConversation } from './reopenAgent';
import type { ReadinessWake } from './readinessWait';
import { WORKSPACE_READ_RECONNECTING } from './controllerError';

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
  wake: ReadinessWake;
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
  liveCursor,
  hierarchyChanged,
  onIdentityChange,
  wake,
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
    let events: readonly SandboxEvent[] = [];
    let observedStatus: string | undefined;
    const observer = watchRecovery(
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
        ],
      },
      async (signal) => {
        try {
          const next = await readPreparation(
            client,
            agentId,
            signal,
            stateRef,
            setState,
            wake,
            scope.viewerId !== undefined && scope.authEpoch !== undefined
              ? (startedAt) => setLastRead({ scope, startedAt })
              : undefined,
          );
          events = await readSandboxHistory(client, next.detail.sandbox.id, signal, events);
          if (signal.aborted) return;
          setState((current) => {
            if (current.status !== 'ready' || current.detail.id !== agentId) return current;
            const conversation = refreshConversation(current.conversation, next);
            liveCursor.current = conversation.cursor;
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
          failures = 0;
          return { next: 1500, cooldown: 1500 };
        } catch (error) {
          if (!signal.aborted && !onIdentityChange(error)) {
            setActionError(
              error instanceof WorkspaceReadUnavailable
                ? WORKSPACE_READ_RECONNECTING
                : PREPARATION_RECONNECTING,
            );
            return retrySchedule(error, ++failures, 5000);
          }
        }
      },
    );
    return () => observer.dispose();
  }, [
    agentId,
    client,
    pending,
    provisioning,
    setState,
    stateRef,
    setActionError,
    liveCursor,
    hierarchyChanged,
    onIdentityChange,
    wake,
    scope,
    readRuntime,
    authorityContext.subject,
    authorityContext.epoch,
    viewerId,
  ]);
  return provisioning && lastRead?.scope === scope ? lastRead : undefined;
}
