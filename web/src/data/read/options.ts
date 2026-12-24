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
import { elapsed } from './clock';
import { metaOf, type OpenRead, type OpenReadOf } from './refusals';
import { requestAnswer, type Answer } from './request';
import { skip, type ReadInput, type ReadSpec, type Skip } from './spec';
import { closed } from './useIsRecent';

interface ReadOptions<T> {
  readonly queryKey: QueryKey;
  readonly queryFn: QueryFunction<Answer<T>> | SkipToken;
  readonly enabled: boolean;
  readonly meta?: QueryMeta;
  readonly staleTime?: number;
  readonly gcTime?: number;
  readonly refetchInterval?: (query: {
    readonly state: { readonly data?: Answer<T>; readonly error: Error | null };
  }) => number | false;
  readonly refetchOnWindowFocus?: boolean | 'always';
  readonly refetchOnReconnect?: boolean;
  readonly retry?: false;
}

/** Milliseconds after its request for which an answer may be shown. */
export function lifetime<Input extends ReadInput, T>(
  { expires }: ReadSpec<Input, T>,
  { value, at }: Answer<T>,
): number {
  if (!expires) return Infinity;
  const stated = expires.at?.(value);
  return stated == null ? expires.after : Math.min(expires.after, Date.parse(stated) - at.date);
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
      },
    };
  }

  const queryKey = readKey(account, spec, input);
  const queryHash = hashKey(queryKey);
  const { about, partOf, every, expires, freshFor, without } = spec;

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
      const stop = new QueryObserver(current.cache, {
        ...options,
        refetchInterval: false,
        refetchOnMount: asksOnMount,
        retryOnMount: asksOnMount,
      }).subscribe(() => undefined);
      return () => {
        stop();
        if (freshFor === 'while open') closed(current.cache, queryHash);
      };
    },
  };

  const queryFn = async ({ signal }: { readonly signal: AbortSignal }) => {
    const answer = await requestAnswer(
      account,
      read,
      (active) => spec.read(client, input, active),
      signal,
    );
    if (!(elapsed(answer.at) < lifetime(spec, answer)))
      throw new Error('The answer had already expired when it arrived.');
    return answer;
  };

  return {
    read,
    options: {
      queryKey,
      queryFn,
      enabled: authority.ready,
      meta: metaOf(read),
      staleTime: freshFor === 'while open' ? Infinity : freshFor,
      ...(expires && { gcTime: 0 }),
      refetchInterval: ({ state: { data, error } }) => {
        const next = every?.(data?.value, error) ?? false;
        const left = data ? lifetime(spec, data) - elapsed(data.at) : Infinity;
        // The value is gone after that, so ask again by then.
        return left > 0 && left < (next || Infinity) ? left : next;
      },
      // Polling stops while the tab is hidden, so a polled read catches up at once.
      refetchOnWindowFocus: spec.onReturn ?? (every ? 'always' : true),
      refetchOnReconnect: spec.onReturn ?? true,
      ...(spec.retry === false && { retry: false }),
    },
  };
}
