import {
  hashKey,
  QueryObserver,
  skipToken,
  type QueryFunction,
  type QueryKey,
  type QueryMeta,
  type SkipToken,
} from '@tanstack/react-query';
import { readKey, specKey, type ReadAccount } from './account';
import { metaOf, pauseOf, refusalOf, type OpenRead, type OpenReadOf } from './refusals';
import { requestAnswer, type Answer } from './request';
import { skip, type ReadInput, type ReadSpec, type Skip } from './spec';

interface ReadOptions<T> {
  readonly queryKey: QueryKey;
  readonly queryFn: QueryFunction<Answer<T>> | SkipToken;
  readonly enabled: boolean;
  readonly meta?: QueryMeta;
  readonly staleTime?: number;
  readonly refetchInterval?: () => number | false;
  readonly refetchOnWindowFocus?: () => true | 'always';
  readonly retry?: false;
}

/** Translates a spec for TanStack Query. */
export function readOptions<Input extends ReadInput, T>(
  account: ReadAccount,
  spec: ReadSpec<Input, T>,
  input: Input | Skip,
): { readonly options: ReadOptions<T>; readonly read: OpenRead } {
  const { cache, client, authority, key } = account;
  const endpoint = hashKey(specKey(key, spec));
  if (input === skip) {
    const queryKey = [...specKey(key, spec), 'skipped'];
    return {
      options: { queryKey, queryFn: skipToken, enabled: false },
      read: {
        queryHash: hashKey(queryKey),
        endpoint,
        resource: undefined,
        covers: false,
        watch: () => () => undefined,
        next: () => false,
      },
    };
  }

  const queryKey = readKey(account, spec, input);
  const queryHash = hashKey(queryKey);
  const { about, partOf, every, freshFor, without } = spec;

  const read: OpenReadOf<T> = {
    queryHash,
    endpoint,
    resource: about ? about(input) : typeof partOf === 'function' ? partOf(input) : undefined,
    covers: about !== undefined,
    rows: typeof without === 'function' ? without : undefined,
    watch: (current) => {
      // An open page has asked already, or it asks when the user returns to it.
      const isOpen = current.cache.getQueryCache().get(queryHash)?.isActive();
      const { options } = readOptions(current, spec, input);
      const asksOnMount = !isOpen;
      return new QueryObserver(current.cache, {
        ...options,
        refetchOnMount: asksOnMount,
        retryOnMount: asksOnMount,
      }).subscribe(() => undefined);
    },
    next: () => {
      const { data, error } = cache.getQueryCache().get<Answer<T>>(queryHash)?.state ?? {};
      const refusal = refusalOf(account, queryHash);
      const interval = every?.(data?.value, error ?? refusal?.error ?? null) ?? false;
      const pause = refusal ? pauseOf(refusal) : 0;
      // TanStack Query sets no timer for 0, Infinity or NaN.
      if (interval === false || !(interval > 0)) return false;
      const next = Math.max(interval, pause);
      return next < Infinity && next;
    },
  };

  const queryFn = ({ signal }: { readonly signal: AbortSignal }) =>
    requestAnswer(account, read, (active) => spec.read(client, input, active), signal);

  return {
    read,
    options: {
      queryKey,
      queryFn,
      enabled: authority.ready,
      meta: metaOf(read),
      staleTime: freshFor,
      refetchInterval: read.next,
      // Polling stops while the tab is hidden, so a read that is polled now catches up at once.
      refetchOnWindowFocus: () => (read.next() === false ? true : 'always'),
      ...(spec.retry === false && { retry: false }),
    },
  };
}
