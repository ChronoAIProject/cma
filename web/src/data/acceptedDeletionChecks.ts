import { useLayoutEffect, useMemo, useRef } from 'react';
import { ApiError, createRequestCancellation } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { useSessionReadSignal } from '../auth/context';
import type { DeletionRequest } from '../deletion';
import { deletionWasSettled } from '../useDeletionNoticeReconciliation';
import { subscribeToPageFocus } from './pageFocus';

const retryDelays = [2000, 3000, 5000, 8000, 10_000];

export function useAcceptedDeletionChecks(
  client: CmaWebClient,
  viewerId: string,
  authEpoch: number | undefined,
  authorized: boolean,
  requests: readonly DeletionRequest[],
) {
  const session = useSessionReadSignal();
  const scope = useMemo(
    () => ({ client, viewerId, authEpoch, authorized, session }),
    [client, viewerId, authEpoch, authorized, session],
  );
  const denied = useRef<typeof scope>(undefined);
  useLayoutEffect(() => {
    if (!scope.authorized || scope.authEpoch === undefined || scope.session?.aborted) return;
    const accepted = requests.filter((request) => request.accepted);
    if (accepted.length === 0 || denied.current === scope) return;

    let timer: ReturnType<typeof setTimeout> | undefined;
    let reading: AbortController | undefined;
    let delay = 0;
    let hidden = document.hidden;
    const unsettled = (request: DeletionRequest) => !deletionWasSettled(scope.client, request);
    const canCheck = () => !document.hidden && !scope.session?.aborted && denied.current !== scope;
    const cancel = () => {
      clearTimeout(timer);
      reading?.abort();
      reading = undefined;
    };
    const schedule = (wait: number) => {
      clearTimeout(timer);
      if (canCheck() && accepted.some(unsettled)) timer = setTimeout(() => void check(), wait);
    };
    async function check() {
      if (!canCheck() || reading) return;
      const controller = createRequestCancellation();
      reading = controller;
      const options = { signal: controller.signal };
      try {
        for (const request of accepted) {
          if (controller.signal.aborted || !canCheck()) break;
          if (!unsettled(request)) continue;
          const action = request.action;
          try {
            // The observed client alone reconciles a verified terminal detail.
            if (action.kind === 'delete_sandbox')
              await scope.client.readSandbox(action.sandboxId, options);
            else if (action.kind === 'remove_workspace')
              await scope.client.readWorkspace(action.workspaceId, options);
            else await scope.client.readAgent(action.agentId, options);
          } catch (error) {
            if (controller.signal.aborted) break;
            if (error instanceof ApiError && (error.status === 401 || error.status === 403)) {
              denied.current = scope;
              break;
            }
            // Missing or temporarily unavailable details leave the receipt pending.
            if (!(error instanceof ApiError && error.status === 404))
              console.debug('Accepted deletion status could not be refreshed.');
          }
        }
      } finally {
        if (reading === controller) {
          reading = undefined;
          schedule(retryDelays[Math.min(++delay, retryDelays.length - 1)]!);
        }
      }
    }
    const unsubscribe = subscribeToPageFocus(() => {
      if (hidden === document.hidden) return;
      hidden = document.hidden;
      if (hidden) cancel();
      else if (!reading) schedule(0);
    });
    scope.session?.addEventListener('abort', cancel, { once: true });
    schedule(retryDelays[0]!);
    return () => {
      cancel();
      unsubscribe();
      scope.session?.removeEventListener('abort', cancel);
    };
  }, [requests, scope]);
}
