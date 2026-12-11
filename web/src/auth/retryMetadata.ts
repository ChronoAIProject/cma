import { ApiError, TransportError } from '@cma/client';
import type { AuthProvider, AuthRetryMetadata, AuthState } from './types';
import { authReadRuntime } from '../data/readRuntime';
import { readOnce, watchRead, type ReadDescriptor, type ReadResult } from '../data/readScheduler';

export function boundAccountRuntime(provider: Pick<AuthProvider, 'current'>) {
  try {
    return authReadRuntime(provider as AuthProvider);
  } catch (cause) {
    if (cause instanceof Error && cause.message === 'Identity provider has no bound read runtime')
      return undefined;
    throw cause;
  }
}

const accountRetry = new WeakMap<
  Pick<AuthProvider, 'current'>,
  {
    readonly floor: number;
    readonly failures: number;
    readonly state: AuthState;
  }
>();

export function accountRetryFloor(state: AuthState): number {
  if (state.status !== 'error' || state.retry?.kind !== 'http') return 0;
  const { retryAfterMs, status } = state.retry;
  return [429, 502, 503, 504].includes(status) &&
    retryAfterMs !== undefined &&
    Number.isSafeInteger(retryAfterMs) &&
    retryAfterMs > 0 &&
    retryAfterMs <= 2_147_483_647
    ? retryAfterMs
    : 0;
}

export function startSilentSignIn(provider: AuthProvider): boolean {
  try {
    return provider.signInSilently?.() === true;
  } catch (error) {
    console.debug('Silent sign-in could not start.', error instanceof Error ? error.name : 'Error');
    return false;
  }
}

function accountRead(provider: Pick<AuthProvider, 'current'>): ReadDescriptor<AuthState> {
  return {
    identity: [null, 0, 'auth', 'account', 'current', 'identity'],
    resourceClass: 'authority',
    activity: 'idle',
    enabled: true,
    read: async (signal) => {
      const previous = accountRetry.get(provider);
      if (previous && previous.floor > performance.now())
        return {
          value: previous.state,
          refreshAt: Date.now() + previous.floor - performance.now(),
        };
      const value = await provider.current(signal);
      signal.throwIfAborted();
      if (value.status !== 'error') {
        accountRetry.delete(provider);
        return { value };
      }
      const failures = (previous?.failures ?? 0) + 1;
      const delay = Math.max(
        accountRetryFloor(value),
        Math.min(3000 * 2 ** Math.min(failures - 1, 4), 30000),
      );
      accountRetry.set(provider, { floor: performance.now() + delay, failures, state: value });
      return { value, refreshAt: Date.now() + delay };
    },
  };
}

export function watchCurrentAccount(
  runtime: NonNullable<ReturnType<typeof boundAccountRuntime>>,
  provider: AuthProvider,
  publish: (state: AuthState) => void,
) {
  let last: ReadResult<AuthState> | undefined;
  return watchRead(runtime, accountRead(provider), (observation) => {
    if (observation.kind === 'error')
      publish({
        status: 'error',
        reason: 'identity_unavailable',
        message: 'Could not verify your identity.',
      });
    if (observation.kind === 'ready' && !observation.refreshing && observation.result !== last) {
      last = observation.result;
      publish(observation.result.value);
    }
  });
}

export async function readCurrentAccount(
  provider: Pick<AuthProvider, 'current'>,
  signal?: AbortSignal,
) {
  const runtime = boundAccountRuntime(provider);
  if (!runtime) return provider.current(signal);
  return (await readOnce(runtime, accountRead(provider), signal)).value;
}

/** Unknown/contradictory HTTP outcomes never become proof that identity is fresh. */
export function authHttpRetry(
  status: number,
  problem: unknown,
  retryAfterMs?: number,
): AuthRetryMetadata | undefined {
  if (
    ![429, 502, 503, 504].includes(status) ||
    typeof problem !== 'object' ||
    problem === null ||
    Array.isArray(problem) ||
    (problem as Record<string, unknown>).retryable !== true
  )
    return undefined;
  return { kind: 'http', status: status as 429 | 502 | 503 | 504, retryAfterMs };
}

export function authTransportRetry(
  error: unknown,
  signal?: AbortSignal,
  timedOut = false,
): AuthRetryMetadata | undefined {
  return !signal?.aborted && (timedOut || error instanceof TypeError)
    ? { kind: 'transport' }
    : undefined;
}

/** Keep provider presentation errors compatible while retaining typed retry evidence. */
export function currentTransportUser(provider: Pick<AuthProvider, 'current'>) {
  return async (signal?: AbortSignal): Promise<string | undefined> => {
    signal?.throwIfAborted();
    const identity = await readCurrentAccount(provider, signal);
    signal?.throwIfAborted();
    if (identity.status === 'error') {
      if (identity.retry?.kind === 'transport') throw new TransportError(identity.message);
      if (identity.retry?.kind === 'http')
        throw new ApiError(
          identity.retry.status,
          identity.message,
          undefined,
          undefined,
          identity.retry.retryAfterMs,
        );
      throw new Error(identity.message);
    }
    return identity.status === 'authenticated' ? identity.user.id : undefined;
  };
}
