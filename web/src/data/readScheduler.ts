import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { focusManager, QueryObserver } from '@tanstack/react-query';
import { ApiError, TransportError, raceWithAbortSignal } from '@cma/client';
import { useResourceAuthority, useResourceQueryClient } from './resourceQuery';
import {
  queryReadRuntime,
  readAuthority,
  retainReadRuntime,
  type ReadRuntime,
} from './readRuntime';
import { scheduledReadKey, type ReadIdentity } from './readIdentity';
import { readDelayUntil, readInterval, readIsDenied, readStaleTime } from './readPolicy';

export type { ReadIdentity } from './readIdentity';
export type ReadClass =
  | 'authority'
  | 'lifecycle'
  | 'operation'
  | 'accessRequests'
  | 'conversation'
  | 'membership'
  | 'hierarchy'
  | 'detail'
  | 'facts'
  | 'usage'
  | 'report'
  | 'document'
  | 'browser';
export type RefreshReason = 'user' | 'mutation' | 'event' | 'foreground';

export interface ReadResult<T> {
  readonly value: T;
  readonly validUntil?: number;
  readonly refreshAt?: number;
  /** Absolute protocol deadlines for a particular recovery, separate from class cadence. */
  readonly recovery?:
    | { readonly kind: 'settled' }
    | {
        readonly kind: 'pending';
        readonly nextAt?: number;
        readonly hintAt?: number;
        readonly retryAt?: number;
      };
}

export type ReadObservation<T> =
  | { readonly kind: 'pending' }
  | { readonly kind: 'ready'; readonly result: ReadResult<T>; readonly refreshing: boolean }
  | {
      readonly kind: 'error';
      readonly httpStatus?: number;
      readonly retryAt?: number;
      readonly transient: boolean;
      readonly retained?: ReadResult<T>;
    };

export interface ReadDescriptor<T> {
  readonly identity: ReadIdentity;
  readonly resourceClass: ReadClass;
  readonly activity: 'idle' | 'running' | 'pending';
  readonly enabled: boolean;
  readonly notBefore?: number;
  readonly onHidden?: () => void;
  readonly read: (signal: AbortSignal) => Promise<ReadResult<T>>;
}

export interface ReadSubscription<T> {
  getSnapshot(): ReadObservation<T>;
  refresh(reason: RefreshReason): void;
  dispose(): void;
}

export function useReadRuntime() {
  return queryReadRuntime(useResourceQueryClient()!);
}

/** Recovery protocols report their next deadline and continue to own receipt publication. */
export function watchRecovery(
  runtime: ReadRuntime,
  options: Pick<ReadDescriptor<null>, 'identity' | 'notBefore' | 'onHidden'>,
  read: (signal: AbortSignal) => Promise<{
    next?: number;
    cooldown: number;
    failed?: boolean;
  } | undefined>,
) {
  return watchRead(runtime, {
    ...options,
    resourceClass: 'conversation',
    activity: 'pending',
    enabled: true,
    read: async (signal) => {
      const plan = await read(signal);
      const now = Date.now();
      return {
        value: null,
        recovery: plan ? {
          kind: 'pending',
          nextAt: plan.next === undefined ? undefined : now + plan.next,
          hintAt: now + plan.cooldown,
          retryAt: plan.failed ? now + plan.cooldown : undefined,
        } : { kind: 'settled' },
      };
    },
  }, () => {});
}

interface Sample<T> {
  readonly result: ReadResult<T>;
  readonly unchanged: number;
}

function expired<T>(result: ReadResult<T>) {
  return (result.validUntil ?? Infinity) <= Date.now();
}

function describeError<T>(
  error: Error,
  updatedAt: number,
  previous?: ReadResult<T>,
): ReadObservation<T> {
  const httpStatus = error instanceof ApiError ? error.status : undefined;
  const transient =
    error instanceof TransportError ||
    error instanceof TypeError ||
    (error instanceof ApiError && error.isRetryable);
  return {
    kind: 'error',
    httpStatus,
    transient,
    retryAt:
      error instanceof ApiError && error.retryAfterMs ? updatedAt + error.retryAfterMs : undefined,
    retained: transient && previous && !expired(previous) ? previous : undefined,
  };
}

