import type { QueryState } from '@tanstack/react-query';
import { ApiError, raceWithAbortSignal } from '@cma/client';
import { classifyReadFailure, ReadRevisionBehind } from './readFailure';
import { scheduledReadKey, type ReadIdentity } from './readIdentity';
import {
  hierarchyFailureDelay,
  readDelayUntil,
  readInterval,
  readIsDenied,
  readStaleTime,
} from './readPolicy';
import {
  canObservePage,
  observesAccountLifecycle,
  readAuthority,
  type ReadRuntime,
} from './readRuntime';
import type { ReadDescriptor, ReadObservation, ReadResult } from './readScheduler';

interface Sample<T> {
  readonly result: ReadResult<T>;
  readonly unchanged: number;
  readonly activity: ReadDescriptor<T>['activity'];
}

const firstFailuresWithinLease = new WeakMap<Sample<unknown>, Error>();

export function ready<T>(sample: Sample<T>, refreshing = false): ReadObservation<T> {
  return { kind: 'ready', result: sample.result, refreshing };
}

export const expired = <T>(result: ReadResult<T>) => (result.validUntil ?? Infinity) <= Date.now();
function describeError<T>(
  state: QueryState<Sample<T>, Error> | undefined,
): Extract<ReadObservation<T>, { kind: 'error' }> | undefined {
  const error = state?.error;
  if (!error) return;
  const previous = state.data?.result;
  const httpStatus = error instanceof ApiError ? error.status : undefined;
  const transient = classifyReadFailure(error) === 'temporary';
  const superseded = error instanceof ReadRevisionBehind;
  const firstFailureWithinLease = state.data && firstFailuresWithinLease.get(state.data) === error;
  return {
    kind: 'error',
    httpStatus,
    message: error.message,
    transient,
    ...(firstFailureWithinLease && { firstFailureWithinLease: true }),
    ...(superseded && { superseded: true }),
    retryAt:
      error instanceof ApiError && error.retryAfterMs
        ? state.errorUpdatedAt + error.retryAfterMs
        : undefined,
    retained: (transient || superseded) && previous && !expired(previous) ? previous : undefined,
  };
}

export function updateReadResult<T>(
  runtime: ReadRuntime,
  identity: ReadIdentity,
  update: (current: ReadResult<T>) => ReadResult<T>,
) {
  if (!readAuthority(runtime, identity).canRead()) return;
  const query = runtime.queryClient.getQueryCache().find<Sample<T>, Error>({
    queryKey: scheduledReadKey(identity),
  });
  if (!query) return;
  const state = query.state;
  if (!state.data || (state.error && !describeError(state)?.retained)) return;
  const sample = state.data;
  if (expired(sample.result)) return;
  const result = update(sample.result);
  if (result === sample.result) return;

  // Cancel the pre-mutation read and keep the observation's freshness and retry deadline.
  void query.cancel({ revert: true });
  query.setState({ data: { ...sample, result }, dataUpdateCount: query.state.dataUpdateCount + 1 });
}

