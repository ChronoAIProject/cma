import {
  createRequestCancellation,
  ApiError,
  TimeoutError,
  raceWithAbortSignal,
} from '@cma/client';
import type { QueryClient } from '@tanstack/react-query';
import { useSyncExternalStore } from 'react';
import { clearObservedRetryFloor, rememberRetryFloor, retryFloor } from './authorizedRetry';
import { readRetryDelay } from '../agent/transport/readRetry';
import type { AuthorizedRead, AuthorizedValue } from './authorizedTypes';
import { readableError } from '../vocabulary/errors';
import { classifyReadFailure } from './readFailure';

const TIMEOUT = 'Current resource access could not be checked. Try again.';

export function beginReadLifetime(parent: AbortSignal | undefined, timeoutMs?: number) {
  const controller = createRequestCancellation();
  const signal = parent ? AbortSignal.any([parent, controller.signal]) : controller.signal;
  const timer =
    timeoutMs === undefined
      ? undefined
      : setTimeout(() => controller.abort(new TimeoutError(timeoutMs)), timeoutMs);
  return {
    signal,
    cancel: () => controller.abort(),
    dispose: () => clearTimeout(timer),
  };
}

export function useReadLease(deadline = Infinity, expiresAt = Infinity) {
  const remaining = () => Math.min(deadline - Date.now(), expiresAt - performance.now());
  return useSyncExternalStore(
    (notify) => {
      let timer: ReturnType<typeof setTimeout>;
      const expire = () => {
        const ms = remaining();
        if (ms === Infinity) return;
        if (ms > 0) timer = setTimeout(expire, ms);
        else notify();
      };
      expire();
      return () => clearTimeout(timer);
    },
    () => remaining() > 0,
  );
}

interface Lease<Value> {
  readonly kind: 'authorized';
  readonly value: Value;
  readonly deadline: number;
  readonly refreshAt?: number;
}

type ReadError<Value> = Extract<AuthorizedRead<Value>, { status: 'error' }>;

export type Observation<Value> =
  | Lease<Value>
  | {
      readonly kind: 'failure';
      readonly error: ReadError<Value>;
      readonly failures: number;
      readonly retained?: Lease<Value>;
    };

export function retainedRead<Value>(
  value: Value | undefined,
  deadline: number | undefined,
  error?: ReadError<Value>,
): Extract<AuthorizedRead<Value>, { status: 'ready' }> | undefined {
  if (value === undefined || deadline === undefined || deadline <= Date.now()) return;
  if (error && !error.transient) return;
  return {
    status: 'ready',
    value,
    stale: true,
    retainedUntil: deadline,
    ...(error && { refreshError: TIMEOUT, retryAt: error.retryAt }),
  };
}

export function projectAuthorizedRead<Value>(
  observation: Observation<Value> | undefined,
  retainStale: boolean | undefined,
  refreshing: boolean,
): AuthorizedRead<Value> {
  if (!observation) return { status: 'loading' };
  if (observation.kind === 'authorized') {
    if (retainStale && refreshing)
      return retainedRead(observation.value, observation.deadline) ?? { status: 'loading' };
    return observation.deadline > Date.now()
      ? { status: 'ready', value: observation.value }
      : { status: 'loading' };
  }
  const { error, retained } = observation;
  return (retainStale && retainedRead(retained?.value, retained?.deadline, error)) || error;
}

export async function observeAuthority<Value>({
  read,
  signal,
  previous,
  retryWhen,
  retry,
  authority = true,
}: {
  readonly read: (signal: AbortSignal) => Promise<AuthorizedValue<Value>>;
  readonly signal: AbortSignal;
  readonly previous: Observation<Value> | undefined;
  readonly retry: { readonly client: QueryClient; readonly scope: string };
  readonly authority?: boolean;
  readonly retryWhen?: (error: ApiError) => boolean;
}): Promise<Observation<Value>> {
  const started = Date.now();
  signal.throwIfAborted();
  const floor = retryFloor(retry.client, retry.scope);
  if (floor && floor.retryAt > started) {
    if (previous?.kind === 'failure' && previous.error.retryAt === floor.retryAt) return previous;
    return {
      kind: 'failure',
      failures: floor.failures,
      error: {
        status: 'error',
        retryAt: floor.retryAt,
        httpStatus: floor.httpStatus,
        transient: floor.transient,
        message: 'Current resource access could not be checked. Try again.',
      },
    };
  }

  const { signal: request, dispose } = beginReadLifetime(signal, 15_000);
  try {
    const result = await raceWithAbortSignal(request, () => read(request));
    request.throwIfAborted();
    const deadline = Math.min(
      authority || result.revalidateAt != null ? started + 55_000 : Infinity,
      result.revalidateAt == null ? Infinity : Date.parse(result.revalidateAt),
    );
    if (Number.isNaN(deadline) || deadline <= Date.now())
      throw new Error('Current resource access has expired. Try again.');

    clearObservedRetryFloor(retry.client, retry.scope, floor);
    const refreshAt = Date.parse(result.refreshAt ?? '');
    return {
      kind: 'authorized',
      value: result.value,
      deadline,
      ...(refreshAt > started && refreshAt < deadline ? { refreshAt } : {}),
    };
  } catch (error) {
    signal.throwIfAborted();
    const apiError = error instanceof ApiError ? error : undefined;
    const transient = classifyReadFailure(error) === 'temporary';
    const limited =
      apiError && (apiError.status === 429 || retryWhen?.(apiError)) ? apiError : undefined;
    const failures = limited
      ? Math.max(floor?.failures ?? 0, previous?.kind === 'failure' ? previous.failures : 0) + 1
      : 0;
    const retryAt = limited
      ? rememberRetryFloor(retry.client, retry.scope, {
          retryAt: Date.now() + readRetryDelay(limited, failures),
          failures,
          httpStatus: limited.status,
          ...(transient ? { transient: true } : {}),
        })
      : undefined;
    if (!limited) clearObservedRetryFloor(retry.client, retry.scope, floor);
    const priorLease = previous?.kind === 'failure' ? previous.retained : previous;
    return {
      kind: 'failure',
      error: {
        status: 'error',
        message: readableError(error, TIMEOUT),
        ...(apiError ? { httpStatus: apiError.status } : {}),
        ...(transient ? { transient: true } : {}),
        ...(retryAt !== undefined ? { retryAt } : {}),
      },
      failures,
      ...(transient && priorLease && priorLease.deadline > Date.now()
        ? { retained: priorLease }
        : {}),
    };
  } finally {
    dispose();
  }
}
