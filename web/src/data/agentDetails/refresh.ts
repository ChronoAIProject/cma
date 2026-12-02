import { useCallback } from 'react';
import { createRequestCancellation } from '../../api-client/cancellation';
import type { AgentResourceState } from '../../agent/controllerTypes';
import type { AgentLoadLineage } from '../../agent/loadAgent';
import { reopenAgent } from '../../agent/reopenAgent';
import type { CmaWebClient } from '../../api/client';
import { useTransientRead } from '../transientRead';

export function useAgentDetailRefreshRead() {
  const start = useTransientRead();
  return useCallback(
    (
      client: CmaWebClient,
      retained: Extract<AgentResourceState, { status: 'ready' }>,
      viewerId: string | undefined,
      lineage?: AgentLoadLineage,
    ) =>
      start(viewerId, async (signal) => {
        const projections = createRequestCancellation();
        try {
          return await reopenAgent(
            client,
            retained,
            AbortSignal.any([signal, projections.signal]),
            lineage,
          );
        } catch (error) {
          // A failing projection may leave its sibling request in flight.
          projections.abort();
          throw error;
        }
      }),
    [start],
  );
}
