import { serverDelay, TransportError } from '@cma/client';
import { notifyManager, onlineManager, type QueryClient } from '@tanstack/react-query';
import { useCallback, useMemo, useState, useSyncExternalStore } from 'react';
import { retryFloor } from '../authorizedRetry';
import type { ReadAccount } from './account';
import type { OpenRead } from './refusals';
import { waitKey } from './request';

/** The latest attempt failed for a reason that says nothing about access. */
export interface Problem {
  readonly error: Error;
  /** When the next request is allowed, if the server said so. */
  readonly retryAt?: number;
}

const offline = new TransportError('The browser has no connection.');

/** What the cache knows about a read, also if only another page has opened it. */
function useQueryState(cache: QueryClient, queryHash: string) {
  const subscribe = useCallback(
    (notify: () => void) => cache.getQueryCache().subscribe(notifyManager.batchCalls(notify)),
    [cache],
  );
  return useSyncExternalStore(subscribe, () => cache.getQueryCache().get(queryHash)?.state);
}

/** The wait that the server demands at this moment, if any. */
const currentWait = (cache: QueryClient, read: OpenRead) =>
  [waitKey(read), read.endpoint]
    .map((key) => retryFloor(cache, key))
    .find((wait) => wait && wait.retryAt > Date.now());

/** Why the latest attempt brought no answer. Missing while the attempts can still succeed. */
export function useProblem({ cache }: ReadAccount, read: OpenRead) {
  const { queryHash } = read;
  const { error: final = null, fetchStatus, status } = useQueryState(cache, queryHash) ?? {};
  const running = fetchStatus === 'fetching' || fetchStatus === 'paused';
  // Another input can cause the wait. That concerns this read only once it asks too.
  const wait = running || final ? currentWait(cache, read) : undefined;
  const unsent = fetchStatus === 'paused' && !onlineManager.isOnline() ? offline : undefined;
  const latest = final ?? wait?.stated ?? unsent;

  // While there is no value, TanStack Query forgets the failure as soon as it tries again.
  const [failure, setFailure] = useState<{ readonly queryHash: string; readonly error: Error }>();
  const known = failure?.queryHash === queryHash ? failure.error : undefined;
  if (latest && latest !== known) setFailure({ queryHash, error: latest });
  else if (!latest && known && status === 'success') setFailure(undefined);

  const error = latest ?? known;
  const retryAt = serverDelay(error) === undefined ? undefined : wait?.retryAt;
  const problem = useMemo((): Problem | undefined => error && { error, retryAt }, [error, retryAt]);
  // Final means that no attempt is left that could still bring an answer.
  return { problem, isFinal: final !== null };
}
