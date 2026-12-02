import { QueryClientProvider } from '@tanstack/react-query';
import { useEffect, useState, type ReactNode } from 'react';
import { clearAuthorizedRetries } from './authorizedRetry';
import { createQueryClient } from './queryClient';
import { QueryAuthorityEpoch, QueryIdentityReady, useQuerySession } from './queryIdentity';

export function QueryIdentityProvider({
  epoch,
  children,
}: {
  readonly epoch: number;
  readonly children: ReactNode;
}) {
  const [client] = useState(createQueryClient);
  const [clearedEpoch, setClearedEpoch] = useState(epoch);
  const session = useQuerySession();
  useEffect(() => {
    if (clearedEpoch === epoch) return;
    let current = true;
    // A superseded cleanup must never clear the active generation's cache.
    void client.cancelQueries().then(() => {
      if (!current) return;
      client.clear();
      clearAuthorizedRetries(client);
      setClearedEpoch(epoch);
    });
    return () => {
      current = false;
    };
  }, [client, clearedEpoch, epoch]);

  return (
    <QueryClientProvider client={client}>
      <QueryIdentityReady value={session.ready && clearedEpoch === epoch}>
        <QueryAuthorityEpoch value={epoch}>{children}</QueryAuthorityEpoch>
      </QueryIdentityReady>
    </QueryClientProvider>
  );
}
