import { serverDelay, type ApiError } from '@cma/client';
import { focusManager, hashKey, useQuery } from '@tanstack/react-query';
import { retryFloor } from '../authorizedRetry';
import { readOptions, useReadAccount, type RefusalStatus } from './cache';
import type { ReadInput, ReadSpec } from './spec';

/** The latest attempt failed for a reason that says nothing about access. */
export interface Problem {
  readonly error: Error;
  /** When the next request is allowed, if the server said so. */
  readonly retryAt?: number;
}

export type Reading<T> =
  | { readonly state: 'loading' }
  | {
      readonly state: 'ready';
      readonly value: T;
      /**
       * The server confirmed the value a moment ago and nothing since then casts doubt on it.
       * An action that depends on the value has to wait for this.
       */
      readonly fresh: boolean;
      readonly refreshing: boolean;
      readonly problem?: Problem;
    }
  | {
      readonly state: 'refused';
      readonly status: RefusalStatus;
      readonly error: ApiError;
      readonly problem?: Problem;
    }
  | { readonly state: 'failed'; readonly problem: Problem };

interface Refresh {
  /** Read now, or as soon as the server allows it. Resolves to whether a value came back. */
  readonly refresh: () => Promise<boolean>;
}

/** The only way for a component to read from the server. */
export function useRead<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  input: Input,
): Reading<T> & Refresh {
  const account = useReadAccount();
  const { authority, cache } = account;
  const options = readOptions(account, spec, input);
  const { data, error, isFetching, isStale, refetch } = useQuery(options);

  const refresh = async () => {
    if (!authority.canRead() || !focusManager.isFocused()) return false;
    const result = await refetch({ cancelRefetch: false });
    return authority.canRead() && result.isSuccess && 'value' in result.data;
  };

  const problem = error
    ? {
        error,
        retryAt:
          serverDelay(error) === undefined
            ? undefined
            : retryFloor(cache, hashKey(options.queryKey))?.retryAt,
      }
    : undefined;

  if (!authority.ready) return { state: 'loading', refresh };
  if (data && 'refused' in data) {
    const { refused } = data;
    return { state: 'refused', status: refused.status, error: refused, problem, refresh };
  }
  if (data) {
    const fresh = !problem && !isStale && !isFetching;
    return { state: 'ready', value: data.value, fresh, refreshing: isFetching, problem, refresh };
  }
  return problem ? { state: 'failed', problem, refresh } : { state: 'loading', refresh };
}
