import { QueryClientProvider } from '@tanstack/react-query';
import { useState, type ReactNode } from 'react';
import { clearAuthorizedRetries } from './authorizedRetry';
import { createQueryClient } from './queryClient';
import {
  QueryAuthorityEpoch,
  QueryIdentity,
  QueryIdentityReady,
  useQueryIdentity,
  useQuerySession,
} from './queryIdentity';

export function QueryIdentityProvider({
  epoch,
  children,
}: {
  readonly epoch: number;
  readonly children: ReactNode;
}) {
  const [client] = useState(createQueryClient);
  const session = useQuerySession();
  const authority = useQueryIdentity(
    client,
    epoch,
    session.signal,
    session.ready,
    clearAuthorizedRetries,
  );

  return (
    <QueryClientProvider client={client}>
      <QueryIdentityReady value={authority.ready}>
        <QueryAuthorityEpoch value={epoch}>
          <QueryIdentity value={authority}>{children}</QueryIdentity>
        </QueryAuthorityEpoch>
      </QueryIdentityReady>
    </QueryClientProvider>
  );
}