function readOptions<T>(runtime: ReadRuntime, descriptor: ReadDescriptor<T>) {
  const queryClient = runtime.queryClient;
  const queryKey = scheduledReadKey(descriptor.identity);
  const authority = readAuthority(runtime, descriptor.identity);
  const admitted = () =>
    descriptor.enabled && authority.canRead() && focusManager.isFocused() && !document.hidden;
  const state = () => queryClient.getQueryState<Sample<T>, Error>(queryKey);
  const failure = () => {
    const current = state();
    return current?.error
      ? describeError(current.error, current.errorUpdatedAt, current.data?.result)
      : undefined;
  };
  const recovery = () => state()?.data?.result.recovery;
  const floor = () => {
    const last = failure();
    const current = recovery();
    return Math.max(
      descriptor.notBefore ?? 0,
      current?.kind === 'pending' ? (current.retryAt ?? 0) : 0,
      last?.kind === 'error' ? (last.retryAt ?? 0) : 0,
    );
  };
  const denied = () => {
    const last = failure();
    return last?.kind === 'error' && readIsDenied(last.httpStatus);
  };
  const settled = () => recovery()?.kind === 'settled';
  const permitted = () => admitted() && !denied() && !settled() && floor() <= Date.now();
  // The semantic identity already contains the authority epoch; its signal is a lifetime, not a cache dimension.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const options = {
    queryKey,
    queryFn: async ({ signal }: { signal: AbortSignal }): Promise<Sample<T>> => {
      if (!permitted()) throw new DOMException('Read unavailable', 'AbortError');
      const lifetime = authority.signal ? AbortSignal.any([signal, authority.signal]) : signal;
      const previous = state()?.data;
      const result = await raceWithAbortSignal(lifetime, () => {
        if (!permitted()) throw new DOMException('Read unavailable', 'AbortError');
        return descriptor.read(lifetime);
      });
      lifetime.throwIfAborted();
      if (!admitted() || expired(result)) throw new DOMException('Read unavailable', 'AbortError');
      const unchanged =
        previous && JSON.stringify(previous.result.value) === JSON.stringify(result.value)
          ? previous.unchanged + 1
          : 0;
      return { result, unchanged };
    },
    enabled: () => admitted() && !denied() && !settled(),
    retry: false as const,
    retryOnMount: permitted(),
    staleTime: readStaleTime(descriptor.resourceClass),
    refetchOnWindowFocus: () =>
      permitted() &&
      (descriptor.resourceClass === 'authority' || descriptor.activity !== 'idle'
        ? ('always' as const)
        : true),
    refetchOnReconnect: permitted,
    refetchOnMount: permitted,
    refetchIntervalInBackground: false as const,
    refetchInterval: () => {
      const current = state();
      if (!permitted() && floor() > Date.now() && !denied() && !settled())
        return readDelayUntil(floor());
      const error = failure();
      return readInterval(
        descriptor,
        error ??
          (current?.data
            ? {
                kind: 'ready',
                result: current.data.result,
                refreshing: false,
              }
            : undefined),
        current?.data?.unchanged ?? 0,
      );
    },
  };
  return { options, authority, admitted, permitted, denied, settled, floor, recovery };
}

