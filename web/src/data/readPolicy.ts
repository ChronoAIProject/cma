import type { ReadDescriptor, ReadObservation } from './readScheduler';

const second = 1000;
export const lifecycleReadRetryMs = 5 * second;
const stale = {
  authority: 30 * second,
  lifecycle: 60 * second,
  operation: 2 * second,
  accessRequests: 60 * second,
  conversation: Infinity,
  membership: 60 * second,
  hierarchy: 60 * second,
  detail: 120 * second,
  facts: 300 * second,
  usage: Infinity,
  report: Infinity,
  document: Infinity,
  browser: Infinity,
};

export type ReadClass = keyof typeof stale;

export function readStaleTime(resourceClass: ReadClass): number {
  return stale[resourceClass];
}

export function readIsDenied(status: number | undefined): boolean {
  return status === 401 || status === 403 || status === 404;
}

export function readDelayUntil(at: number): number {
  return Math.max(1, Math.min(2_147_483_647, at - Date.now()));
}

export function hierarchyFailureDelay(
  failure: { transient?: boolean; httpStatus?: number; retryAt?: number },
  now: number,
): number | false {
  if (!failure.transient || readIsDenied(failure.httpStatus)) return false;
  return Math.max(30_000, (failure.retryAt ?? now) - now);
}

export function readInterval<T>(
  descriptor: Pick<ReadDescriptor<T>, 'resourceClass' | 'activity'>,
  observation: ReadObservation<T> | undefined,
  unchanged: number,
): number | false {
  const last =
    observation?.kind === 'ready'
      ? observation.result
      : observation?.kind === 'error'
        ? observation.retained
        : undefined;
  const activity = last?.activity ?? descriptor.activity;
  if (observation?.kind === 'error') {
    if (descriptor.resourceClass === 'hierarchy')
      return hierarchyFailureDelay(observation, Date.now());
    if (readIsDenied(observation.httpStatus)) return false;
    if (observation.retryAt !== undefined) return readDelayUntil(observation.retryAt);
    if (descriptor.resourceClass === 'lifecycle') return lifecycleReadRetryMs;
    if (!observation.transient && activity === 'idle') return false;
    if (activity !== 'idle') return 5000;
  }
  const { resourceClass } = descriptor;
  let interval: number | false = false;
  if (resourceClass === 'authority') interval = stale.authority;
  else if (activity !== 'idle' && resourceClass !== 'conversation') {
    interval =
      resourceClass === 'accessRequests' && activity === 'pending'
        ? 2 * second
        : [2, 5, 15][Math.min(unchanged, 2)]! * second;
  } else if (resourceClass === 'lifecycle' || resourceClass === 'accessRequests')
    interval = stale[resourceClass];
  if (observation?.kind === 'ready') {
    const { validUntil, refreshAt, recovery } = observation.result;
    if (recovery?.kind === 'settled') return false;
    if (recovery?.kind === 'pending') {
      return recovery.nextAt === undefined ? false : readDelayUntil(recovery.nextAt);
    }
    const next = Math.min(validUntil ?? Infinity, refreshAt ?? Infinity);
    if (next < Infinity) interval = Math.min(interval || Infinity, readDelayUntil(next));
  }
  return interval;
}
