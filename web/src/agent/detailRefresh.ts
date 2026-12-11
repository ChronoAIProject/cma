import {
  useCallback,
  useLayoutEffect,
  useRef,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from 'react';
import type { CmaWebClient } from '../api/client';
import type { AgentResourceState } from './controllerTypes';
import { transientReadFailure, type AgentLoadLineage } from './loadAgent';
import { useQuerySession } from '../data/queryIdentity';
import { resourceScopeId } from '../data/resourceQuery';
import { useReadRuntime, watchRecovery } from '../data/readScheduler';
import { reopenAgent } from './reopenAgent';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import { rateLimitDelay } from './transport/readRetry';

interface Options {
  readonly client: CmaWebClient;
  readonly agentId?: string;
  readonly viewerId?: string;
  readonly suspended: boolean;
  readonly ready: boolean;
  readonly revision: number;
  readonly lineage?: AgentLoadLineage;
  readonly stateRef: RefObject<AgentResourceState>;
  readonly setState: Dispatch<SetStateAction<AgentResourceState>>;
  readonly reload: () => void;
  readonly onIdentityChange: (error: unknown) => boolean;
}

/** Event-driven metadata reads never restart history hydration or the live subscription. */
export function useAgentDetailRefresh({
  client,
  agentId,
  viewerId,
  suspended,
  ready,
  revision,
  lineage,
  stateRef,
  setState,
  reload,
  onIdentityChange,
}: Options) {
  const runtime = useReadRuntime();
  const { subject, ready: sessionReady, epoch } = useQuerySession();
  const metadataVersion = useRef(0);
  const trigger = useRef<() => void>(undefined);
  useLayoutEffect(() => {
    if (suspended || !ready || agentId === undefined) return;
    let observer: ReturnType<typeof watchRecovery> | undefined;
    let retryAt = 0;
    let retrying = false;
    const identity = [
      subject ?? viewerId ?? null,
      epoch,
      'manager',
      'agent',
      agentId,
      'metadata-refresh',
      resourceScopeId(client),
      revision,
      lineage?.workspaceId ?? null,
      lineage?.sandboxId ?? null,
    ] as const;
    trigger.current = () => {
      if (Date.now() < retryAt) return;
      if (observer) return observer.refresh('mutation');
      observer = watchRecovery(runtime, { identity }, async (signal) => {
        const retained = stateRef.current;
        if (retained.status !== 'ready' || retained.detail.id !== agentId) return;
        try {
          const next = await reopenAgent(client, retained, signal, lineage);
          signal.throwIfAborted();
          retrying = false;
          setState((current) => {
            if (
              signal.aborted ||
              current.status !== 'ready' ||
              current.v2 !== retained.v2 ||
              current.detail.id !== next.detail.id ||
              current.workspace.id !== next.workspace.id ||
              current.detail.workspace.id !== next.detail.workspace.id ||
              current.detail.sandbox.id !== next.detail.sandbox.id
            )
              return current;
            metadataVersion.current += 1;
            return {
              ...current,
              detail: next.detail,
              workspace: next.workspace,
              ...(current.workspaceUnavailable ? { workspaceUnavailable: false } : {}),
            };
          });
        } catch (error) {
          signal.throwIfAborted();
          if (onIdentityChange(error)) return;
          if (!transientReadFailure(error)) {
            console.warn('[agent.detail] Metadata access changed; revalidating the Agent view.');
            reload();
            return;
          }
          if (error instanceof WorkspaceReadUnavailable) {
            setState((current) => {
              if (
                signal.aborted ||
                current.status !== 'ready' ||
                current.v2 !== retained.v2 ||
                current.detail.id !== agentId ||
                current.workspace.id !== retained.workspace.id ||
                current.workspaceUnavailable
              )
                return current;
              metadataVersion.current += 1;
              return { ...current, workspaceUnavailable: true };
            });
          }
          const delay = rateLimitDelay(error, 5000);
          retryAt = Date.now() + delay;
          const next = retrying ? undefined : delay;
          retrying = next !== undefined;
          console.warn('[agent.detail] Metadata refresh unavailable.', {
            retryScheduled: retrying,
            cooldownMs: delay,
          });
          return { next, cooldown: delay, failed: retrying };
        }
        return { cooldown: 0 };
      });
    };
    return () => {
      trigger.current = undefined;
      observer?.dispose();
    };
  }, [
    client,
    agentId,
    viewerId,
    suspended,
    ready,
    revision,
    lineage,
    stateRef,
    setState,
    reload,
    onIdentityChange,
    epoch,
    subject,
    runtime,
    sessionReady,
  ]);
  const refreshDetail = useCallback(() => trigger.current?.(), []);
  return { refreshDetail, metadataVersion };
}
