import { QueryClientContext, QueryClientProvider, type QueryClient } from '@tanstack/react-query';
import { useContext, useLayoutEffect, useState, type ReactNode } from 'react';
import { clearAuthorizedRetries } from './authorizedRetry';
import { openCommands } from './command/openCommands';
import { createQueryClient } from './queryClient';
import { queryReadRuntime, registerReadAuthority, type ReadRuntime } from './readRuntime';
import {
  QueryAuthorityEpoch,
  QueryIdentity,
  QueryIdentityReady,
  useQueryIdentity,
  useQuerySession,
} from './queryIdentity';

function leaveAccount(client: QueryClient) {
  clearAuthorizedRetries(client);
  openCommands(client).changeAccount();
}

export function QueryIdentityProvider({
  epoch,
  children,
}: {
  readonly epoch: number;
  readonly children: ReactNode;
}) {
  const inherited = useContext(QueryClientContext);
  const [fallback] = useState(() => (inherited ? undefined : createQueryClient()));
  const client = inherited ?? fallback!;
  const session = useQuerySession();
  const authority = useQueryIdentity(client, epoch, session.signal, session.ready, leaveAccount);

  useLayoutEffect(() => openCommands(client).admit(authority.canRead), [client, authority]);
  useLayoutEffect(
    () =>
      registerReadAuthority(queryReadRuntime(client), {
        viewer: session.subject,
        epoch,
        signal: session.signal,
        canRead: authority.canRead,
      }),
    [client, epoch, session.subject, session.signal, authority],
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

/** Mount the shared query client above the existing authentication provider. */
export function ReadRuntimeProvider({
  runtime,
  children,
}: {
  readonly runtime: ReadRuntime;
  readonly children: ReactNode;
}) {
  return <QueryClientProvider client={runtime.queryClient}>{children}</QueryClientProvider>;
}
