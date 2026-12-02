import { createContext, useEffect, useState } from 'react';
import type { QueryClient } from '@tanstack/react-query';

export const QueryAuthorityEpoch = createContext(0);
export const QueryIdentityReady = createContext(true);

export function useQueryIdentityReady(client: QueryClient, epoch: number) {
  const [clearedEpoch, setClearedEpoch] = useState(epoch);
  useEffect(() => {
    if (clearedEpoch === epoch) return;
    let current = true;
    // Keep protected readers unmounted until old requests are cancelled and their cache is gone.
    void client.cancelQueries().then(() => {
      if (!current) return;
      client.clear();
      setClearedEpoch(epoch);
    });
    return () => {
      current = false;
    };
  }, [client, clearedEpoch, epoch]);
  return clearedEpoch === epoch;
}
