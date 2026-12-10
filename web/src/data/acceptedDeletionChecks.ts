import { useLayoutEffect, useRef } from 'react';
import { ApiError, createRequestCancellation } from '@cma/client';
import type { CmaWebClient, ReadOptions } from '../api/client';
import { useSessionReadSignal } from '../auth/context';
import type { DeletionRequest } from '../deletion';
import { deletionTargetKey, restoreDeletions, sameDeletionRequest } from '../deletionRecovery';
import { subscribeToPageFocus } from './pageFocus';

const retryDelays = [2000, 3000, 5000, 8000, 10_000, 10_000, 10_000];
const maxTargets = 8;
const retryWindowMs = 60_000;

export interface DeletionCheckOptions extends ReadOptions {
  readonly deletionCheck: {
    readonly client: CmaWebClient;
    readonly viewerId: string;
    readonly authEpoch: number;
    readonly request: DeletionRequest;
    readonly canStart: () => boolean;
  };
}

function startDeletionChecks(
  client: CmaWebClient,
  viewerId: string,
  authEpoch: number,
  lifetime: AbortController,
) {
  let requests: readonly DeletionRequest[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  let reading: { controller: AbortController; request: DeletionRequest } | undefined;
  let unsubscribe: (() => void) | undefined;
  let retryAfter = 0;
  const retries = new Map<string, { attempts: number; next: number; deadline: number }>();

  const cancel = () => {
    clearTimeout(timer);
    reading?.controller.abort();
    reading = undefined;
  };
  const stop = () => {
    cancel();
    unsubscribe?.();
    unsubscribe = undefined;
  };
  const targets = () => {
    const stored = new Map<string, DeletionRequest | undefined>();
    for (const request of restoreDeletions(viewerId)) {
      const key = deletionTargetKey(request.action);
      stored.set(key, !stored.has(key) && request.accepted ? request : undefined);
    }
    const eligible = [];
    for (const item of requests) {
      if (!item.accepted) continue;
      const key = deletionTargetKey(item.action);
      const request = stored.get(key);
      if (!request || !sameDeletionRequest(item, request)) continue;
      eligible.push({ key, request });
      stored.delete(key);
      if (eligible.length === maxTargets) break;
    }
    return eligible;
  };
  const canStart = () => !document.hidden && !lifetime.signal.aborted;

  function schedule() {
    clearTimeout(timer);
    if (lifetime.signal.aborted) return;
    const eligible = targets();
    if (reading) {
      const { request } = reading;
      if (eligible.some((item) => sameDeletionRequest(item.request, request))) return;
      cancel();
    }

    const now = Date.now();
    let next: { request: DeletionRequest; at: number } | undefined;
    for (const { key, request } of eligible) {
      let retry = retries.get(key);
      if (!retry) {
        retry = { attempts: 0, next: now + retryDelays[0]!, deadline: now + retryWindowMs };
        if (!document.hidden) retries.set(key, retry);
      }
      const at = Math.max(now, retry.next, retryAfter);
      if (retry.attempts < retryDelays.length && at <= retry.deadline && (!next || at < next.at))
        next = { request, at };
    }
    if (!next) {
      stop();
      return;
    }
    if (!unsubscribe) {
      const onVisibility = () => {
        if (document.hidden) cancel();
        schedule();
      };
      const onStorage = () => schedule();
      const releaseFocus = subscribeToPageFocus(onVisibility);
      window.addEventListener('storage', onStorage);
      unsubscribe = () => {
        releaseFocus();
        window.removeEventListener('storage', onStorage);
      };
    }
    if (canStart()) {
      const { request, at } = next;
      timer = setTimeout(() => void check(request), at - now);
    }
  }

  async function check(request: DeletionRequest) {
    if (!canStart() || reading) return;
    const key = deletionTargetKey(request.action);
    const retry = retries.get(key);
    if (
      !retry ||
      retry.deadline < Date.now() ||
      !targets().some((item) => sameDeletionRequest(item.request, request))
    ) {
      schedule();
      return;
    }
    const controller = createRequestCancellation();
    reading = { controller, request };
    const current = () => !controller.signal.aborted && canStart();
    // The observer checks this again after the coalescer's microtask. The
    // additional option also keeps worker reads separate from pending UI reads.
    const options: DeletionCheckOptions = {
      signal: controller.signal,
      deletionCheck: { client, viewerId, authEpoch, request, canStart: current },
    };
    retry.attempts += 1;
    const delay = retryDelays[Math.min(retry.attempts, retryDelays.length - 1)]!;
    retry.next = Date.now() + delay;
    try {
      const action = request.action;
      if (action.kind === 'delete_sandbox') await client.readSandbox(action.sandboxId, options);
      else if (action.kind === 'remove_workspace')
        await client.readWorkspace(action.workspaceId, options);
      else await client.readAgent(action.agentId, options);
    } catch (error) {
      if (controller.signal.aborted || lifetime.signal.aborted) return;
      if (error instanceof ApiError) {
        if (error.status === 401 || error.status === 403) {
          lifetime.abort();
          return;
        }
        if (error.retryAfterMs && Number.isFinite(error.retryAfterMs) && error.retryAfterMs > 0)
          retryAfter = Date.now() + error.retryAfterMs;
        if (error.status === 404) return;
      }
      if (!(error instanceof DOMException && error.name === 'AbortError'))
        console.debug('Accepted deletion status could not be refreshed.');
    } finally {
      if (reading?.controller === controller) {
        reading = undefined;
        retry.next = Date.now() + delay;
        schedule();
      }
    }
  }

  lifetime.signal.addEventListener('abort', stop, { once: true });
  return (next: readonly DeletionRequest[]) => {
    requests = next;
    schedule();
  };
}

export function useAcceptedDeletionChecks(
  client: CmaWebClient,
  viewerId: string,
  authEpoch: number | undefined,
  authorized: boolean,
  requests: readonly DeletionRequest[],
) {
  const session = useSessionReadSignal();
  const update = useRef<ReturnType<typeof startDeletionChecks>>(undefined);
  useLayoutEffect(() => {
    if (authorized !== true || authEpoch === undefined || session?.aborted) return;
    const lifetime = createRequestCancellation();
    const abort = () => lifetime.abort();
    session?.addEventListener('abort', abort, { once: true });
    update.current = startDeletionChecks(client, viewerId, authEpoch, lifetime);
    return () => {
      abort();
      update.current = undefined;
      session?.removeEventListener('abort', abort);
    };
  }, [client, viewerId, authEpoch, authorized, session]);
  useLayoutEffect(() => {
    update.current?.(requests);
  }, [client, viewerId, authEpoch, authorized, session, requests]);
}
