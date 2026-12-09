import { resolveConfig, withOperationDeadline } from '@cma/client';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useId, useMemo, useRef } from 'react';
import type { CmaWebClient } from '../../api/client';
import type { RetiredAgentIdentity } from '../../agent/retiredPresentation';
import { authorityQueryKey } from '../authorityQueryKey';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';

const deadline = resolveConfig({ requestTimeoutMs: 120_000 });

export function useOriginalRequestRead(client: CmaWebClient, identity: RetiredAgentIdentity) {
  const { agentId, viewerId, authEpoch } = identity;
  const { ready: verified, subject, epoch, signal } = useQuerySession();
  const queryClient = useQueryClient(useResourceQueryClient());
  const observer = useId();
  const sequence = useRef(0);
  const ready = verified && (subject === undefined || subject === viewerId);
  const source = client.readAgentOriginalRequest;
  const prefix = useMemo(
    () =>
      authorityQueryKey(
        viewerId,
        epoch,
        signal,
        client,
        'original-agent-request',
        observer,
        authEpoch,
        agentId,
      ),
    [observer, client, viewerId, authEpoch, epoch, agentId, signal],
  );
  const cancel = useCallback(() => {
    void queryClient.cancelQueries({ queryKey: prefix });
  }, [queryClient, prefix]);
  const read = useCallback(async () => {
    if (!ready || !source) throw new DOMException('Agent read authority changed.', 'AbortError');
    const queryKey = [...prefix, ++sequence.current] as const;
    let response: Awaited<ReturnType<typeof source>> | undefined;
    try {
      // The prefix includes the client, Agent, and session signal identity.
      // eslint-disable-next-line @tanstack/query/exhaustive-deps
      await queryClient.fetchQuery({
        queryKey,
        queryFn: async ({ signal: querySignal }) => {
          const requestSignal = signal ? AbortSignal.any([querySignal, signal]) : querySignal;
          response = await withOperationDeadline(deadline, { signal: requestSignal }, (active) =>
            source.call(client, agentId, { signal: active }),
          );
          // The original text is disclosed only to the initiating view.
          return true;
        },
        gcTime: 0,
        networkMode: 'always',
        retry: false,
      });
      signal?.throwIfAborted();
      if (!response) throw new Error('Agent read completed without a response.');
      return response;
    } finally {
      queryClient.removeQueries({ queryKey, exact: true });
    }
  }, [ready, source, prefix, queryClient, signal, agentId, client]);
  return { ready, read: source ? read : undefined, cancel };
}
