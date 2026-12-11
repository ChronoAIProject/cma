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
import {
  readDelayUntil,
  readInterval,
  readIsDenied,
  readStaleTime,
  type ReadClass,
} from './readPolicy';

export type { ReadIdentity } from './readIdentity';

export type { ReadClass } from './readPolicy';
export type RefreshReason = 'user' | 'mutation' | 'event' | 'foreground';

export interface ReadResult<T> {
  readonly value: T;
  readonly validUntil?: number;
  readonly refreshAt?: number;
  readonly observedAt?: number;
  readonly readVersion?: number;
  readonly expiresAt?: number;
  readonly expectedRevision?: number;
  readonly activity?: 'pending';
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
      readonly message?: string;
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
  readonly initial?: ReadResult<T>;
  readonly onHidden?: () => void;
  readonly forgetOnDispose?: boolean;
  readonly read: (
    signal: AbortSignal,
    publish: (partial: T) => void,
    previous?: ReadResult<T>,
  ) => Promise<ReadResult<T>>;
}

export interface ReadSubscription<T> {
  getSnapshot(): ReadObservation<T>;
  refresh(reason: RefreshReason): void;
  dispose(): void;
}

export function useReadRuntime() {
  return queryReadRuntime(useResourceQueryClient()!);
}

interface RecoveryPlan {
  readonly next?: number;
  readonly cooldown: number;
  readonly failed?: boolean;
}

/** Share evidence and protocol deadlines while subscribers retain their view and receipt state. */
export function watchRecovery<T = never>(
  runtime: ReadRuntime,
  options: Pick<ReadDescriptor<null>, 'identity' | 'notBefore' | 'onHidden'>,
  read: (
    signal: AbortSignal,
    publish: (value: T) => void,
    previous?: T,
  ) => Promise<RecoveryPlan | undefined>,
  deliver?: (value: T) => void,
) {
  let delivered: { evidence: T } | undefined;
  return watchRead(
    runtime,
    {
      ...options,
      forgetOnDispose: true,
      resourceClass: 'conversation',
      activity: 'pending',
      enabled: true,
      read: async (signal, publish, previous): Promise<ReadResult<{ evidence: T } | undefined>> => {
        let latest = previous?.value;
        const plan = await read(
          signal,
          (evidence) => {
            signal.throwIfAborted();
            latest = { evidence };
            publish(latest);
          },
          latest?.evidence,
        );
        const now = Date.now();
        return {
          value: latest,
          recovery: plan
            ? {
                kind: 'pending',
                nextAt: plan.next === undefined ? undefined : now + plan.next,
                hintAt: now + plan.cooldown,
                retryAt: plan.failed ? now + plan.cooldown : undefined,
              }
            : { kind: 'settled' },
        };
      },
    },
    (observation) => {
      const value = observation.kind === 'ready' ? observation.result.value : undefined;
      if (value && value !== delivered) {
        delivered = value;
        deliver?.(value.evidence);
      }
    },
  );
}

interface Sample<T> {
  readonly result: ReadResult<T>;
  readonly unchanged: number;
  readonly activity: ReadDescriptor<T>['activity'];
}

function expired<T>(result: ReadResult<T>) {
  return (result.validUntil ?? Infinity) <= Date.now();
}

function describeError<T>(
  error: Error,
  updatedAt: number,
  previous?: ReadResult<T>,
  resourceClass?: ReadClass,
): Extract<ReadObservation<T>, { kind: 'error' }> {
  const httpStatus = error instanceof ApiError ? error.status : undefined;
  const transient =
    ((resourceClass === 'accessRequests' || resourceClass === 'lifecycle') &&
      httpStatus === undefined) ||
    error instanceof TransportError ||
    error instanceof TypeError ||
    (error instanceof ApiError && error.isRetryable);
  return {
    kind: 'error',
    httpStatus,
    message: error.message,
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
      ? describeError(
          current.error,
          current.errorUpdatedAt,
          current.data?.result,
          descriptor.resourceClass,
        )
      : undefined;
  };
  const recovery = () => state()?.data?.result.recovery;
  const floor = () => {
    const plan = recovery();
    const retryAt = plan?.kind === 'pending' ? plan.retryAt : undefined;
    return Math.max(descriptor.notBefore ?? 0, retryAt ?? 0, failure()?.retryAt ?? 0);
  };
  const denied = () => readIsDenied(failure()?.httpStatus);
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
        return descriptor.read(
          lifetime,
          (value) => {
            if (!lifetime.aborted && admitted()) {
              queryClient.setQueryData<Sample<T>>(queryKey, {
                result: { value },
                unchanged: 0,
                activity: descriptor.activity,
              });
            }
          },
          previous?.result,
        );
      });
      lifetime.throwIfAborted();
      if (!admitted() || expired(result)) throw new DOMException('Read unavailable', 'AbortError');
      const unchanged =
        descriptor.resourceClass !== 'conversation' &&
        previous?.activity === descriptor.activity &&
        previous.result.activity === result.activity &&
        JSON.stringify(previous.result.value) === JSON.stringify(result.value)
          ? previous.unchanged + 1
          : 0;
      return { result, unchanged, activity: descriptor.activity };
    },
    enabled: permitted,
    initialData: descriptor.initial && {
      result: descriptor.initial,
      unchanged: 0,
      activity: descriptor.activity,
    },
    retry: false as const,
    structuralSharing: descriptor.resourceClass !== 'conversation',
    retryOnMount: permitted(),
    staleTime: readStaleTime(descriptor.resourceClass),
    refetchOnWindowFocus: () =>
      permitted() &&
      recovery() === undefined &&
      (descriptor.resourceClass === 'authority' ||
      (state()?.data?.result.activity ?? descriptor.activity) !== 'idle'
        ? ('always' as const)
        : true),
    refetchOnReconnect: permitted,
    refetchOnMount: permitted,
    refetchIntervalInBackground: false as const,
    refetchInterval: () => {
      if (!admitted()) return false;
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
  return { options, authority, admitted, permitted, denied, settled, floor, recovery, failure };
}

