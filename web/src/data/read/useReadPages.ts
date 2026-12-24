import { hashKey, useInfiniteQuery, type Query } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { useReadAccount } from './account';
import { askAgain } from './askAgain';
import { pagesOptions, type ItemOf, type Page, type PagesSpec } from './pages';
import { useProblem, type Problem } from './problem';
import { useRefusals } from './refusals';
import { skip, type ReadInput, type Skip } from './spec';
import type { Reading, Refresh, Skipped } from './useRead';

interface Pages<P extends Page<unknown>> {
  readonly items: readonly ItemOf<P>[];
  readonly pages: readonly P[];
}

interface More {
  /** Add the next page. Resolves to whether it came. */
  readonly load: () => Promise<boolean>;
  readonly loading: boolean;
  /** The next page could not be read. This says nothing about the pages before it. */
  readonly problem?: Problem;
}

interface Continued {
  /** Missing while there is no further page. */
  readonly more?: More;
}

export type PagesReading<P extends Page<unknown>> = Reading<Pages<P>> & Refresh & Continued;

/** What `useReadPages` returns for a spec. */
export type PagesReadingOf<Spec> =
  Spec extends PagesSpec<infer _Input, infer P> ? PagesReading<P> : never;

/**
 * Read a list that comes in pages, and show every loaded page as one list.
 * A refresh reads all loaded pages again. That costs one request for each, so only the user
 * or a command starts it, never a timer or the return to the tab.
 * Skipping the read keeps what was loaded, so going on with the same input asks for nothing.
 */
export function useReadPages<Input extends ReadInput, P extends Page<unknown>>(
  spec: PagesSpec<Input, P>,
  input: Input,
): PagesReading<P>;
export function useReadPages<Input extends ReadInput, P extends Page<unknown>>(
  spec: PagesSpec<Input, P>,
  input: Input | Skip,
): PagesReading<P> | (Skipped & Refresh & Continued);
export function useReadPages<Input extends ReadInput, P extends Page<unknown>>(
  spec: PagesSpec<Input, P>,
  input: Input | Skip,
): PagesReading<P> | (Skipped & Refresh & Continued) {
  const account = useReadAccount();
  const { authority, cache } = account;
  const skipped = input === skip;
  const [latest, setLatest] = useState<{ readonly input: Input }>();
  if (!skipped && hashKey([latest?.input]) !== hashKey([input])) setLatest({ input });

  const { options, read } = pagesOptions(account, spec, skipped ? latest?.input : input);
  const { queryHash } = read;
  const { error: refusal, elsewhere, isRefused } = useRefusals(account, read);
  const query = useInfiniteQuery({
    ...options,
    enabled: options.enabled && !skipped && !elsewhere,
  });
  const { data, error, fetchStatus, isStale, fetchNextPage } = query;

  useEffect(() => {
    const open = cache.getQueryCache().get(queryHash);
    if (skipped && open && !open.isActive())
      void cache.cancelQueries({ queryKey: open.queryKey, exact: true });
  }, [cache, queryHash, skipped]);

  // TanStack Query keeps one failure for the list and its next page. It is shown where the
  // user pressed, also if `load` first had to read the list again.
  const latestRequest = cache.getQueryCache().get(queryHash);
  const [firstRead, setFirstRead] = useState<Promise<unknown>>();
  const isForMore =
    asksNextPage(latestRequest) || (!!firstRead && latestRequest?.promise === firstRead);
  const [moreError, setMoreError] = useState<Error>();
  if (isForMore && error && error !== moreError) setMoreError(error);
  const problem = useProblem(account, read, query);
  const pageProblem = isForMore || problem?.error === moreError ? problem : undefined;
  const listProblem = pageProblem ? undefined : problem;

  const { id, itemAbout } = spec;
  // Only a list with rows about resources changes when a resource is refused.
  const isHidden = typeof itemAbout === 'function' ? isRefused : undefined;
  const value = useMemo(() => {
    const pages = data?.pages.map((page) => page.value) ?? [];
    const items = new Map<string, ItemOf<P>>();
    for (const page of pages)
      for (const item of page.items)
        if (!(typeof itemAbout === 'function' && isHidden?.(itemAbout(item))))
          items.set(id(item), item);
    return { items: [...items.values()], pages };
  }, [data, id, itemAbout, isHidden]);

  const refusedHash = elsewhere?.queryHash;
  const refresh = useCallback(async () => {
    setFirstRead(undefined);
    const open = cache.getQueryCache().get(queryHash);
    // A page on its way belongs to the list from before.
    if (open?.state.fetchStatus !== 'idle' && asksNextPage(open))
      await cache.cancelQueries({ queryKey: open?.queryKey, exact: true });
    return askAgain(account, refusedHash ?? queryHash);
  }, [account, cache, queryHash, refusedHash]);

  const load = useCallback(async () => {
    const open = cache.getQueryCache().get(queryHash);
    if (!open || !authority.canRead()) return false;
    const { errorUpdateCount, fetchStatus: status, isInvalidated } = open.state;
    const joins = status !== 'idle' && asksNextPage(open);
    // The next page starts where the loaded ones end, so those have to be confirmed first.
    if (!joins && (status !== 'idle' || isInvalidated)) {
      const confirmed = askAgain(account, queryHash);
      if (status === 'idle') setFirstRead(open.promise);
      if (!(await confirmed)) return false;
    }
    const { isSuccess } = await fetchNextPage({ cancelRefetch: false });
    if (!authority.canRead()) return false;
    // TanStack Query also marks the loaded pages, but the failure says nothing about those.
    if (open.state.errorUpdateCount > errorUpdateCount) open.setState({ isInvalidated: false });
    return isSuccess;
  }, [account, authority, cache, queryHash, fetchNextPage]);

  const busy = fetchStatus !== 'idle';
  const loading = busy && isForMore;
  const refreshing = busy && !isForMore;
  const { hasNextPage } = query;
  const more = useMemo(
    () => (hasNextPage ? { load, loading, problem: pageProblem } : undefined),
    [hasNextPage, load, loading, pageProblem],
  );
  const fresh = !isStale && !refreshing && !listProblem;
  const state = skipped
    ? 'skipped'
    : !authority.ready
      ? 'loading'
      : refusal
        ? 'refused'
        : data
          ? 'ready'
          : listProblem
            ? 'failed'
            : 'loading';
  return useMemo((): PagesReading<P> | (Skipped & Refresh & Continued) => {
    if (state === 'refused' && refusal)
      return { state, status: refusal.status, error: refusal, refresh };
    if (state === 'ready')
      return { state, value, fresh, refreshing, problem: listProblem, refresh, more };
    if (state === 'failed' && listProblem)
      return { state, refreshing, problem: listProblem, refresh };
    return { state: state === 'skipped' ? state : 'loading', refresh };
  }, [state, refusal, value, fresh, refreshing, listProblem, refresh, more]);
}

/** Whether the latest request was for the next page, not for the pages that are already there. */
function asksNextPage(open: Pick<Query, 'state'> | undefined) {
  return open?.state.fetchMeta?.fetchMore?.direction === 'forward';
}
