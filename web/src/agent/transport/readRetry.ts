import { ApiError, retryDelay, serverDelay } from '@cma/client';

export function retrySchedule(error: unknown, failures: number, base?: number) {
  const delay = retryDelay(error, failures, 'read', base);
  return { next: delay, cooldown: delay, failed: true as const };
}

/** Retry callers retain their cadence unless a server floor or shared 429 applies. */
export function rateLimitDelay(error: unknown, fallback: number, failures = 1): number {
  return (error instanceof ApiError && error.status === 429) || serverDelay(error) !== undefined
    ? retryDelay(error, failures, 'read', fallback)
    : fallback;
}
