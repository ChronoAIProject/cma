import { ApiError, raceWithAbortSignal, TransportError } from '@cma/client';
import type { AuthProvider, AuthRetryMetadata, AuthState } from './types';
import { boundAccountRuntime, registerAccountLifecycle } from '../data/readRuntime';
import { readOnce, watchRead, type ReadDescriptor, type ReadResult } from '../data/readScheduler';

export { boundAccountRuntime };

const accountAttempts = new WeakMap<Pick<AuthProvider, 'current'>, number>();

type AccountReader = Pick<AuthProvider, 'current'>;
type AccountRead = Pick<ReadResult<AuthState>, 'value' | 'refreshAt' | 'readVersion'>;
type AccountReadObserver = (read: Promise<AuthState>) => void;
const accountReadObservers = new WeakMap<AccountReader, Set<AccountReadObserver>>();
const maxOverlappingAccountReads = 8;
export const accountManualRetryCooldownMs = 1000;

export function nextAccountAttempt(provider: Pick<AuthProvider, 'current'>) {
  return (accountAttempts.get(provider) ?? 0) + 1;
}

const accountRetry = new WeakMap<
  Pick<AuthProvider, 'current'>,
  {
    readonly floor: number;
    readonly serverFloor: number;
    readonly failures: number;
    readonly state: Extract<AuthState, { status: 'error' }>;
  }
>();

export function accountRetryFloor(state: AuthState): number {
  if (state.status !== 'error') return 0;
  const retry = state.retry;
  const retryAfterMs =
    state.retryAfterMs ??
    (retry?.kind === 'http' && [429, 502, 503, 504].includes(retry.status)
      ? retry.retryAfterMs
      : undefined);
  return retryAfterMs !== undefined &&
    Number.isSafeInteger(retryAfterMs) &&
    retryAfterMs > 0 &&
    retryAfterMs <= 2_147_483_647
    ? retryAfterMs
    : 0;
}

export function accountServerRetryAt(provider: AccountReader): number | undefined {
  const remaining = (accountRetry.get(provider)?.serverFloor ?? 0) - performance.now();
  return remaining > 0 ? Date.now() + Math.ceil(remaining) : undefined;
}

export function startSilentSignIn(provider: AuthProvider): boolean {
  try {
    return provider.signInSilently?.() === true;
  } catch (error) {
    console.debug('Silent sign-in could not start.', error instanceof Error ? error.name : 'Error');
    return false;
  }
}

function readAccountWithRetry(
  provider: AccountReader,
  signal?: AbortSignal,
  manual = false,
): Promise<AccountRead> {
  const read = performAccountRead(provider, signal, manual);
  const observers = accountReadObservers.get(provider);
  if (observers?.size) {
    const state = read.then(({ value }) => value);
    for (const observe of observers) observe(state);
  }
  return read;
}

async function performAccountRead(
  provider: AccountReader,
  signal: AbortSignal | undefined,
  manual: boolean,
): Promise<AccountRead> {
  signal?.throwIfAborted();
  const previous = accountRetry.get(provider);
  const startedAt = performance.now();
  if (previous && (manual ? previous.serverFloor : previous.floor) > startedAt)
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
  const serverDelay = accountRetryFloor(value);
  const now = performance.now();
  const serverFloor = Math.max(latest?.serverFloor ?? 0, serverDelay > 0 ? now + serverDelay : 0);
  const backoff = Math.min(3000 * 2 ** Math.min(failures - 1, 4), 30000);
  const floor = now + Math.max(serverDelay, backoff);
  const retry =
    latest && latest.floor > floor
      ? { ...latest, failures, serverFloor }
      : { floor, failures, serverFloor, state: value };
  accountRetry.set(provider, retry);
  return { value, readVersion, refreshAt: Date.now() + (retry.floor - now) };
}

async function readAccountForCreate(provider: AccountReader, signal: AbortSignal) {
  signal.throwIfAborted();
  const reads: Promise<PromiseSettledResult<AuthState>>[] = [];
  const observers = accountReadObservers.get(provider) ?? new Set<AccountReadObserver>();
  const observe: AccountReadObserver = (read) => {
    const result = read.then(
      (value) => ({ status: 'fulfilled', value }) as const,
      (reason: unknown) => ({ status: 'rejected', reason }) as const,
    );
    if (reads.length <= maxOverlappingAccountReads) reads.push(result);
  };
  observers.add(observe);
  accountReadObservers.set(provider, observers);
  try {
    // Start a fresh read and include later reads before returning authority. A
    // switch observed in the middle still matters if the original account returns.
    void readAccountWithRetry(provider, signal);
    let subject: string | undefined;
    let changed = false;
    for (let index = 0; index < reads.length && index < maxOverlappingAccountReads; index++) {
      const result = await raceWithAbortSignal(signal, () => reads[index]!);
      signal.throwIfAborted();
      if (result.status === 'fulfilled') {
        const state = result.value;
        if (state.status === 'anonymous') changed = true;
        if (state.status === 'authenticated') {
          if (subject !== undefined && subject !== state.user.id) changed = true;
          subject = state.user.id;
        }
      }
      if (index + 1 !== reads.length) continue;
      if (result.status === 'rejected') throw result.reason;
      if (result.value.status === 'checking') throw new Error('Could not confirm the account.');
      return changed && result.value.status === 'authenticated' ? undefined : result.value;
    }
    throw new Error('Could not confirm the account within the read limit.');
  } finally {
    observers.delete(observe);
  }
}

function accountRead(provider: Pick<AuthProvider, 'current'>): ReadDescriptor<AuthState> {
  return {
    identity: [null, 0, 'auth', 'account', 'current', 'identity'],
    resourceClass: 'authority',
    activity: 'idle',
    enabled: true,
    read: (signal) => readAccountWithRetry(provider, signal),
    userRetry: {
      read: (signal) => readAccountWithRetry(provider, signal, true),
      cooldownMs: accountManualRetryCooldownMs,
    },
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
  if (!runtime) {
    const read = provider.current(signal);
    for (const observe of accountReadObservers.get(provider) ?? []) observe(read);
    return read;
  }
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

export class SessionReadRefusal extends Error {
  constructor(
    message: string,
    readonly status: 429 | 503,
    readonly retryAfterMs?: number,
  ) {
    super(message);
  }
}

/** Keep provider presentation errors compatible while retaining typed retry evidence. */
export function currentTransportUser(provider: Pick<AuthProvider, 'current'>, freshAfter?: number) {
  return async (
    signal?: AbortSignal,
    { requireLatest = false }: { readonly requireLatest?: boolean } = {},
  ): Promise<string | undefined> => {
    signal?.throwIfAborted();
    // Ordinary transport checks own their lifetime. Foreground resume can reuse a recent proof.
    const identity = requireLatest
      ? await readAccountForCreate(provider, signal ?? AbortSignal.timeout(3000))
      : freshAfter === undefined
        ? (await readAccountWithRetry(provider, signal)).value
        : await readCurrentAccount(provider, signal, freshAfter);
    signal?.throwIfAborted();
    if (!identity) return undefined;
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
      if (identity.readRefusalStatus !== undefined)
        throw new SessionReadRefusal(
          identity.message,
          identity.readRefusalStatus,
          identity.retryAfterMs,
        );
      throw new Error(identity.message);
    }
    return identity.status === 'authenticated' ? identity.user.id : undefined;
  };
}
