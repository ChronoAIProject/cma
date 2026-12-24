import type { ApiError } from '@cma/client';
import { useQuery } from '@tanstack/react-query';
import { useCallback, useMemo } from 'react';
import { useReadAccount } from './account';
import { askAgain } from './askAgain';
import { useWithin } from './clock';
import { lifetime, readOptions } from './options';
import { useProblem, type Problem } from './problem';
import { isRefusal, useRefusals, type RefusalStatus } from './refusals';
import { skip, type ReadInput, type ReadSpec, type Skip } from './spec';
import { useIsRecent } from './useIsRecent';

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
  /** The account may not see it. A later failure does not change that, only a later success. */
  | {
      readonly state: 'refused';
      readonly status: RefusalStatus;
      readonly error: ApiError;
      /** The latest attempt brought no answer, so the refusal may be out of date. */
      readonly problem?: Problem;
    }
  /** There is no value to show. It stays this way while another attempt runs. */
  | { readonly state: 'failed'; readonly refreshing: boolean; readonly problem: Problem };

/** The input was `skip`. */
export interface Skipped {
  readonly state: 'skipped';
}

export interface Refresh {
  /** Read now, or as soon as the server allows it. Resolves to whether a value came back. */
  readonly refresh: () => Promise<boolean>;
}

/** The only way for a component to read from the server. */
export function useRead<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  input: Input,
): Reading<T> & Refresh;
export function useRead<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  input: Input | Skip,
): (Reading<T> | Skipped) & Refresh;
export function useRead<Input extends ReadInput, T>(
  spec: ReadSpec<Input, T>,
  input: Input | Skip,
): (Reading<T> | Skipped) & Refresh {
  const account = useReadAccount();
  const { options, read } = readOptions(account, spec, input);
  const { queryHash } = read;
  const { error: refusal, elsewhere, isRefused } = useRefusals(account, read);
  const query = useQuery({
    ...options,
    enabled: options.enabled && !elsewhere,
    // Nothing on a refused page needs polling. Opening it, returning to it or the user asks again.
    ...(refusal && { refetchInterval: false }),
  });
  const { data, failureReason, fetchStatus, isStale } = query;
  const problem = useProblem(account, read, query);

  const isRecent = useIsRecent(account, queryHash, spec.freshFor, data?.at);
  const isValid = useWithin(data?.at, data ? lifetime(spec, data) : 0);
  const shown = isValid ? data : undefined;
  const { without } = spec;
  const stored = shown?.value;
  const value = useMemo(
    () =>
      stored !== undefined && typeof without === 'function' ? without(stored, isRefused) : stored,
    [stored, without, isRefused],
  );

  const refusedHash = elsewhere?.queryHash;
  const refresh = useCallback(
    () => askAgain(account, refusedHash ?? queryHash),
    [account, refusedHash, queryHash],
  );

  // While another read is refused, this one does not ask, so its last failure is an old one.
  const unanswered = elsewhere || isRefusal(problem?.error) ? undefined : problem;
  const refreshing = fetchStatus !== 'idle';
  const fresh = isRecent && !isStale && !refreshing && !failureReason && !problem;
  const state =
    input === skip
      ? 'skipped'
      : !account.authority.ready
        ? 'loading'
        : refusal
          ? 'refused'
          : shown
            ? 'ready'
            : problem
              ? 'failed'
              : 'loading';
  return useMemo((): (Reading<T> | Skipped) & Refresh => {
    if (state === 'refused' && refusal)
      return { state, status: refusal.status, error: refusal, problem: unanswered, refresh };
    // `state` says that there is a value. The value itself can be undefined.
    if (state === 'ready') return { state, value: value as T, fresh, refreshing, problem, refresh };
    if (state === 'failed' && problem) return { state, refreshing, problem, refresh };
    return { state: state === 'skipped' ? state : 'loading', refresh };
  }, [state, refusal, unanswered, value, fresh, refreshing, problem, refresh]);
}
