import { ApiError, retryDelay } from '@cma/client';
import {
  hashKey,
  queryOptions,
  useQueryClient,
  type QueryClient,
  type QueryKey,
} from '@tanstack/react-query';
import { useContext } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useCmaClient } from '../../api/context';
import { detailReadSource } from '../../api/detailReads';
import { clearObservedRetryFloor, rememberRetryFloor, waitForRetryFloor } from '../authorizedRetry';
import {
  QueryIdentity,
  runQueryRead,
  useQuerySession,
  type QueryAuthority,
} from '../queryIdentity';
import { resourceScopeId } from '../sourceIdentity';
import type { About, ReadInput, ReadSpec } from './spec';

const refusalStatuses = [401, 403, 404, 410] as const;
export type RefusalStatus = (typeof refusalStatuses)[number];
type Refusal = ApiError & { readonly status: RefusalStatus };

function isRefusal(error: unknown): error is Refusal {
  return error instanceof ApiError && refusalStatuses.some((status) => status === error.status);
}

/**
 * What the cache holds. A refusal takes the place of the value, so that a later
 * outage cannot show again what the account may no longer see.
 */
export type Answer<T> = { readonly value: T } | { readonly refused: Refusal };

type ReadMeta = {
  readonly about?: About;
  /** Take a refused resource out of the cached list. */
  readonly drop?: (refused: About) => void;
};

declare module '@tanstack/react-query' {
  interface Register {
    queryMeta: ReadMeta;
  }
}

/** The account that reads, and the cache and API client it reads with. */
interface ReadAccount {
  readonly cache: QueryClient;
  readonly client: CmaWebClient;
  readonly authority: QueryAuthority;
  /** The start of every key of this account. */
  readonly key: QueryKey;
}

export function useReadAccount(): ReadAccount {
  const cache = useQueryClient();
  // Pages can wrap the client. The one underneath is the same in every part of the app.
  const client = detailReadSource(useCmaClient());
  const authority = useContext(QueryIdentity);
  const { subject } = useQuerySession();
  return { cache, client, authority, key: ['read', subject ?? null, authority.epoch] };
}

/** Matches every input of a spec. The spec's own identity keeps two specs with one name apart. */
export function specKey<Input extends ReadInput, T>(
  account: ReadAccount,
  spec: ReadSpec<Input, T>,
): QueryKey {
  return [...account.key, spec.name, resourceScopeId(spec)];
}

export function readKey<Input extends ReadInput, T>(
  account: ReadAccount,
  spec: ReadSpec<Input, T>,
  input: Input,
): QueryKey {
  // A replacement client reads again, even for the same account and input.
  return [...specKey(account, spec), resourceScopeId(account.client), input];
}

export function readOptions<Input extends ReadInput, T>(
  account: ReadAccount,
  spec: ReadSpec<Input, T>,
  input: Input,
) {
  const { cache, client, authority } = account;
  const queryKey = readKey(account, spec, input);
  const queryHash = hashKey(queryKey);
  const { every, without } = spec;
  const about = spec.about?.(input);

  const attempt = async (signal: AbortSignal): Promise<Answer<T>> => {
    const floor = await waitForRetryFloor(cache, queryHash, signal);
    try {
      const value = await spec.read(client, input, signal);
      signal.throwIfAborted();
      clearObservedRetryFloor(cache, queryHash, floor);
      return { value };
    } catch (error) {
      signal.throwIfAborted();
      if (
        error instanceof ApiError &&
        error.isRetryable &&
        (error.status === 429 || error.retryAfterMs)
      ) {
        // The wait also holds back polling and a refresh by the user.
        const failures = (floor?.failures ?? 0) + 1;
        rememberRetryFloor(cache, queryHash, {
          retryAt: Date.now() + retryDelay(error, failures, 'read'),
          failures,
          httpStatus: error.status,
        });
      } else {
        clearObservedRetryFloor(cache, queryHash, floor);
      }
      if (isRefusal(error)) return { refused: error };
      throw error;
    }
  };

  const queryFn = async ({ signal }: { readonly signal: AbortSignal }) => {
    const answer = await runQueryRead(authority, signal, attempt);
    if (about) {
      const wasRefused = refusedIn(cache, queryKey);
      // Only a change counts: polling a refused resource must not keep restarting the lists.
      if ('refused' in answer && !wasRefused) withdraw(account, about, answer.refused, queryHash);
      if ('value' in answer && wasRefused) restore(account, about, queryHash);
    }
    return answer;
  };

  const drop = (refused: About) => {
    const query = cache.getQueryCache().find<Answer<T>>({ queryKey, exact: true });
    const answer = query?.state.data;
    // Not setQueryData: that would mark the list as read just now and clear its last failure.
    if (without && answer && 'value' in answer)
      query.setState({ data: { value: without(answer.value, refused) } });
  };

  return queryOptions({
    queryKey,
    queryFn,
    enabled: authority.ready,
    meta: { about, drop: without && drop },
    staleTime: spec.freshFor,
    refetchInterval: ({ state: { data } }) =>
      every?.(data && 'value' in data ? data.value : undefined) ?? false,
    // Polling stops while the tab is hidden, so a polled read catches up at once.
    refetchOnWindowFocus: every ? 'always' : true,
    ...(spec.retry === false && { retry: false }),
  });
}

function refusedIn(cache: QueryClient, queryKey: QueryKey) {
  const answer = cache.getQueryData<Answer<unknown>>(queryKey);
  return answer !== undefined && 'refused' in answer;
}

const isSame = (one: About | undefined, other: About) => one?.bot === other.bot;

/** Every other read about the resource is refused too, and lists no longer contain it. */
function withdraw({ cache, key }: ReadAccount, about: About, refused: Refusal, source: string) {
  const answer: Answer<unknown> = { refused };
  for (const query of cache.getQueryCache().findAll({ queryKey: key })) {
    const { queryKey, meta } = query;
    const read = { queryKey, exact: true };
    if (query.queryHash === source) continue;
    if (isSame(meta?.about, about)) {
      void cache.cancelQueries(read);
      cache.setQueryData(queryKey, answer);
    } else if (meta?.drop) {
      // An answer already on its way can still contain the resource.
      const restart = query.state.fetchStatus !== 'idle';
      void cache.cancelQueries(read);
      meta.drop(about);
      if (restart) void cache.refetchQueries(read);
    }
  }
}

/** Access came back, so ask again for everything that its refusal took away. */
function restore({ cache, key }: ReadAccount, about: About, source: string) {
  void cache.invalidateQueries(
    {
      queryKey: key,
      predicate: ({ queryHash, queryKey, meta }) =>
        queryHash !== source &&
        (meta?.drop !== undefined || (isSame(meta?.about, about) && refusedIn(cache, queryKey))),
    },
    { cancelRefetch: false },
  );
}
