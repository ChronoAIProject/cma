import { useId } from 'react';
import type { AuthorizedValue } from '../data/authorizedTypes';
import { resourceScopeId } from '../data/resourceQuery';
import { useAuthorizedQuery } from '../data/useAuthorizedQuery';

export function useAuthorizedQueryScenario<Value>(
  read: ((signal: AbortSignal) => Promise<AuthorizedValue<Value>>) | undefined,
) {
  const scenario = useId();
  return useAuthorizedQuery({
    identity: { userId: 'fixture', authEpoch: 0 },
    key: [scenario, resourceScopeId(read)],
    read,
  });
}
