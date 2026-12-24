import { hashKey, useInfiniteQuery } from '@tanstack/react-query';
import { useCallback, useMemo, useState } from 'react';
import { useReadAccount } from './account';
import { askAgain } from './askAgain';
import { pagesOptions, type ItemOf, type Page, type PagesSpec } from './pages';
import { useProblem, type Problem } from './problem';
import { useRefusals } from './refusals';
import { skip, type ReadInput, type Skip } from './spec';
import { useIsRecent } from './useIsRecent';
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

export type PagesReading<P extends Page<unknown>> = Reading<Pages<P>> &
  Refresh & {
    /** Missing while there is no further page. */
    readonly more?: More;
  };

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
): PagesReading<P> | (Skipped & Refresh & { readonly more?: undefined });
export function useReadPages<Input extends ReadInput, P extends Page<unknown>>(
  spec: PagesSpec<Input, P>,
  input: Input | Skip,
): PagesReading<P> | (Skipped & Refresh & { readonly more?: undefined }) {
  const account = useReadAccount();
  const { authority, cache } = account;
  const [latest, setLatest] = useState<{ readonly input: Input }>();
  if (input !== skip && hashKey([latest?.input]) !== hashKey([input])) setLatest({ input });

  const { options, read } = pagesOptions(account, spec, input === skip ? latest?.input : input);
  const { queryHash } = read;
  const { error: refusal, isRefused } = useRefusals(account, queryHash, undefined);
  const query = useInfiniteQuery({ ...options, enabled: options.enabled && input !== skip });
  const { data, error, failureReason, fetchStatus, isStale, fetchNextPage, refetch } = query;

  // TanStack Query keeps one failure for the list and its next page.
  const [pageError, setPageError] = useState<Error>();
  if (query.isFetchNextPageError && error !== pageError) setPageError(error);
  const problem = useProblem(account, read, query);
  const ofNextPage = problem !== undefined && problem.error === pageError;

  const isRecent = useIsRecent(account, queryHash, spec.freshFor, data?.pages[0]?.at);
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

  const wasRefused = refusal !== undefined;
  const refresh = useCallback(async () => {
    const open = cache.getQueryCache().get(queryHash);
    // Access can come back with fewer rights, so the pages from before a refusal are forgotten.
    if (wasRefused) open?.reset();
    // A page that is on its way belongs to the list from before.
    else if (isLoadingMore(open))
      await cache.cancelQueries({ queryKey: open?.queryKey, exact: true });
    return askAgain(account, queryHash);
  }, [account, cache, queryHash, wasRefused]);

  const load = useCallback(async () => {
    const open = cache.getQueryCache().get(queryHash);
    if (!open || !authority.canRead()) return false;
    if (open.state.fetchStatus !== 'idle') {
      const alreadyLoading = isLoadingMore(open);
      const result = await refetch({ cancelRefetch: false });
      if (alreadyLoading) return authority.canRead() && result.isSuccess;
    }
    const result = await fetchNextPage({ cancelRefetch: false });
    return authority.canRead() && result.isSuccess;
  }, [authority, cache, queryHash, fetchNextPage, refetch]);

  const { isFetchingNextPage: loading, hasNextPage } = query;
  const more = useMemo(
    () => (hasNextPage ? { load, loading, problem: ofNextPage ? problem : undefined } : undefined),
    [hasNextPage, load, loading, ofNextPage, problem],
  );
  const refreshing = fetchStatus !== 'idle' && !loading;
  const listProblem = ofNextPage ? undefined : problem;
  const fresh = isRecent && !isStale && !refreshing && !failureReason && !problem;
  const state =
    input === skip
      ? 'skipped'
      : !authority.ready
        ? 'loading'
        : refusal
          ? 'refused'
          : data
            ? 'ready'
            : problem
              ? 'failed'
              : 'loading';
  return useMemo(() => {
    if (state === 'refused' && refusal)
      return { state, status: refusal.status, error: refusal, refresh };
    if (state === 'ready')
      return { state, value, fresh, refreshing, problem: listProblem, refresh, more };
    if (state === 'failed' && problem) return { state, refreshing, problem, refresh };
    return { state: state === 'skipped' ? state : 'loading', refresh };
  }, [state, refusal, value, fresh, refreshing, listProblem, problem, refresh, more]);
}

function isLoadingMore(
  open:
    { readonly state: { readonly fetchStatus: string; readonly fetchMeta: unknown } } | undefined,
) {
  const meta = open?.state.fetchMeta as
    { readonly fetchMore?: { readonly direction?: string } } | null | undefined;
  return open?.state.fetchStatus !== 'idle' && meta?.fetchMore?.direction === 'forward';
}
