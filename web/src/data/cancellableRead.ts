import { isCancelledError, type QueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { createQueryClient } from './queryClient';

let nextRead = 0;

/** These reads are scoped by the caller, including reads before sign-in. */
export function useIsolatedReadClient() {
  const [client] = useState(createQueryClient);
  return client;
}

export function startCancellableRead<Value>(
  client: QueryClient,
  read: (signal: AbortSignal) => Promise<Value>,
) {
  const queryKey = ['cancellable-read', ++nextRead];
  let cancelled = false;
  const result = client
    .fetchQuery({
      queryKey,
      queryFn: ({ signal }) => read(signal),
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    })
    .catch((error: unknown) => {
      if (isCancelledError(error)) throw new DOMException('Read cancelled.', 'AbortError');
      throw error;
    })
    .finally(() => client.removeQueries({ queryKey, exact: true }));

  return {
    result,
    get cancelled() {
      return cancelled;
    },
    cancel() {
      cancelled = true;
      void client.cancelQueries({ queryKey, exact: true });
    },
  };
}
