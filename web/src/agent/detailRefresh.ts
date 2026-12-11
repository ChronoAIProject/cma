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
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';
import { reopenAgent } from './reopenAgent';
import { agentReadRetryAt } from './controllerError';
import { WorkspaceReadUnavailable } from '../api/rest/workspaceRead';
import { rateLimitDelay } from './transport/readRetry';
import { discardOpeningReads } from './transport/openingReads';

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
  const startRead = useTransientRead();
  const { ready: sessionReady, signal: sessionSignal, epoch } = useQuerySession();
  // Keep the view lifetime and retry deadline through same-account session renewal.
  const authority = useRef({ startRead, ready: sessionReady, signal: sessionSignal });
  const resume = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    authority.current = { startRead, ready: sessionReady, signal: sessionSignal };
    if (sessionReady) resume.current?.();
  }, [startRead, sessionReady, sessionSignal]);
  const metadataVersion = useRef(0);
  const trigger = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    if (suspended || !ready || agentId === undefined) return;
    let active = true;
    let inFlight: ReturnType<typeof startRead> | undefined;
    let queued = false;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let retryAt = 0;
    let pendingRetry = false;
    const read = async (retry = false) => {
      const retained = stateRef.current;
      if (!active || retained.status !== 'ready' || retained.detail.id !== agentId) return;
      const readAuthority = authority.current;
      if (!readAuthority.ready || readAuthority.signal?.aborted) {
        if (retry) pendingRetry = true;
        else queued = true;
        return;
      }
      const request = readAuthority.startRead(viewerId, (signal) =>
        reopenAgent(client, retained, signal, lineage),
      );
      inFlight = request;
      queued = false;
      pendingRetry = false;
      try {
        const next = await request.result;
        if (!active) return;
        readAuthority.signal?.throwIfAborted();
        setState((current) => {
          if (
            readAuthority.signal?.aborted ||
            current.status !== 'ready' ||
            current.detail.id !== next.detail.id ||
            current.workspace.id !== next.workspace.id ||
            current.detail.workspace.id !== next.detail.workspace.id ||
            current.detail.sandbox.id !== next.detail.sandbox.id ||
            current.v2 !== retained.v2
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
      } catch (error: unknown) {
        if (!active) return;
        if (isTransientReadCancellation(error, readAuthority.signal)) {
          if (readAuthority.signal?.aborted) {
            if (retry) pendingRetry = true;
            else queued = true;
          }
          return;
        }
        queued = false;
        if (onIdentityChange(error)) return;
        if (transientReadFailure(error)) {
          if (error instanceof WorkspaceReadUnavailable) {
            setState((current) => {
              if (
                readAuthority.signal?.aborted ||
                current.status !== 'ready' ||
                current.detail.id !== agentId ||
                current.workspace.id !== retained.workspace.id ||
                current.v2 !== retained.v2 ||
                current.workspaceUnavailable
              )
                return current;
              metadataVersion.current += 1;
              return { ...current, workspaceUnavailable: true };
            });
          }
          const delay = rateLimitDelay(error, 5000);
          // Keep the server floor even after the single automatic retry is exhausted.
          retryAt = Date.now() + delay;
          console.warn('[agent.detail] Metadata refresh unavailable.', {
            retryScheduled: !retry,
            cooldownMs: delay,
          });
          if (!retry)
            retryTimer = setTimeout(() => {
              retryTimer = undefined;
              void read(true);
            }, delay);
        } else {
          console.warn('[agent.detail] Metadata access changed; revalidating the Agent view.');
          reload();
        }
      } finally {
        inFlight = undefined;
        if (active) resume.current?.();
      }
    };
    resume.current = () => {
      if (
        !active ||
        inFlight ||
        retryTimer !== undefined ||
        !authority.current.ready ||
        authority.current.signal?.aborted
      )
        return;
      if (pendingRetry) void read(true);
      else if (queued && Date.now() >= retryAt) void read();
    };
    trigger.current = () => {
      // Triggers during a backoff share its single retry rather than bypassing it.
      if (retryTimer !== undefined || Date.now() < retryAt) return;
      if (inFlight) queued = true;
      else void read(pendingRetry);
    };
    return () => {
      active = false;
      trigger.current = undefined;
      resume.current = undefined;
      inFlight?.cancel();
      clearTimeout(retryTimer);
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
  ]);
  const refreshDetail = useCallback(() => trigger.current?.(), []);
  return { refreshDetail, metadataVersion };
}

/** Explicit Retry keeps the established full-load and cooldown behavior. */
export function useAgentReload(
  client: CmaWebClient,
  agentId: string | undefined,
  stateRef: RefObject<AgentResourceState>,
  setState: Dispatch<SetStateAction<AgentResourceState>>,
  setRevision: Dispatch<SetStateAction<number>>,
  setActionError: Dispatch<SetStateAction<string | undefined>>,
  setStreamError: Dispatch<SetStateAction<string | undefined>>,
) {
  return useCallback(() => {
    if (agentReadRetryAt(stateRef.current) > Date.now()) return;
    // A deliberate recheck needs a fresh history read even if navigation warmed this Agent.
    if (agentId !== undefined) discardOpeningReads(client, agentId);
    setActionError(undefined);
    setStreamError(undefined);
    setState(agentId === undefined ? { status: 'idle' } : { status: 'loading' });
    setRevision((value) => value + 1);
  }, [client, agentId, setState, stateRef, setRevision, setActionError, setStreamError]);
}
