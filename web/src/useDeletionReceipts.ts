import { useState } from 'react';
import type { CmaWebClient } from './api/client';
import type { DeleteAction, DeletionRequest } from './deletion';
import { restoreDeletions, sameDeletionRequest } from './deletionRecovery';
import {
  reconcileDeletionRequests,
  type DeletionSettlements,
} from './useDeletionNoticeReconciliation';

export function useDeletionReceipts(
  client: CmaWebClient,
  viewerId: string,
  enabled: boolean,
  settlements: DeletionSettlements | undefined,
) {
  const [deletionRequests, setDeletionRequests] = useState(() => restoreDeletions(viewerId));
  const settled =
    settlements?.client === client && settlements.viewerId === viewerId ? settlements.requests : [];
  const [stoppedDeletions, setStoppedDeletions] = useState<readonly DeletionRequest[]>([]);
  const [deletionScope, setDeletionScope] = useState({ client, viewerId, enabled, settlements });
  const sameAuthority =
    deletionScope.client === client &&
    deletionScope.viewerId === viewerId &&
    deletionScope.enabled === enabled;
  if (!sameAuthority || deletionScope.settlements !== settlements) {
    setDeletionScope({ client, viewerId, enabled, settlements });
    if (!sameAuthority) setStoppedDeletions([]);
    setDeletionRequests((current) =>
      reconcileDeletionRequests(
        deletionScope.viewerId === viewerId ? current : [],
        restoreDeletions(viewerId),
        settled,
      ),
    );
  }
  const isStopped = (request: DeletionRequest) =>
    stoppedDeletions.some((item) => sameDeletionRequest(item, request));
  const refreshDeletions = () => {
    setDeletionRequests((current) =>
      reconcileDeletionRequests(current, restoreDeletions(viewerId), settled),
    );
  };
  const changeReceipt = (key: string, request: DeletionRequest | undefined, stopped?: boolean) => {
    if (request && stopped !== undefined) {
      setStoppedDeletions((current) => {
        const rest = current.filter((item) => !sameDeletionRequest(item, request));
        if (stopped === rest.length < current.length) return current;
        return stopped ? [...rest, request] : rest;
      });
      return;
    }
    setDeletionRequests((current) => [
      ...current.filter((item) => item.key !== key),
      ...(request ? [request] : []),
    ]);
  };
  const findReceipt = (action: DeleteAction) => {
    const matches = (request: DeletionRequest) =>
      JSON.stringify(request.action) === JSON.stringify(action);
    return restoreDeletions(viewerId).find(matches) ?? deletionRequests.find(matches);
  };
  return { deletionRequests, isStopped, refreshDeletions, changeReceipt, findReceipt };
}
