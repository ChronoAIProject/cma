import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import { QueryObserver } from '@tanstack/react-query';
import { ApiError, raceWithAbortSignal } from '@cma/client';
import { expired, readOptions, ready, updateReadResult } from './readOptions';
import { useResourceAuthority, useResourceQueryClient } from './resourceQuery';
import {
  canObservePage,
  queryReadRuntime,
  retainReadRuntime,
  type ReadRuntime,
} from './readRuntime';
import type { ReadIdentity } from './readIdentity';
import { readDelayUntil, readInterval, type ReadClass } from './readPolicy';

export type { ReadClass } from './readPolicy';
export type { ReadIdentity } from './readIdentity';
export type RefreshReason = 'user' | 'mutation' | 'event' | 'foreground';

export interface ReadResult<T> {
  readonly value: T;
  readonly validUntil?: number;
  readonly refreshAt?: number;
  readonly observedAt?: number;
  readonly readVersion?: number;
  readonly readSession?: AbortSignal;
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
      readonly firstFailureWithinLease?: true;
      readonly superseded?: true;
      readonly retained?: ReadResult<T>;
    };

export interface ReadDescriptor<T> {
  readonly identity: ReadIdentity;
  readonly resourceClass: ReadClass;
  readonly activity: 'idle' | 'running' | 'pending';
  /** Per-observer activity, with an absolute monotonic deadline for an unresolved attempt. */
  readonly pendingActivity?: () => PendingReadActivity | undefined;
  readonly enabled: boolean;
  readonly notBefore?: number;
  readonly initial?: ReadResult<T>;
  readonly onHidden?: () => void;
  readonly forgetOnDispose?: boolean | (() => boolean);
  readonly refetchOnMount?: 'always';
  readonly read: (
    signal: AbortSignal,
    publish: (partial: T) => void,
    previous?: ReadResult<T>,
    refusal?: ApiError,
  ) => Promise<ReadResult<T>>;
  readonly userRetry?: {
    readonly read: ReadDescriptor<T>['read'];
    readonly cooldownMs: number;
  };
}

export interface PendingReadActivity {
  readonly expiresAt: number;
}

export interface ReadSubscription<T> {
  getSnapshot(): ReadObservation<T>;
  refresh(reason: RefreshReason): void;
  resume(): void;
  captureEvent(): () => void;
  dispose(): void;
}

export const useReadRuntime = () => queryReadRuntime(useResourceQueryClient()!);

/** Whether a person can see the page and it can reach the server. */
export function usePageObserved() {
  const runtime = useReadRuntime();
  const subscribe = useCallback(
    (notify: () => void) => retainReadRuntime(runtime, notify, notify),
    [runtime],
  );
  return useSyncExternalStore(subscribe, canObservePage);
}

interface RecoveryPlan {
  readonly next?: number;
  readonly cooldown: number;
  readonly failed?: boolean;
}

