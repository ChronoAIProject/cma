import { QueryClient } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { vi } from 'vitest';
import { useAuthorizedQuery } from '../data/useAuthorizedQuery';
import type { useAuthorizedRead } from '../resources/useAuthorizedRead';

const readers = new WeakMap<object, number>();
let nextReader = 0;

const useAuthorizedReadAdapter: typeof useAuthorizedRead = (read, retainStale, retryPolicy) => {
  const [client] = useState(() => new QueryClient());
  const scope = useId();
  if (read && !readers.has(read)) readers.set(read, ++nextReader);
  return useAuthorizedQuery(
    {
      identity: { userId: 'fixture', authEpoch: 0 },
      key: [scope, (read && readers.get(read)) ?? null],
      read,
      retainStale,
      retryWhen: retryPolicy?.applies,
    },
    client,
  );
};

vi.mock('../resources/useAuthorizedRead', () => ({ useAuthorizedRead: useAuthorizedReadAdapter }));
