import type { QueryClient } from '@tanstack/react-query';
import { useCallback, useState } from 'react';
import type { ReadAccount } from './account';
import type { OpenRead } from './refusals';

const answersOf = (cache: QueryClient, queryHash: string) =>
  cache.getQueryCache().get(queryHash)?.state.dataUpdateCount;

/**
 * What the user asked for, apart from what the app reads by itself. A button can say that it
 * works only after somebody has pressed it, and only then does the user wait for the outcome.
 */
export function useRequested({ cache }: ReadAccount, { queryHash }: OpenRead) {
  // It can still run when the page already shows another read.
  const [latest, setLatest] = useState<{
    readonly queryHash: string;
    readonly answers: number | undefined;
    readonly ended?: true;
  }>();
  const follow = useCallback(
    <T>(attempt: Promise<T>): Promise<T> => {
      const request = { queryHash, answers: answersOf(cache, queryHash) };
      setLatest(request);
      return attempt.finally(() =>
        setLatest((current) => (current === request ? { ...request, ended: true } : current)),
      );
    },
    [cache, queryHash],
  );
  const asked = latest?.queryHash === queryHash ? latest : undefined;
  return {
    /** It is still running. */
    requested: !!asked && !asked.ended,
    /** No answer has come since then, whether it is still running or has failed. */
    unanswered: !!asked && asked.answers === answersOf(cache, queryHash),
    follow,
  };
}
