import type { ReadDescriptor, ReadObservation } from './readScheduler';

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

const second = 1000;
const stale: Record<ReadClass, number> = {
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

export function readStaleTime(resourceClass: ReadClass): number {
  return stale[resourceClass];
}

export function readIsDenied(status: number | undefined): boolean {
  return status === 401 || status === 403 || status === 404;
}

export function readDelayUntil(at: number): number {
  return Math.max(1, Math.min(2_147_483_647, at - Date.now()));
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
    if (readIsDenied(observation.httpStatus)) return false;
    if (observation.retryAt !== undefined) return readDelayUntil(observation.retryAt);
    if (descriptor.resourceClass === 'lifecycle') return 5000;
    if (!observation.transient && activity === 'idle') return false;
    if (activity !== 'idle') return 5000;
  }
  const active = activity !== 'idle';
  let interval =
    descriptor.resourceClass === 'authority'
      ? 30 * second
      : descriptor.resourceClass === 'lifecycle'
        ? (active ? 2 : 60) * second
        : descriptor.resourceClass === 'accessRequests'
          ? (active ? 2 : 60) * second
          : active && descriptor.resourceClass !== 'conversation'
            ? 2 * second
            : false;
  if (
    active &&
    interval === 2 * second &&
    !(descriptor.resourceClass === 'accessRequests' && activity === 'pending')
  )
    interval = [2, 5, 15][Math.min(unchanged, 2)]! * second;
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
