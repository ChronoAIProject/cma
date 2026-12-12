import { useCallback, useEffect, useEffectEvent, useRef, useState } from 'react';
import { focusManager, QueryObserver, type QueryState } from '@tanstack/react-query';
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

export type { ReadClass } from './readPolicy';
export type { ReadIdentity } from './readIdentity';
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
  | { readonly kind: 'pending'; readonly rechecking?: ApiError }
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
  readonly forgetOnDispose?: boolean | (() => boolean);
  readonly read: (
    signal: AbortSignal,
    publish: (partial: T) => void,
    previous?: ReadResult<T>,
    refusal?: ApiError,
  ) => Promise<ReadResult<T>>;
}

export interface ReadSubscription<T> {
  getSnapshot(): ReadObservation<T>;
  refresh(reason: RefreshReason): void;
  resume(): void;
  captureEvent(): () => void;
  dispose(): void;
}

export const useReadRuntime = () => queryReadRuntime(useResourceQueryClient()!);

interface RecoveryPlan {
  readonly next?: number;
  readonly cooldown: number;
  readonly failed?: boolean;
}

/** Share evidence and protocol deadlines while subscribers retain their view and receipt state. */
export function watchRecovery<T = never>(
  runtime: ReadRuntime,
  options: Pick<ReadDescriptor<null>, 'identity' | 'notBefore' | 'onHidden' | 'forgetOnDispose'>,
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
      forgetOnDispose: true,
      ...options,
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

function ready<T>(sample: Sample<T>, refreshing = false): ReadObservation<T> {
  return { kind: 'ready', result: sample.result, refreshing };
}

const expired = <T>(result: ReadResult<T>) => (result.validUntil ?? Infinity) <= Date.now();
const retryRefusalsByQuery = new WeakMap<object, ApiError>();

function describeError<T>(
  state: QueryState<Sample<T>, Error> | undefined,
  resourceClass: ReadClass,
): Extract<ReadObservation<T>, { kind: 'error' }> | undefined {
  const error = state?.error;
  if (!error) return;
  const previous = state.data?.result;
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
      error instanceof ApiError && error.retryAfterMs
        ? state.errorUpdatedAt + error.retryAfterMs
        : undefined,
    retained: transient && previous && !expired(previous) ? previous : undefined,
  };
}

function readOptions<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  recheck: () => ApiError | undefined,
) {
  const queryClient = runtime.queryClient;
  const queryKey = scheduledReadKey(descriptor.identity);
  const authority = readAuthority(runtime, descriptor.identity);
  const admitted = () =>
    descriptor.enabled && authority.canRead() && focusManager.isFocused() && !document.hidden;
  const state = () => queryClient.getQueryState<Sample<T>, Error>(queryKey);
  const failure = () => describeError(state(), descriptor.resourceClass);
  const recovery = () => state()?.data?.result.recovery;
  const floor = () => {
    const plan = recovery();
    const retryAt = plan?.kind === 'pending' ? plan.retryAt : undefined;
    return Math.max(descriptor.notBefore ?? 0, retryAt ?? 0, failure()?.retryAt ?? 0);
  };
  const denied = () => {
    const error = state()?.error;
    return error instanceof ApiError && readIsDenied(error.status) ? error : undefined;
  };
  const settled = () => recovery()?.kind === 'settled';
  const permitted = () =>
    admitted() && (recheck() || !denied()) && !settled() && floor() <= Date.now();
  // The semantic identity already contains the authority epoch; its signal is a lifetime, not a cache dimension.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const options = {
    queryKey,
    queryFn: async ({ signal }: { signal: AbortSignal }): Promise<Sample<T>> => {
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
          recheck(),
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
    refetchOnReconnect: () => !authority.bootstrap && permitted(),
    refetchOnMount: permitted,
    refetchIntervalInBackground: false as const,
    refetchInterval: () => {
      if (!admitted()) return false;
      const current = state();
      if (!permitted() && floor() > Date.now() && !denied() && !settled())
        return readDelayUntil(floor());
      const sample = current?.data;
      const observation = failure() ?? (sample && ready(sample));
      return readInterval(descriptor, observation, sample?.unchanged ?? 0);
    },
  };
  return { options, authority, admitted, permitted, denied, settled, floor, recovery, failure };
}

