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

type ReadError<Value> = Extract<AuthorizedRead<Value>, { status: 'error' }>;

export type Observation<Value> =
  | Lease<Value>
  | {
      readonly kind: 'failure';
      readonly error: ReadError<Value>;
      readonly failures: number;
      readonly retained?: Lease<Value>;
    };

export async function observeAuthority<Value>({
  read,
  signal,
  previous,
  retryWhen,
}: {
  readonly read: (signal: AbortSignal) => Promise<AuthorizedValue<Value>>;
  readonly signal: AbortSignal;
  readonly previous: Observation<Value> | undefined;
  readonly retryWhen?: (error: ApiError) => boolean;
}): Promise<Observation<Value>> {
  const started = Date.now();
  if (previous?.kind === 'failure' && (previous.error.retryAt ?? 0) > started) return previous;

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
    const failures = limited ? (previous?.kind === 'failure' ? previous.failures : 0) + 1 : 0;
    const priorLease = previous?.kind === 'failure' ? previous.retained : previous;
    return {
      kind: 'failure',
      error: {
        status: 'error',
        message: readableError(error, TIMEOUT),
        ...(apiError ? { httpStatus: apiError.status } : {}),
        ...(transient ? { transient: true } : {}),
        ...(limited ? { retryAt: Date.now() + readRetryDelay(apiError, failures) } : {}),
      },
      failures,
      ...(transient && priorLease && priorLease.deadline > Date.now()
        ? { retained: priorLease }
        : {}),
    };
  } finally {
    clearTimeout(timer);
    request.removeEventListener('abort', onAbort);
  }
}
