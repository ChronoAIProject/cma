import { QueryClientContext } from '@tanstack/react-query';
import { useContext, useLayoutEffect } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { deletionUnavailableStatus, type DeletionRequest } from '../deletion';
import { restoreDeletions, sameDeletionRequest, stopDeletionChecks } from '../deletionRecovery';
import { acceptedDeletionForTarget, targetId } from '../useDeletionNoticeReconciliation';
import { waitForRetryDeadline } from './authorizedRetry';
import { subscribeToPageFocus } from './pageFocus';
import { resourceScopeId } from './sourceIdentity';
import { isTransientReadCancellation, useTransientRead } from './transientRead';

const backoff = [2000, 3000, 5000, 8000, 10_000];
const retryWindow = 60_000;

interface ReceiptRetry {
  readonly attempts: number;
  readonly nextAt: number;
  readonly expiresAt: number;
}

export function useAcceptedDeletionChecks(
  client: CmaWebClient,
  viewerId: string,
  verifiedEpoch: number | undefined,
  requests: readonly DeletionRequest[],
  onUnavailable?: (request: DeletionRequest) => void,
) {
  const queryClient = useContext(QueryClientContext);
  const read = useTransientRead();
  const newest = requests
    .filter(({ accepted, checkUnavailable }) => accepted && !checkUnavailable)
    .at(-1)?.key;
  useLayoutEffect(() => {
    if (!queryClient || !newest || verifiedEpoch === undefined) return;
    const cache = queryClient.getQueryCache();
    // The app's query client survives route changes and clears on a new auth epoch.
    const queryKey = [
      viewerId,
      verifiedEpoch,
      'accepted-deletion-checks',
      resourceScopeId(detailReadSource(client)),
    ];
    const scope = cache.build<number>(queryClient, { queryKey, gcTime: Infinity });
    if (scope.state.data === Infinity) return;

    const current = (receipt: DeletionRequest) => {
      const { action } = receipt;
      const accepted = acceptedDeletionForTarget(
        restoreDeletions(viewerId),
        action.kind,
        targetId(action),
      );
      return accepted && !accepted.checkUnavailable && sameDeletionRequest(accepted, receipt);
    };
    let firstDeadline: number | undefined;
    const check = async (signal: AbortSignal) => {
      const receipts = restoreDeletions(viewerId).filter(current);
      if (!receipts.length) return;
      const firstCheckAt = (firstDeadline ??= Date.now() + backoff[0]!);
      const queue = receipts.map((receipt) => ({
        receipt,
        retry: cache.build<ReceiptRetry>(queryClient, {
          queryKey: [...queryKey, receipt.key],
          gcTime: Infinity,
        }),
      }));
      for (;;) {
        let readAny = false;
        for (const { receipt, retry } of queue) {
          signal.throwIfAborted();
          const previous = retry.state.data;
          const state = previous ?? {
            attempts: 0,
            nextAt: firstCheckAt,
            expiresAt: Infinity,
          };
          if (state.attempts >= backoff.length || !current(receipt)) continue;
          const due = Math.max(state.nextAt, scope.state.data ?? 0);
          if (due > state.expiresAt || due - Date.now() > retryWindow) {
            retry.setData({ ...state, attempts: backoff.length });
            continue;
          }
          if (due > Date.now()) await waitForRetryDeadline(due - Date.now(), signal);
          signal.throwIfAborted();
          if (document.hidden) return;
          if (!current(receipt) || state.expiresAt < Date.now()) continue;
          if ((scope.state.data ?? 0) > Date.now() || retry.state.data !== previous) continue;

          const options = { signal };
          const attempts = state.attempts + 1;
          retry.setData({
            attempts,
            nextAt: Date.now() + (backoff[attempts] ?? 0),
            expiresAt: state.attempts === 0 ? Date.now() + retryWindow : state.expiresAt,
          });
          readAny = true;
          const action = receipt.action;
          try {
            if (action.kind === 'delete_sandbox')
              await client.readSandbox(action.sandboxId, options);
            else if (action.kind === 'remove_workspace')
              await client.readWorkspace(action.workspaceId, options);
            else await client.readAgent(action.agentId, options);
          } catch (error) {
            if (signal.aborted) return;
            const status = deletionUnavailableStatus(error);
            if (status) {
              const stopped = stopDeletionChecks(viewerId, receipt, status);
              if (stopped) onUnavailable?.(stopped);
              continue;
            }
            if (error instanceof ApiError && error.status === 401) {
              scope.setData(Infinity);
              return;
            }
            if (error instanceof ApiError && error.retryAfterMs)
              scope.setData(Date.now() + error.retryAfterMs);
          }
        }
        if (!readAny) return;
      }
    };
    let cancel: (() => void) | undefined;
    const updateVisibility = () => {
      if (document.hidden) {
        cancel?.();
        cancel = undefined;
      } else if (!cancel && scope.state.data !== Infinity) {
        const operation = read(viewerId, check);
        cancel = operation.cancel;
        void operation.result.catch((error: unknown) => {
          if (
            !isTransientReadCancellation(error) &&
            !(error instanceof DOMException && error.name === 'AbortError')
          )
            console.debug('Accepted deletion checks stopped.');
        });
      }
    };
    const unsubscribe = subscribeToPageFocus(updateVisibility);
    updateVisibility();
    return () => {
      unsubscribe();
      cancel?.();
    };
  }, [client, newest, onUnavailable, queryClient, read, verifiedEpoch, viewerId]);
}
