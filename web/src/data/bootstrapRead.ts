import { useCallback, useId, useRef, useState } from 'react';
import { createQueryClient } from './queryClient';

/** Public and session-bootstrap requests may run before identity verification is complete. */
export function useBootstrapRead() {
  // Public reads have no viewer and session bootstrap establishes the viewer.
  // Their private cache survives authority resets without publishing read results.
  const [client] = useState(createQueryClient);
  const observer = useId();
  const serial = useRef(0);
  return useCallback(
    <Value>(read: (signal: AbortSignal) => Promise<Value>) => {
      const queryKey = ['bootstrap-read', observer, ++serial.current];
      let cancelled = false;
      let response: { value: Value } | undefined;
      const forget = () => client.removeQueries({ queryKey, exact: true });
      const result = client
        .fetchQuery({
          queryKey,
          queryFn: async ({ signal }) => {
            const value = await read(signal);
            signal.throwIfAborted();
            response = { value };
            return true;
          },
          retry: false,
          gcTime: Infinity,
          networkMode: 'always',
        })
        .then(() => {
          if (cancelled || !response) throw new DOMException('Read cancelled.', 'AbortError');
          return response.value;
        })
        .finally(forget);
      return {
        result,
        get cancelled() {
          return cancelled;
        },
        cancel() {
          cancelled = true;
          forget();
        },
      };
    },
    [client, observer],
  );
}
