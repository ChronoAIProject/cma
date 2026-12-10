import { useLayoutEffect, useMemo, useRef } from 'react';
import { ApiError, createRequestCancellation } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import type { DeletionRequest } from '../deletion';
import { restoreDeletions, sameDeletionRequest } from '../deletionRecovery';
import { acceptedDeletionForTarget, targetId } from '../useDeletionNoticeReconciliation';
import { waitForRetryDeadline, waitForRetryFocus } from './authorizedRetry';
import { subscribeToPageFocus } from './pageFocus';
import { isTransientReadCancellation, useTransientRead } from './transientRead';

export function useAcceptedDeletionChecks(
  client: CmaWebClient,
  viewerId: string,
  verifiedEpoch: number | undefined,
  requests: readonly DeletionRequest[],
) {
  const read = useTransientRead();
  const authority = useMemo(
    () => ({ client, viewerId, verifiedEpoch, read }),
    [client, viewerId, verifiedEpoch, read],
  );
  const denied = useRef<typeof authority>(undefined);
  const newest = requests.filter(({ accepted }) => accepted).at(-1)?.key;
  useLayoutEffect(() => {
    if (!newest || authority.verifiedEpoch === undefined || denied.current === authority) return;
    const { client, viewerId } = authority;
    const current = (receipt: DeletionRequest) => {
      const { action } = receipt;
      const accepted = acceptedDeletionForTarget(
        restoreDeletions(viewerId),
        action.kind,
        targetId(action),
      );
      return accepted && sameDeletionRequest(accepted, receipt);
    };
    const operation = authority.read(viewerId, async (signal) => {
      const receipts = restoreDeletions(viewerId).filter(
        (request) => request.accepted && current(request),
      );
      let floor = 0;
      let budget = 60_000;
      for (const delay of [2000, 3000, 5000, 8000, 10_000]) {
        if (!receipts.some((request) => current(request))) break;
        while (document.hidden) await waitForRetryFocus(signal);
        const wait = Math.max(delay, floor - Date.now());
        if (wait > budget) break;
        budget -= wait;
        await waitForRetryDeadline(wait, signal);
        while (document.hidden) await waitForRetryFocus(signal);
        const foreground = createRequestCancellation();
        const unsubscribe = subscribeToPageFocus(() => {
          if (document.hidden) foreground.abort();
        });
        const options = { signal: AbortSignal.any([signal, foreground.signal]) };
        try {
          for (const receipt of receipts) {
            if (options.signal.aborted || document.hidden) break;
            if (!current(receipt)) continue;
            const action = receipt.action;
            try {
              if (action.kind === 'delete_sandbox')
                await client.readSandbox(action.sandboxId, options);
              else if (action.kind === 'remove_workspace')
                await client.readWorkspace(action.workspaceId, options);
              else await client.readAgent(action.agentId, options);
            } catch (error) {
              if (options.signal.aborted) break;
              if (error instanceof ApiError && [401, 403].includes(error.status)) {
                denied.current = authority;
                return;
              }
              if (error instanceof ApiError && error.retryAfterMs) {
                floor = Date.now() + error.retryAfterMs;
                break;
              }
            }
          }
        } finally {
          unsubscribe();
        }
      }
    });
    void operation.result.catch((error: unknown) => {
      if (
        !isTransientReadCancellation(error) &&
        !(error instanceof DOMException && error.name === 'AbortError')
      )
        console.debug('Accepted deletion checks stopped.');
    });
    return operation.cancel;
  }, [authority, newest]);
}