export function watchRead<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  listener: (observation: ReadObservation<T>) => void,
): ReadSubscription<T> {
  const { options, authority, admitted, permitted, denied, settled, floor, recovery, failure } =
    readOptions(runtime, descriptor);
  const observer = new QueryObserver<Sample<T>, Error>(runtime.queryClient, options);
  const snapshot = (): ReadObservation<T> => {
    if (!descriptor.enabled || !authority.canRead()) return { kind: 'pending' };
    const current = observer.getCurrentResult();
    const error = failure();
    if (error) return error;
    return current.data && !expired(current.data.result)
      ? { kind: 'ready', result: current.data.result, refreshing: current.isFetching }
      : { kind: 'pending' };
  };
  let disposed = false;
  let pending: RefreshReason | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const runPending = () => {
    clearTimeout(timer);
    if (disposed || !admitted() || settled() || observer.getCurrentResult().isFetching) return;
    if (denied() && pending !== 'user') {
      pending = undefined;
      return;
    }
    const result = recovery();
    let hintAt = pending === 'event' && result?.kind === 'pending' ? result.hintAt : undefined;
    if (pending === 'event' && descriptor.resourceClass === 'accessRequests') {
      const current = observer.getCurrentResult();
      if (current.data) {
        const interval = readInterval(
          descriptor,
          { kind: 'ready', result: current.data.result, refreshing: false },
          current.data.unchanged,
        );
        if (interval !== false) hintAt = current.dataUpdatedAt + interval;
      }
    }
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
    if (
      pending === undefined &&
      !observer.getCurrentResult().isFetching &&
      recovery()?.kind === 'pending'
    )
      pending = 'event';
    if (pending === undefined && floor() > Date.now() && !denied()) pending = 'foreground';
    runPending();
  };
  const release = retainReadRuntime(runtime, wake, () => {
    clearTimeout(timer);
    descriptor.onHidden?.();
  });
  const unsubscribe = observer.subscribe(() => {
    if (!disposed) {
      const current = snapshot();
      listener(current);
      if (current.kind === 'error' && readIsDenied(current.httpStatus)) pending = undefined;
      if (pending === undefined && admitted() && floor() > Date.now() && !denied())
        pending = 'foreground';
      if (pending !== undefined && !observer.getCurrentResult().isFetching) {
        clearTimeout(timer);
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
      clearTimeout(timer);
      unsubscribe();
      if (
        descriptor.forgetOnDispose &&
        runtime.queryClient
          .getQueryCache()
          .find({ queryKey: options.queryKey, exact: true })
          ?.getObserversCount() === 0
      )
        runtime.queryClient.removeQueries({ queryKey: options.queryKey, exact: true });
      release();
    },
  };
}

export function useScheduledRead<T>(
  descriptor: ReadDescriptor<T>,
  scopedRuntime?: ReadRuntime,
): {
  readonly observation: ReadObservation<T>;
  readonly refresh: (reason: RefreshReason) => void;
  readonly readFresh: (signal?: AbortSignal) => Promise<ReadResult<T>>;
} {
  const localRuntime = useReadRuntime();
  const runtime = scopedRuntime ?? localRuntime;
  const authority = useResourceAuthority();
  const identity = JSON.stringify(descriptor.identity);
  const enabled = descriptor.enabled && (descriptor.identity[0] === null || authority.enabled);
  const currentRead = useRef({
    identity,
    enabled,
    read: descriptor.read,
    onHidden: descriptor.onHidden,
    initial: descriptor.initial,
  });
  useLayoutEffect(() => {
    currentRead.current = {
      identity,
      enabled,
      read: descriptor.read,
      onHidden: descriptor.onHidden,
      initial: descriptor.initial,
    };
  }, [identity, enabled, descriptor.read, descriptor.onHidden, descriptor.initial]);
  const subscription = useRef<ReadSubscription<T>>(undefined);
  const [current, setCurrent] = useState<{ identity: string; observation: ReadObservation<T> }>();
  useEffect(() => {
    if (!enabled) return;
    const stableDescriptor = {
      identity: JSON.parse(identity) as ReadIdentity,
      resourceClass: descriptor.resourceClass,
      activity: descriptor.activity,
      notBefore: descriptor.notBefore,
      initial: currentRead.current.initial,
      onHidden: () => {
        if (currentRead.current.identity === identity && currentRead.current.enabled)
          currentRead.current.onHidden?.();
      },
      enabled,
      forgetOnDispose: descriptor.forgetOnDispose,
      read: (signal: AbortSignal, publish: (value: T) => void, previous?: ReadResult<T>) => {
        const current = currentRead.current;
        if (current.identity !== identity || !current.enabled)
          throw new DOMException('Read unavailable', 'AbortError');
        return current.read(signal, publish, previous);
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
    descriptor.forgetOnDispose,
    descriptor.resourceClass,
    authority.session,
  ]);
  const refresh = useCallback((reason: RefreshReason) => subscription.current?.refresh(reason), []);
  return {
    readFresh: (signal) => readOnce(runtime, { ...descriptor, enabled }, signal),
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
