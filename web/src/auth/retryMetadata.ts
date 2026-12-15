import { ApiError, TransportError } from '@cma/client';
import type { AuthProvider, AuthRetryMetadata, AuthState } from './types';
import { boundAccountRuntime, registerAccountLifecycle } from '../data/readRuntime';
import { readOnce, watchRead, type ReadDescriptor, type ReadResult } from '../data/readScheduler';

export { boundAccountRuntime };

const accountAttempts = new WeakMap<Pick<AuthProvider, 'current'>, number>();

export function nextAccountAttempt(provider: Pick<AuthProvider, 'current'>) {
  return (accountAttempts.get(provider) ?? 0) + 1;
}

const accountRetry = new WeakMap<
  Pick<AuthProvider, 'current'>,
  {
    readonly floor: number;
    readonly failures: number;
    readonly state: Extract<AuthState, { status: 'error' }>;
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

async function readAccountWithRetry(
  provider: Pick<AuthProvider, 'current'>,
  signal?: AbortSignal,
): Promise<Pick<ReadResult<AuthState>, 'value' | 'refreshAt' | 'readVersion'>> {
  signal?.throwIfAborted();
  const previous = accountRetry.get(provider);
  const startedAt = performance.now();
  if (previous && previous.floor > startedAt)
    return { value: previous.state, refreshAt: Date.now() + (previous.floor - startedAt) };

  const readVersion = nextAccountAttempt(provider);
  accountAttempts.set(provider, readVersion);
  const value = await provider.current(signal);
  signal?.throwIfAborted();
  const latest = accountRetry.get(provider);
  if (value.status !== 'error') {
    // A check already in flight cannot clear a refusal established while it waited.
    if (latest === previous) accountRetry.delete(provider);
    return { value, readVersion };
  }

  const failures = (latest?.failures ?? 0) + 1;
  const delay = Math.max(
    accountRetryFloor(value),
    Math.min(3000 * 2 ** Math.min(failures - 1, 4), 30000),
  );
  const now = performance.now();
  const floor = now + delay;
  const retry =
    latest && latest.floor > floor ? { ...latest, failures } : { floor, failures, state: value };
  accountRetry.set(provider, retry);
  return { value, readVersion, refreshAt: Date.now() + (retry.floor - now) };
}

function accountRead(provider: Pick<AuthProvider, 'current'>): ReadDescriptor<AuthState> {
  return {
    identity: [null, 0, 'auth', 'account', 'current', 'identity'],
    resourceClass: 'authority',
    activity: 'idle',
    enabled: true,
    read: (signal) => readAccountWithRetry(provider, signal),
  };
}

export function watchCurrentAccount(
  runtime: NonNullable<ReturnType<typeof boundAccountRuntime>>,
  provider: AuthProvider,
  publish: (state: AuthState, attempt?: number) => void,
  onLifecycle?: (foreground: boolean) => void,
) {
  const release = onLifecycle && registerAccountLifecycle(runtime, onLifecycle);
  let last: ReadResult<AuthState> | undefined;
  const watch = watchRead(runtime, accountRead(provider), (observation) => {
    if (observation.kind === 'error')
      publish({
        status: 'error',
        reason: 'identity_unavailable',
        message: 'Could not verify your identity.',
      });
    if (observation.kind === 'ready' && !observation.refreshing && observation.result !== last) {
      last = observation.result;
      publish(observation.result.value, observation.result.readVersion);
    }
  });
  return {
    ...watch,
    dispose() {
      release?.();
      watch.dispose();
    },
  };
}

export async function readCurrentAccount(
  provider: Pick<AuthProvider, 'current'>,
  signal?: AbortSignal,
  freshAfter?: number,
) {
  const runtime = boundAccountRuntime(provider);
  if (!runtime) return provider.current(signal);
  return (await readOnce(runtime, accountRead(provider), signal, false, freshAfter)).value;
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
export function currentTransportUser(provider: Pick<AuthProvider, 'current'>, freshAfter?: number) {
  return async (
    signal?: AbortSignal,
    { requireLatest = false }: { readonly requireLatest?: boolean } = {},
  ): Promise<string | undefined> => {
    signal?.throwIfAborted();
    // Ordinary transport checks own their lifetime. Foreground resume can reuse a recent proof.
    const observation: Pick<ReadResult<AuthState>, 'value' | 'readVersion'> = requireLatest ||
    freshAfter === undefined
      ? await readAccountWithRetry(provider, signal)
      : { value: await readCurrentAccount(provider, signal, freshAfter) };
    signal?.throwIfAborted();
    if (requireLatest && observation.readVersion !== accountAttempts.get(provider))
      return undefined;
    const identity = observation.value;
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
