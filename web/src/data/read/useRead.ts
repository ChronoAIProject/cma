import type { ApiError } from '@cma/client';
import { useQuery } from '@tanstack/react-query';
import { useCallback, useMemo } from 'react';
import { useReadAccount } from './account';
import { askAgain } from './askAgain';
import { useWithin } from './clock';
import { readOptions } from './options';
import { useProblem, type Problem } from './problem';
import { isRefusal, useRefusals, type RefusalStatus } from './refusals';
import { skip, type DeclaredRead, type ReadInput, type Skip } from './spec';
import { useRequested } from './useRequested';

export type Reading<T> =
  | { readonly state: 'loading' }
  | {
      readonly state: 'ready';
      readonly value: T;
      /**
       * The server confirmed the value a moment ago and nothing since then casts doubt on it.
       * An action that depends on the value has to wait for this. A poll that is on its way is no
       * reason for doubt.
       */
      readonly fresh: boolean;
      readonly refreshing: boolean;
      /**
       * The latest attempt failed, and the user asked for it or has to ask for the next one. A
       * failure that the app is about to repeat by itself is not given here.
       */
      readonly problem?: Problem;
    }
  /** The account may not see it. A later failure does not change that, only a later success. */
  | {
      readonly state: 'refused';
      readonly status: RefusalStatus;
      readonly error: ApiError;
      /** The app checks by itself whether it still holds. If not, the user has to ask. */
      readonly asksAgain: boolean;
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
  /** A call of `refresh` is running. What the app reads by itself does not count. */
  readonly refreshRequested: boolean;
}

/** The only way for a component to read from the server. */
export function useRead<Input extends ReadInput, T>(
  spec: DeclaredRead<Input, T>,
  input: Input,
): Reading<T> & Refresh;
export function useRead<Input extends ReadInput, T>(
  spec: DeclaredRead<Input, T>,
  input: Input | Skip,
): (Reading<T> | Skipped) & Refresh;
export function useRead<Input extends ReadInput, T>(
  spec: DeclaredRead<Input, T>,
  input: Input | Skip,
): (Reading<T> | Skipped) & Refresh {
  const account = useReadAccount();
  const { options, read } = readOptions(account, spec, input);
  const { error: refusal, elsewhere, isRefused } = useRefusals(account, read);
  const query = useQuery({ ...options, enabled: options.enabled && !elsewhere });
  const { data, failureReason, fetchStatus, isStale } = query;

  // Only the refused read can end a refusal.
  const asked = elsewhere ?? read;
  const { problem, isFinal } = useProblem(account, asked);
  const { requested: refreshRequested, unanswered, follow } = useRequested(account, asked);
  const refresh = useCallback(
    () => follow(askAgain(account, asked.queryHash)),
    [follow, account, asked.queryHash],
  );
  const asksAgain = asked.next() !== false;
  // An attempt that the app repeats by itself needs no explanation, unless the user waits for it.
  const explained = unanswered || (isFinal && !asksAgain) ? problem : undefined;

  const isRecent = useWithin(data?.arrived, spec.freshFor);
  const { without } = spec;
  const stored = data?.value;
  const value = useMemo(
    () =>
      stored !== undefined && typeof without === 'function' ? without(stored, isRefused) : stored,
    [stored, without, isRefused],
  );

  const unchecked = isRefusal(problem?.error) ? undefined : explained;
  const refreshing = fetchStatus !== 'idle';
  const fresh = isRecent && !isStale && !failureReason && !problem;
  const state =
    input === skip
      ? 'skipped'
      : !account.authority.ready
        ? 'loading'
        : refusal
          ? 'refused'
          : data
            ? 'ready'
            : problem
              ? 'failed'
              : 'loading';
  return useMemo((): (Reading<T> | Skipped) & Refresh => {
    const asking = { refresh, refreshRequested };
    if (state === 'refused' && refusal)
      return {
        state,
        status: refusal.status,
        error: refusal,
        asksAgain,
        problem: unchecked,
        ...asking,
      };
    // `state` says that there is a value. The value itself can be undefined.
    if (state === 'ready')
      return { state, value: value as T, fresh, refreshing, problem: explained, ...asking };
    if (state === 'failed' && problem) return { state, refreshing, problem, ...asking };
    return { state: state === 'skipped' ? state : 'loading', ...asking };
  }, [
    state,
    refusal,
    asksAgain,
    unchecked,
    value,
    fresh,
    refreshing,
    explained,
    problem,
    refresh,
    refreshRequested,
  ]);
}