export function readOptions<T>(
  runtime: ReadRuntime,
  descriptor: ReadDescriptor<T>,
  recheck: () => ApiError | undefined,
  selectRead: () => ReadDescriptor<T>['read'] = () => descriptor.read,
) {
  const queryClient = runtime.queryClient;
  const queryKey = scheduledReadKey(descriptor.identity);
  const authority = readAuthority(runtime, descriptor.identity);
  const admitted = () => descriptor.enabled && authority.canRead() && canObservePage();
  const state = () => queryClient.getQueryState<Sample<T>, Error>(queryKey);
  const failure = () => describeError(state());
  const recovery = () => state()?.data?.result.recovery;
  const floor = () => {
    const plan = recovery();
    const retryAt = plan?.kind === 'pending' ? plan.retryAt : undefined;
    return Math.max(descriptor.notBefore ?? 0, retryAt ?? 0, failure()?.retryAt ?? 0);
  };
  const automaticFloor = () => {
    if (descriptor.resourceClass === 'hierarchy') {
      const current = state();
      const error = describeError(current);
      if (current && error) {
        // Resubscription, hints and foreground changes must keep the original failure deadline.
        const delay = hierarchyFailureDelay(error, current.errorUpdatedAt);
        return delay === false ? false : Math.max(floor(), current.errorUpdatedAt + delay);
      }
    }
    return floor();
  };
  const denied = () => {
    const error = state()?.error;
    return error instanceof ApiError && (readIsDenied(error.status) || error.status === 410)
      ? error
      : undefined;
  };
  const settled = () => recovery()?.kind === 'settled';
  const idleRecovery = () => {
    const plan = recovery();
    return plan?.kind === 'pending' && plan.nextAt === undefined;
  };
  const permitted = () =>
    admitted() && (recheck() || !denied()) && !settled() && floor() <= Date.now();
  const automaticPermitted = () => permitted() && (automaticFloor() || 0) <= Date.now();
  const interval = () => {
    if (!admitted() || denied()?.status === 410) return false;
    if (descriptor.resourceClass === 'hierarchy' && state()?.error) {
      const due = automaticFloor();
      return due === false || settled() ? false : readDelayUntil(due);
    }
    if (!permitted() && floor() > Date.now() && !denied() && !settled())
      return readDelayUntil(floor());
    const sample = state()?.data;
    const observation = failure() ?? (sample && ready(sample));
    return readInterval(descriptor, observation, sample?.unchanged ?? 0);
  };
  // The semantic identity already contains the authority epoch; its signal is a lifetime, not a cache dimension.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const options = {
    queryKey,
    queryFn: async ({ signal }: { signal: AbortSignal }): Promise<Sample<T>> => {
      const session = authority.signal;
      const lifetime = session ? AbortSignal.any([signal, session]) : signal;
      const previous = state()?.data;
      const read = selectRead();
      const startedAt = performance.now();
      const result = await raceWithAbortSignal(lifetime, () => {
        if (!permitted()) throw new DOMException('Read unavailable', 'AbortError');
        return read(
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
      }).catch((error: unknown) => {
        const current = state();
        if (previous && current?.data === previous && !lifetime.aborted) {
          // A read can time out at the lease boundary even though it started while the data was current.
          if (
            current.error === null &&
            startedAt < (previous.result.expiresAt ?? -Infinity) &&
            error instanceof Error &&
            classifyReadFailure(error) === 'temporary'
          )
            firstFailuresWithinLease.set(previous, error);
          else firstFailuresWithinLease.delete(previous);
        }
        throw error;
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
      return {
        result:
          descriptor.resourceClass === 'lifecycle' && result.readVersion !== undefined && session
            ? { ...result, readSession: session }
            : result,
        unchanged,
        activity: descriptor.activity,
      };
    },
    enabled: permitted,
    initialData: descriptor.initial && {
      result: descriptor.initial,
      unchanged: 0,
      activity: descriptor.activity,
    },
    retry: false as const,
    structuralSharing: descriptor.resourceClass !== 'conversation',
    retryOnMount: automaticPermitted(),
    staleTime: readStaleTime(descriptor.resourceClass),
    refetchOnWindowFocus: () =>
      automaticPermitted() &&
      !(authority.bootstrap && observesAccountLifecycle(runtime)) &&
      recovery() === undefined &&
      (descriptor.resourceClass === 'authority' ||
      (state()?.data?.result.activity ?? descriptor.activity) !== 'idle'
        ? ('always' as const)
        : true),
    refetchOnReconnect: () => !authority.bootstrap && automaticPermitted() && !idleRecovery(),
    refetchOnMount: () => automaticPermitted() && (descriptor.refetchOnMount ?? !idleRecovery()),
    refetchIntervalInBackground: false as const,
    // The watcher checks a bounded attempt again at dispatch, including after timer throttling.
    refetchInterval: descriptor.pendingActivity ? (false as const) : interval,
  };
  return {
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
  };
}
