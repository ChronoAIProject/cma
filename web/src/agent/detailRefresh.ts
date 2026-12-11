import {
  useCallback,
  useEffect,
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
import { readAuthority } from '../data/readRuntime';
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
  const trigger = useRef<(resuming?: boolean) => void>(undefined);
  useEffect(() => {
    if (sessionReady) trigger.current?.(true);
  }, [sessionReady]);
  useLayoutEffect(() => {
    if (suspended || !ready || agentId === undefined) return;
    let observer: ReturnType<typeof watchRecovery> | undefined;
    let retryAt = 0;
    let retrying = false;
    let readRevision = 0;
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
    trigger.current = (resuming) => {
      if (resuming) return observer?.resume();
      if (Date.now() < retryAt) return;
      if (observer) return observer.refresh('mutation');
      observer = watchRecovery(runtime, { identity }, async (signal) => {
        const reading = ++readRevision;
        const retained = stateRef.current;
        if (retained.status !== 'ready' || retained.detail.id !== agentId) return;
        const publish = (next?: Awaited<ReturnType<typeof reopenAgent>>) =>
          setState((current) => {
            if (
              signal.aborted ||
              current.status !== 'ready' ||
              current.v2 !== retained.v2 ||
              current.detail.id !== agentId ||
              current.workspace.id !== retained.workspace.id ||
              current.detail.sandbox.id !== retained.detail.sandbox.id ||
              (next
                ? current.detail.workspace.id !== next.detail.workspace.id
                : current.workspaceUnavailable)
            )
              return current;
            metadataVersion.current += 1;
            return {
              ...current,
              ...next,
              ...(next && !current.workspaceUnavailable ? {} : { workspaceUnavailable: !next }),
            };
          });
        try {
          const next = await reopenAgent(client, retained, signal, lineage);
          signal.throwIfAborted();
          retrying = false;
          publish(next);
        } catch (error) {
          if (signal.aborted && reading === readRevision) observer?.refresh('foreground');
          signal.throwIfAborted();
          if (onIdentityChange(error)) return;
          if (!transientReadFailure(error)) {
            console.warn('[agent.detail] Metadata access changed; revalidating the Agent view.');
            reload();
            return;
          }
          if (error instanceof WorkspaceReadUnavailable) publish();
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
      if (!readAuthority(runtime, identity).canRead()) observer.refresh('mutation');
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
  ]);
  const refreshDetail = useCallback(() => trigger.current?.(), []);
  return { refreshDetail, metadataVersion };
}
