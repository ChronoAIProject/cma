import { useCallback, useId, useRef, useState } from 'react';
import { createQueryClient } from './queryClient';
import { startTransientRead } from './transientRead';

/** Public and session-bootstrap requests may run before identity verification is complete. */
export function useBootstrapRead() {
  // Public reads have no viewer and session bootstrap establishes the viewer.
  // Their private cache survives authority resets without publishing read results.
  const [client] = useState(createQueryClient);
  const observer = useId();
  const serial = useRef(0);
  return useCallback(
    <Value>(read: (signal: AbortSignal) => Promise<Value>) =>
      startTransientRead(client, ['bootstrap-read', observer, ++serial.current], read),
    [client, observer],
  );
}
