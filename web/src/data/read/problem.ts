import { serverDelay, TransportError } from '@cma/client';
import { onlineManager, type UseBaseQueryResult } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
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

/** Why the latest attempt brought no answer. Missing while the attempts can still succeed. */
export function useProblem(
  { cache }: ReadAccount,
  read: OpenRead,
  query: Pick<UseBaseQueryResult, 'error' | 'failureReason' | 'fetchStatus' | 'status'>,
): Problem | undefined {
  const { queryHash } = read;
  const { error: final, fetchStatus, status } = query;
  // Looking at it makes the page render as soon as an attempt fails and the server states a time.
  void query.failureReason;
  const idle = fetchStatus === 'idle';
  // Another input can cause the wait. That concerns this read only once it asks too.
  const floor =
    idle && !final
      ? undefined
      : (retryFloor(cache, waitKey(read)) ?? retryFloor(cache, read.endpoint));
  const unsent = fetchStatus === 'paused' && !onlineManager.isOnline() ? offline : undefined;
  const latest = final ?? floor?.stated ?? unsent;

  // While there is no value, TanStack Query forgets the failure as soon as it tries again.
  const [failure, setFailure] = useState<{ readonly queryHash: string; readonly error: Error }>();
  const known = failure?.queryHash === queryHash ? failure.error : undefined;
  if (latest && latest !== known) setFailure({ queryHash, error: latest });
  else if (!latest && known && status === 'success') setFailure(undefined);

  const error = latest ?? known;
  const retryAt = serverDelay(error) === undefined ? undefined : floor?.retryAt;
  return useMemo(() => error && { error, retryAt }, [error, retryAt]);
}
