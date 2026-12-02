import { skipToken, useQuery } from '@tanstack/react-query';
import type { TriggerPublisherClient } from '../trigger-publisher/client';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from './resourceQuery';

export function usePublisherRead<Value>(
  client: TriggerPublisherClient,
  key: readonly (string | number | null)[],
  read: ((signal: AbortSignal) => Promise<Value>) | undefined,
) {
  const queryClient = useResourceQueryClient();
  const { enabled, epoch, session, subject } = useResourceAuthority();
  // The caller's key supplies all read inputs and the session scopes cancellation.
  const query = useQuery(
    {
      queryKey: [
        subject ?? null,
        'publisher',
        epoch,
        resourceScopeId(client),
        resourceScopeId(session),
        ...key,
      ],
      queryFn:
        enabled && read
          ? async ({ signal }) => {
              const request = session ? AbortSignal.any([signal, session]) : signal;
              request.throwIfAborted();
              const result = await read(request);
              request.throwIfAborted();
              return result;
            }
          : skipToken,
      retry: false,
      gcTime: 0,
      staleTime: Infinity,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      networkMode: 'always',
    },
    queryClient,
  );
  const visible = enabled && read !== undefined;
  return { data: visible ? query.data : undefined, failed: visible && query.isError };
}
