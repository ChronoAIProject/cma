import { ApiError, TransportError } from '@cma/client';
import { readRetryDelay } from '../agent/transport/readRetry';
import type { AuthorizedRead, AuthorizedValue } from '../resources/useAuthorizedRead';
import { readableError } from '../vocabulary/errors';

const TIMEOUT = 'Current resource access could not be checked. Try again.';

interface Lease<Value> {
  readonly kind: 'authorized';
  readonly value: Value;
  readonly deadline: number;
  readonly refreshAt?: number;
}

type ReadError = Extract<AuthorizedRead<never>, { status: 'error' }>;

export interface AuthorityRetry {
  failure?: { readonly error: ReadError; readonly failures: number };
}

export type Observation<Value> =
  | Lease<Value>
  | {
      readonly kind: 'failure';
      readonly error: ReadError;
      readonly failures: number;
      readonly retained?: Lease<Value>;
    };

export async function observeAuthority<Value>({
  read,
  signal,
  previous,
  retryWhen,
  retry,
}: {
  readonly read: (signal: AbortSignal) => Promise<AuthorizedValue<Value>>;
  readonly signal: AbortSignal;
  readonly previous: Observation<Value> | undefined;
  readonly retry?: AuthorityRetry;
  readonly retryWhen?: (error: ApiError) => boolean;
}): Promise<Observation<Value>> {
  const started = Date.now();
  const previousFailure = retry?.failure ?? (previous?.kind === 'failure' ? previous : undefined);
  if (previousFailure && (previousFailure.error.retryAt ?? 0) > started)
    return { kind: 'failure', error: previousFailure.error, failures: previousFailure.failures };

  const timeout = new AbortController();
  const request = AbortSignal.any([signal, timeout.signal]);
  const timer = setTimeout(() => timeout.abort(new Error(TIMEOUT)), 15_000);
  let onAbort = () => {};
  const cancelled = new Promise<never>((_resolve, reject) => {
    onAbort = () => reject(request.reason);
    request.addEventListener('abort', onAbort, { once: true });
  });
  try {
    request.throwIfAborted();
    const result = await Promise.race([read(request), cancelled]);
    request.throwIfAborted();
    const deadline = Math.min(
      started + 55_000,
      result.revalidateAt == null ? Infinity : Date.parse(result.revalidateAt),
    );
    if (!Number.isFinite(deadline) || deadline <= Date.now())
      throw new Error('Current resource access has expired. Try again.');

    if (retry) retry.failure = undefined;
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
    const transient =
      timeout.signal.aborted ||
      apiError?.isRetryable ||
      error instanceof TransportError ||
      error instanceof TypeError;
    const limited = apiError && (apiError.status === 429 || retryWhen?.(apiError));
    const failures = limited ? (previousFailure?.failures ?? 0) + 1 : 0;
    const priorLease = previous?.kind === 'failure' ? previous.retained : previous;
    const failure = {
      kind: 'failure' as const,
      error: {
        status: 'error' as const,
        message: readableError(error, TIMEOUT),
        ...(apiError ? { httpStatus: apiError.status } : {}),
        ...(transient ? { transient: true as const } : {}),
        ...(limited ? { retryAt: Date.now() + readRetryDelay(apiError, failures) } : {}),
      },
      failures,
      ...(transient && priorLease && priorLease.deadline > Date.now()
        ? { retained: priorLease }
        : {}),
    };
    if (retry) retry.failure = limited ? { error: failure.error, failures } : undefined;
    return failure;
  } finally {
    clearTimeout(timer);
    request.removeEventListener('abort', onAbort);
  }
}
