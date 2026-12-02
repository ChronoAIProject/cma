import { QueryClient, QueryClientProvider, useQueryClient } from '@tanstack/react-query';
import { useCallback, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { useAuthorizedQuery, type AuthorizedIdentity } from '../src/data/useAuthorizedQuery';

function Resource({ identity }: { identity: AuthorizedIdentity }) {
  const read = useCallback(
    async (signal: AbortSignal) => {
      const response = await fetch('/fixture-authorized-read?user=' + identity.userId, { signal });
      if (!response.ok) throw new Error('Fixture read failed');
      const value: unknown = await response.json();
      if (
        !value ||
        typeof value !== 'object' ||
        !('value' in value) ||
        typeof value.value !== 'string' ||
        !('revalidateAt' in value) ||
        typeof value.revalidateAt !== 'string'
      )
        throw new Error('Invalid fixture payload');
      return { value: value.value, revalidateAt: value.revalidateAt };
    },
    [identity.userId],
  );
  const { state } = useAuthorizedQuery({ identity, key: ['resource'], read });
  return (
    <output role="status">
      {state.status === 'ready'
        ? state.value
        : state.status === 'error'
          ? state.message
          : 'Loading'}
    </output>
  );
}

function Fixture() {
  const client = useQueryClient();
  const [identity, setIdentity] = useState<AuthorizedIdentity | undefined>({
    userId: 'fixture-a',
    authEpoch: 0,
  });
  const [mounted, setMounted] = useState(true);
  const [, rerender] = useState(0);

  async function transition(userId?: string) {
    setIdentity(undefined);
    await client.cancelQueries();
    client.clear();
    if (userId) setIdentity({ userId, authEpoch: (identity?.authEpoch ?? 0) + 1 });
  }

  return (
    <>
      <button onClick={() => setMounted((current) => !current)}>Toggle resource</button>
      <button onClick={() => rerender((tick) => tick + 1)}>Render again</button>
      <button onClick={() => void transition('fixture-b')}>Switch account</button>
      <button onClick={() => void transition()}>Sign out</button>
      {identity && mounted && <Resource identity={identity} />}
    </>
  );
}

const root = document.getElementById('root');
if (!root) throw new Error('Fixture root is missing');
createRoot(root).render(
  <QueryClientProvider client={new QueryClient()}>
    <Fixture />
  </QueryClientProvider>,
);
