import type { ReadClass, ReadDescriptor, ReadObservation } from './readScheduler';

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

export function readInterval<T>(
  descriptor: Pick<ReadDescriptor<T>, 'resourceClass' | 'activity'>,
  observation: ReadObservation<T> | undefined,
  unchanged: number,
): number | false {
  if (observation?.kind === 'error') {
    if ([401, 403, 404].includes(observation.httpStatus ?? 0)) return false;
    if (observation.retryAt !== undefined) return Math.max(1, observation.retryAt - Date.now());
    if (!observation.transient && descriptor.activity === 'idle') return false;
    if (descriptor.activity !== 'idle') return 5000;
  }
  const active = descriptor.activity !== 'idle';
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
  if (active && interval === 2 * second) interval = [2, 5, 15][Math.min(unchanged, 2)]! * second;
  if (observation?.kind === 'ready') {
    const { validUntil, refreshAt } = observation.result;
    const next = Math.min(validUntil ?? Infinity, refreshAt ?? Infinity) - Date.now();
    if (next < Infinity) interval = Math.max(1, Math.min(interval || Infinity, next));
  }
  return interval;
}