export function watchRead<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  listener: (observation: ReadObservation<T>) => void,
): ReadSubscription<T> {
  let rechecking: ApiError | undefined;
  const { options, authority, admitted, permitted, denied, settled, floor, recovery, failure } =
    readOptions(runtime, descriptor, () => rechecking);
  const observer = new QueryObserver<Sample<T>, Error>(runtime.queryClient, options);
  const snapshot = (): ReadObservation<T> => {
    if (!descriptor.enabled || !authority.canRead()) return { kind: 'pending' };
    const current = observer.getCurrentResult();
    const refusal = current.isFetching && retryRefusalsByQuery.get(observer.getCurrentQuery());
    if (refusal) return { kind: 'pending', rechecking: refusal };
    const error = failure();
    if (error) return error;
    return current.data && !expired(current.data.result)
      ? ready(current.data, current.isFetching)
      : { kind: 'pending' };
  };
  let disposed = false;
  let pending: RefreshReason | undefined;
  let fetching = observer.getCurrentResult().isFetching;
  let continuingRecovery = fetching && recovery()?.kind === 'pending';
  let eventRevision = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const runPending = () => {
    clearTimeout(timer);
    if (!pending || disposed || !admitted() || settled() || observer.getCurrentResult().isFetching)
      return;
    if (denied() && pending !== 'user') {
      pending = undefined;
      return;
    }
    const query = observer.getCurrentQuery();
    const { data, dataUpdatedAt } = query.state;
    const result = recovery();
    let hintAt = pending === 'event' && result?.kind === 'pending' ? result.hintAt : undefined;
    if (pending === 'event' && descriptor.resourceClass === 'accessRequests' && data) {
      const interval = readInterval(descriptor, ready(data), data.unchanged);
      if (interval !== false) hintAt = dataUpdatedAt + interval;
    }
    const due = Math.max(hintAt ?? 0, floor());
    if (due > Date.now()) {
      timer = setTimeout(runPending, readDelayUntil(due));
      return;
    }
    rechecking = pending === 'user' ? denied() : undefined;
    pending = undefined;
    if (!permitted()) return;
    if (rechecking) retryRefusalsByQuery.set(query, rechecking);
    void observer.refetch({ cancelRefetch: false }).finally(() => {
      retryRefusalsByQuery.delete(query);
      rechecking = undefined;
    });
  };
  const wake = () => {
    const plan = recovery();
    if (plan?.kind === 'pending' && plan.nextAt !== undefined && !fetching) pending ??= 'event';
    if (pending === undefined && floor() > Date.now() && !denied()) pending = 'foreground';
    runPending();
    observer.setOptions(options);
  };
  const release = retainReadRuntime(runtime, wake, () => {
    clearTimeout(timer);
    if (fetching && continuingRecovery) pending ??= 'foreground';
    descriptor.onHidden?.();
  });
  const unsubscribe = observer.subscribe(() => {
    if (disposed) return;
    const started = observer.getCurrentResult().isFetching;
    if (started && !fetching) {
      continuingRecovery = recovery()?.kind === 'pending';
      if ((pending === 'event' || pending === 'foreground') && admitted()) pending = undefined;
    }
    fetching = started;
    const current = snapshot();
    listener(current);
    if (current.kind === 'error' && readIsDenied(current.httpStatus)) pending = undefined;
    if (pending === undefined && admitted() && floor() > Date.now() && !denied())
      pending = 'foreground';
    if (pending !== undefined && !started) {
      clearTimeout(timer);
      timer = setTimeout(runPending, 0);
    }
  });
  listener(snapshot());
  if (floor() > Date.now() && admitted() && !denied() && !settled()) {
    pending = 'foreground';
    runPending();
  }
  return {
    getSnapshot: snapshot,
    resume: wake,
    refresh: (reason) => {
      if (reason === 'event') eventRevision += 1;
      if (pending === undefined || reason !== 'event') pending = reason;
      runPending();
    },
    captureEvent() {
      const revision = eventRevision;
      return () => {
        if (pending === 'event' && revision === eventRevision) pending = undefined;
      };
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      clearTimeout(timer);
      unsubscribe();
      const { forgetOnDispose } = descriptor;
      const query = observer.getCurrentQuery();
      if (
        (typeof forgetOnDispose === 'function' ? forgetOnDispose() : forgetOnDispose) &&
        query.getObserversCount() === 0
      )
        runtime.queryClient.getQueryCache().remove(query);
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
  const readCurrent = useEffectEvent(
    (scope: string, ...args: Parameters<ReadDescriptor<T>['read']>) => {
      if (scope !== identity || !enabled) throw new DOMException('Read unavailable', 'AbortError');
      return descriptor.read(...args);
    },
  );
  const pause = useEffectEvent((scope: string) => {
    if (scope === identity && enabled) descriptor.onHidden?.();
  });
  const currentDescriptor = useEffectEvent(() => descriptor);
  const subscription = useRef<ReadSubscription<T>>(undefined);
  const [current, setCurrent] = useState<{ identity: string; observation: ReadObservation<T> }>();
  useEffect(() => {
    if (!enabled) return;
    const stableDescriptor = {
      ...currentDescriptor(),
      identity: JSON.parse(identity) as ReadIdentity,
      onHidden: () => pause(identity),
      read: (...args: Parameters<ReadDescriptor<T>['read']>) => readCurrent(identity, ...args),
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
  recheck = false,
  freshAfter = Infinity,
): Promise<ReadResult<T>> {
  let refusal: ApiError | undefined;
  const { options, admitted, permitted, denied } = readOptions(runtime, descriptor, () => refusal);
  signal?.throwIfAborted();
  const deniedRead = denied();
  if (admitted() && deniedRead && !recheck) throw deniedRead;
  if (recheck) refusal = deniedRead;
  if (!permitted()) throw new DOMException('Read unavailable', 'AbortError');
  const queryClient = runtime.queryClient;
  const observer = new QueryObserver<Sample<T>, Error>(queryClient, { ...options, enabled: false });
  const query = observer.getCurrentQuery();
  const { fetchStatus, dataUpdatedAt } = query.state;
  const staleTime = fetchStatus === 'idle' && dataUpdatedAt > freshAfter ? options.staleTime : 0;
  const unsubscribe = observer.subscribe(() => {});
  signal?.addEventListener('abort', unsubscribe, { once: true });
  const release = retainReadRuntime(runtime);
  try {
    const load = () => {
      const stale = query.isStaleByTime(staleTime);
      const request = queryClient.fetchQuery({ ...options, staleTime });
      // Query can restore cached data on cancellation. The fetch itself must also succeed.
      return stale ? Promise.all([request, query.promise]).then(([sample]) => sample) : request;
    };
    const sample = await (signal ? raceWithAbortSignal(signal, load) : load());
    signal?.throwIfAborted();
    if (!admitted() || expired(sample.result))
      throw new DOMException('Read unavailable', 'AbortError');
    return sample.result;
  } finally {
    signal?.removeEventListener('abort', unsubscribe);
    unsubscribe();
    release();
  }
}
