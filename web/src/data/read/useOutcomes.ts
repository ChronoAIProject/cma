import { matchQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent } from 'react';
import { specKey, useReadAccount } from './account';
import type { Answer } from './request';
import type { ReadInput, ReadSpec, Resource } from './spec';

/** What one read told the account. The error can also be a failure that says nothing about access. */
export type Outcome<T> = { readonly resource: Resource | undefined } & (
  | { readonly value: T; readonly error?: undefined }
  | { readonly value?: undefined; readonly error: Error }
);

/**
 * Follow what every read of a spec brings, whichever page asked for it, without asking for
 * anything. For a part of the app that concludes something from the reads of others.
 */
export function useOutcomes<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  onOutcome: (outcome: Outcome<T>) => void,
) {
  const { cache, key } = useReadAccount();
  const report = useEffectEvent(onOutcome);
  useEffect(() => {
    const reads = { queryKey: specKey(key, spec) };
    return cache.getQueryCache().subscribe((event) => {
      if (event.type !== 'updated' || !matchQuery(reads, event.query)) return;
      const { action, query } = event;
      const resource = query.meta?.resource;
      // A command can set a value too, but that is not what the server says now.
      if (action.type === 'success' && !action.manual) {
        const answer = cache.getQueryData<Answer<T>>(query.queryKey);
        if (answer) report({ resource, value: answer.value });
      } else if (action.type === 'error') report({ resource, error: action.error });
    });
  }, [cache, key, spec]);
}
