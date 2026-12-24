import { matchQuery } from '@tanstack/react-query';
import { useEffectEvent, useLayoutEffect } from 'react';
import { specKey, useReadAccount } from './account';
import type { Answer } from './request';
import type { ReadInput, ReadSpec, Resource } from './spec';

/** How a read ended. The error can also be a failure that says nothing about access. */
export type Outcome<T> =
  | { readonly value: T; readonly error?: undefined }
  | { readonly value?: undefined; readonly error: Error };

export type Conclude<T> = (outcome: Outcome<T>) => void;

/**
 * Follow every read of a spec, whichever page asked for it, without asking for anything.
 * `begin` runs before the request, to note what the outcome has to be compared with, and
 * returns what to do with the outcome.
 */
export function useOutcomes<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  begin: (resource: Resource | undefined) => Conclude<T> | undefined,
) {
  const { cache, key } = useReadAccount();
  const start = useEffectEvent(begin);
  // The pages below start to read in their effects, which run after every layout effect.
  useLayoutEffect(() => {
    const reads = { queryKey: specKey(key, spec) };
    const begun = new Map<string, Conclude<T> | undefined>();
    return cache.getQueryCache().subscribe((event) => {
      if (event.type !== 'updated' || !matchQuery(reads, event.query)) return;
      const { action, query } = event;
      const conclude = begun.get(query.queryHash);
      if (action.type === 'fetch') begun.set(query.queryHash, start(query.meta?.resource));
      else if (action.type === 'error') conclude?.({ error: action.error });
      // A command can set a value too, but that is not what the server says now.
      else if (action.type === 'success' && !action.manual) {
        const answer = cache.getQueryData<Answer<T>>(query.queryKey);
        if (answer) conclude?.({ value: answer.value });
      } else return;
      if (action.type !== 'fetch') begun.delete(query.queryHash);
    });
  }, [cache, key, spec]);
}