export function watchRead<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  listener: (observation: ReadObservation<T>) => void,
): ReadSubscription<T> {
  const { options, authority, admitted, permitted, denied, settled, floor, recovery } = readOptions(
    runtime,
    descriptor,
  );
  const observer = new QueryObserver<Sample<T>, Error>(runtime.queryClient, options);
  const snapshot = (): ReadObservation<T> => {
    if (!descriptor.enabled || !authority.canRead()) return { kind: 'pending' };
    const current = observer.getCurrentResult();
    if (current.error)
      return describeError(current.error, current.errorUpdatedAt, current.data?.result);
    return current.data && !expired(current.data.result)
      ? { kind: 'ready', result: current.data.result, refreshing: current.isFetching }
      : { kind: 'pending' };
  };
  let disposed = false;
  let pending: RefreshReason | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const resetDelay = () => clearTimeout(timer);
  const runPending = () => {
    resetDelay();
    if (disposed || !admitted() || settled() || observer.getCurrentResult().isFetching) return;
    if (denied() && pending !== 'user') {
      pending = undefined;
      return;
    }
    const result = recovery();
    const hintAt = pending === 'event' && result?.kind === 'pending' ? result.hintAt : undefined;
    const due = Math.max(hintAt ?? 0, floor());
    if (due > Date.now()) {
      timer = setTimeout(runPending, readDelayUntil(due));
      return;
    }
    if (pending === undefined) return;
    const recheck = pending === 'user' && denied();
    pending = undefined;
    if (recheck) {
      void runtime.queryClient.resetQueries({ queryKey: options.queryKey, exact: true });
    } else if (permitted()) {
      void observer.refetch({ cancelRefetch: false });
    }
  };
  const wake = () => {
    observer.setOptions(options);
    runPending();
  };
  const release = retainReadRuntime(runtime, wake, () => {
    resetDelay();
    descriptor.onHidden?.();
  });
  const unsubscribe = observer.subscribe(() => {
    if (!disposed) {
      const current = snapshot();
      listener(current);
      if (current.kind === 'error' && readIsDenied(current.httpStatus)) pending = undefined;
      if (pending !== undefined && !observer.getCurrentResult().isFetching) {
        resetDelay();
        timer = setTimeout(runPending, 0);
      }
    }
  });
  listener(snapshot());
  if (floor() > Date.now() && admitted() && !denied() && !settled()) {
    pending = 'foreground';
    runPending();
  }
  return {
    getSnapshot: snapshot,
    refresh: (reason) => {
      if (pending === undefined || reason !== 'event') pending = reason;
      runPending();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      resetDelay();
      unsubscribe();
      release();
    },
  };
}

export function useScheduledRead<T>(descriptor: ReadDescriptor<T>): {
  readonly observation: ReadObservation<T>;
  readonly refresh: (reason: RefreshReason) => void;
} {
  const runtime = useReadRuntime();
  const authority = useResourceAuthority();
  const identity = JSON.stringify(descriptor.identity);
  const enabled = descriptor.enabled && (descriptor.identity[0] === null || authority.enabled);
  const currentRead = useRef({ identity, enabled, read: descriptor.read });
  useLayoutEffect(() => {
    currentRead.current = { identity, enabled, read: descriptor.read };
  }, [identity, enabled, descriptor.read]);
  const subscription = useRef<ReadSubscription<T>>(undefined);
  const [current, setCurrent] = useState<{ identity: string; observation: ReadObservation<T> }>();
  useEffect(() => {
    const stableDescriptor = {
      identity: JSON.parse(identity) as ReadIdentity,
      resourceClass: descriptor.resourceClass,
      activity: descriptor.activity,
      notBefore: descriptor.notBefore,
      enabled,
      read: (signal: AbortSignal) => {
        const current = currentRead.current;
        if (current.identity !== identity || !current.enabled)
          throw new DOMException('Read unavailable', 'AbortError');
        return current.read(signal);
      },
    };
    const active = watchRead(runtime, stableDescriptor, (observation) =>
      setCurrent({ identity, observation }),
    );
    subscription.current = active;
    return () => {
      subscription.current = undefined;
      active.dispose();
    };
  }, [
    runtime,
    identity,
    enabled,
    descriptor.activity,
    descriptor.notBefore,
    descriptor.resourceClass,
    authority.session,
  ]);
  const refresh = useCallback((reason: RefreshReason) => subscription.current?.refresh(reason), []);
  return {
    observation:
      current?.identity === identity && enabled ? current.observation : { kind: 'pending' },
    refresh,
  };
}

export async function readOnce<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  signal?: AbortSignal,
): Promise<ReadResult<T>> {
  const { options, admitted, permitted } = readOptions(runtime, descriptor);
  signal?.throwIfAborted();
  if (!permitted()) throw new DOMException('Read unavailable', 'AbortError');
  const observer = new QueryObserver<Sample<T>, Error>(runtime.queryClient, {
    ...options,
    enabled: false,
  });
  const unsubscribe = observer.subscribe(() => {});
  const release = retainReadRuntime(runtime);
  try {
    const load = () => runtime.queryClient.fetchQuery({ ...options, staleTime: 0 });
    const sample = await (signal ? raceWithAbortSignal(signal, load) : load());
    signal?.throwIfAborted();
    if (!admitted() || expired(sample.result))
      throw new DOMException('Read unavailable', 'AbortError');
    return sample.result;
  } finally {
    unsubscribe();
    release();
  }
}
