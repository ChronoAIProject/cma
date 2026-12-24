import type { QueryClient } from '@tanstack/react-query';
import { useEffect } from 'react';
import type { ReadAccount } from './account';
import { useWithin, type Moment } from './clock';
import type { FreshFor } from './spec';

/** What no page shows any more is not confirmed any more. */
export function closed(cache: QueryClient, queryHash: string) {
  // Another page can open the read in the same update that closes this one.
  queueMicrotask(() => {
    const query = cache.getQueryCache().get(queryHash);
    if (query?.getObserversCount() === 0) query.invalidate();
  });
}

/** Whether the time that has passed still allows to act on an answer. */
export function useIsRecent(
  { cache }: ReadAccount,
  queryHash: string,
  freshFor: FreshFor,
  answered: Moment | undefined,
): boolean {
  const whileOpen = freshFor === 'while open';
  useEffect(() => {
    if (whileOpen) return () => closed(cache, queryHash);
  }, [cache, queryHash, whileOpen]);
  return useWithin(answered, whileOpen ? Infinity : freshFor);
}