/** Share evidence and protocol deadlines while subscribers retain their view and receipt state. */
export function watchRecovery<T = never>(
  runtime: ReadRuntime,
  options: Pick<
    ReadDescriptor<null>,
    'identity' | 'notBefore' | 'onHidden' | 'forgetOnDispose' | 'refetchOnMount'
  >,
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

const retryRefusalsByQuery = new WeakMap<object, ApiError>();

export function watchRead<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  listener: (observation: ReadObservation<T>) => void,
): ReadSubscription<T> {
  let rechecking: ApiError | undefined;
  let userRetry = false;
  let nextUserRetryAt = 0;
  const {
    options,
    authority,
    admitted,
    permitted,
    denied,
    settled,
    floor,
    automaticFloor,
    recovery,
    failure,
    interval,
  } = readOptions(
    runtime,
    descriptor,
    () => rechecking,
    () => {
      const read = userRetry ? descriptor.userRetry?.read : undefined;
      userRetry = false;
      return read ?? descriptor.read;
    },
  );
  const lifetime = authority.signal;
  const observer = new QueryObserver(runtime.queryClient, options);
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
  let activity:
    { attempt: PendingReadActivity; startedAt: number; startedCount: number } | undefined;
  // A panel or focus change must not restart the existing healthy heartbeat.
  let normalCheck: { dataCount: number; errorCount: number; due: number } | undefined;
  const scheduleCadence = () => {
    if (!descriptor.pendingActivity || !permitted()) return;
    const { data, dataUpdatedAt, dataUpdateCount, errorUpdateCount } =
      observer.getCurrentQuery().state;
    const attempt = descriptor.pendingActivity();
    const now = performance.now();
    if (attempt && activity?.attempt !== attempt)
      activity = { attempt, startedAt: Date.now(), startedCount: dataUpdateCount };
    if (normalCheck?.dataCount !== dataUpdateCount || normalCheck.errorCount !== errorUpdateCount) {
      const normal = interval();
      normalCheck = {
        dataCount: dataUpdateCount,
        errorCount: errorUpdateCount,
        due: normal === false ? Infinity : Date.now() + normal,
      };
    }
    const normalDelay = readDelayUntil(normalCheck.due);
    if (attempt && activity && data && !data.result.activity && !failure()) {
      const unchanged = Math.min(data.unchanged, dataUpdateCount - activity.startedCount);
      const cadence = readInterval(
        { resourceClass: descriptor.resourceClass, activity: 'pending' },
        ready(data),
        unchanged,
      );
      if (cadence !== false) {
        const due = readDelayUntil(Math.max(dataUpdatedAt, activity.startedAt) + cadence);
        if (now + due < attempt.expiresAt && due < normalDelay) {
          timer = setTimeout(() => {
            if (descriptor.pendingActivity?.() === attempt && performance.now() < attempt.expiresAt)
              fetchCadence();
            else runPending();
          }, due);
          return;
        }
      }
    }
    if (normalCheck.due !== Infinity) timer = setTimeout(fetchCadence, normalDelay);
  };
  const fetchCadence = () => {
    if (!disposed && permitted() && !observer.getCurrentResult().isFetching)
      void observer.refetch({ cancelRefetch: false });
  };
  const runPending = () => {
    clearTimeout(timer);
    if (disposed || !admitted() || settled() || observer.getCurrentResult().isFetching) return;
    if (!pending) {
      scheduleCadence();
      return;
    }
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
    const retryAt = pending === 'user' ? floor() : automaticFloor();
    if (retryAt === false && pending === 'foreground') {
      pending = undefined;
      return;
    }
    const due = Math.max(hintAt ?? 0, retryAt === false ? floor() : retryAt);
    if (due > Date.now()) {
      timer = setTimeout(runPending, readDelayUntil(due));
      return;
    }
    const explicit = pending === 'user';
    rechecking = explicit ? denied() : undefined;
    pending = undefined;
    if (!permitted()) return;
    userRetry = explicit;
    if (rechecking) retryRefusalsByQuery.set(query, rechecking);
    void observer.refetch({ cancelRefetch: false }).finally(() => {
      if (explicit && descriptor.userRetry)
        nextUserRetryAt = performance.now() + descriptor.userRetry.cooldownMs;
      userRetry = false;
      retryRefusalsByQuery.delete(query);
      rechecking = undefined;
    });
  };
  const wake = () => {
    const plan = recovery();
    if (plan?.kind === 'pending' && plan.nextAt !== undefined && !fetching) pending ??= 'event';
    if (pending === undefined && (automaticFloor() || 0) > Date.now() && !denied())
      pending = 'foreground';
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
    if (current.kind === 'error' && denied()) pending = undefined;
    if (pending === undefined && admitted() && (automaticFloor() || 0) > Date.now() && !denied())
      pending = 'foreground';
    if (!started && (pending !== undefined || descriptor.pendingActivity)) {
      clearTimeout(timer);
      if (pending !== undefined) timer = setTimeout(runPending, 0);
      else scheduleCadence();
    }
  });
  listener(snapshot());
  if ((automaticFloor() || 0) > Date.now() && admitted() && !denied() && !settled()) {
    pending = 'foreground';
  }
  runPending();
  return {
    getSnapshot: snapshot,
    resume: wake,
    refresh: (reason) => {
      if (
        reason === 'user' &&
        descriptor.userRetry &&
        (performance.now() < nextUserRetryAt || observer.getCurrentResult().fetchStatus !== 'idle')
      )
        return;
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
        // A foreground pause can remove the last observer before the same owner returns.
        !(lifetime?.aborted && (denied() || floor() > Date.now())) &&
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
  readonly updateResult: (update: (current: ReadResult<T>) => ReadResult<T>) => void;
} {
  const localRuntime = useReadRuntime();
  const runtime = scopedRuntime ?? localRuntime;
  const authority = useResourceAuthority();
  const identity = JSON.stringify(descriptor.identity);
  const enabled = descriptor.enabled && (descriptor.identity[0] === null || authority.enabled);
  // Visibility and query callbacks can be delivered synchronously by external subscriptions.
  const committed = useRef({ descriptor, identity, enabled });
  useLayoutEffect(() => {
    committed.current = { descriptor, identity, enabled };
  });
  const subscription = useRef<ReadSubscription<T>>(undefined);
  const [current, setCurrent] = useState<{
    identity: string;
    lifetime?: AbortSignal;
    observation: ReadObservation<T>;
  }>();
  useEffect(() => {
    if (!enabled) return;
    const stableDescriptor = {
      ...committed.current.descriptor,
      identity: JSON.parse(identity) as ReadIdentity,
      onHidden: () => {
        const latest = committed.current;
        if (latest.identity === identity && latest.enabled) latest.descriptor.onHidden?.();
      },
      read: (...args: Parameters<ReadDescriptor<T>['read']>) => {
        const latest = committed.current;
        if (latest.identity !== identity || !latest.enabled)
          throw new DOMException('Read unavailable', 'AbortError');
        return latest.descriptor.read(...args);
      },
    };
    const active = watchRead(runtime, stableDescriptor, (observation) =>
      setCurrent({ identity, lifetime: authority.session, observation }),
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
    descriptor.refetchOnMount,
    descriptor.resourceClass,
    authority.session,
  ]);
  const refresh = useCallback((reason: RefreshReason) => subscription.current?.refresh(reason), []);
  return {
    readFresh: (signal) => readOnce(runtime, { ...descriptor, enabled }, signal),
    updateResult: (update) => {
      if (enabled && !authority.session?.aborted)
        updateReadResult(runtime, descriptor.identity, update);
    },
    observation:
      current?.identity === identity && current.lifetime === authority.session && enabled
        ? current.observation
        : { kind: 'pending' },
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
  const observer = new QueryObserver(queryClient, { ...options, enabled: false });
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
