import {
  focusManager,
  isCancelledError,
  useQueryClient,
  type QueryClient,
} from '@tanstack/react-query';
import { useResourceQueryClient } from '../resourceQuery';

let nextRead = 0;

export function useConnectionReadClient() {
  return useQueryClient(useResourceQueryClient());
}

export function invalidatePreparedReadOnVisibility(invalidate: () => void) {
  return focusManager.subscribe(invalidate);
}

/** An explicit readiness check owns its response and can be cancelled independently. */
export function startConnectionRead<Value>(
  client: QueryClient,
  read: (signal: AbortSignal) => Promise<Value>,
) {
  const queryKey = ['connection-check', ++nextRead];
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
      if (isCancelledError(error))
        throw new DOMException('Connection check cancelled.', 'AbortError');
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
