import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useId, useLayoutEffect, useMemo } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useQuerySession } from '../queryIdentity';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';

export function useAgentModels(
  client: Pick<CmaWebClient, 'readAgentModels'>,
  agentId: string,
  viewer: string | undefined,
  active: boolean,
  applying: boolean,
) {
  const queryClient = useQueryClient(useResourceQueryClient());
  const observer = useId();
  const { ready, subject, epoch, signal: sessionSignal } = useQuerySession();
  const authorized = ready && (!viewer || !subject || viewer === subject);
  const owner = subject ?? viewer ?? observer;
  const source = resourceScopeId(client);
  const lifetime = resourceScopeId(sessionSignal);
  const queryKey = useMemo(
    () => [owner, epoch, 'agent-models', agentId, source, lifetime, observer, applying] as const,
    [owner, epoch, agentId, source, lifetime, observer, applying],
  );
  const enabled = authorized && active;
  const read = client.readAgentModels;
  const queryFn = useCallback(
    async ({ signal }: { signal: AbortSignal }) => {
      if (!read) throw new Error('The model catalog is unavailable from this connection.');
      const result = await read(agentId, {
        signal: sessionSignal ? AbortSignal.any([signal, sessionSignal]) : signal,
      });
      signal.throwIfAborted();
      sessionSignal?.throwIfAborted();
      return result;
    },
    [agentId, read, sessionSignal],
  );
  const { data, error, isFetching, isPending, refetch } = useQuery(
    {
      queryKey,
      enabled,
      queryFn,
      placeholderData: (previous, previousQuery) => {
        // A busy transition changes the observation key, but its confirmed
        // labels still belong to this same authorized model catalogue.
        const previousKey = previousQuery?.queryKey;
        return previousKey?.length === queryKey.length &&
          queryKey.slice(0, -1).every((part, index) => previousKey[index] === part)
          ? previous
          : undefined;
      },
      gcTime: 0,
      retry: false,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    },
    queryClient,
  );

  // Close the active read while keeping the last confirmed model labels.
  useLayoutEffect(() => {
    if (!enabled) void queryClient.cancelQueries({ queryKey, exact: true });
  }, [enabled, queryClient, queryKey]);

  return {
    models: authorized && !error ? (data ?? []) : [],
    loading: !authorized || isPending || isFetching,
    error: authorized ? error?.message : undefined,
    retry: () => {
      if (enabled) void refetch({ cancelRefetch: false });
    },
  };
}
