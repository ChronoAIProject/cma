import { ApiError } from '@cma/client';
import { waitForRetryDeadline } from '../../data/authorizedRetry';
import { SessionReadRefusal } from '../../auth/retryMetadata';

/** Keep an opening read in place across temporary service refusals. */
export async function retryUnavailable<Value>(
  signal: AbortSignal,
  read: (retry: boolean) => Promise<Value>,
): Promise<Value> {
  for (let failures = 0; ; failures++) {
    signal.throwIfAborted();
    try {
      return await read(failures > 0);
    } catch (error) {
      if (
        !(error instanceof ApiError || error instanceof SessionReadRefusal) ||
        (error.status !== 429 && error.status !== 503) ||
        failures >= 2
      )
        throw error;
      await waitForRetryDeadline(readRetryDelay(error, failures + 1), signal);
    }
  }
}

export function serverRetryDelay(error: unknown): number | undefined {
  const value =
    error instanceof ApiError || error instanceof SessionReadRefusal
      ? error.retryAfterMs
      : undefined;
  return value !== undefined && Number.isSafeInteger(value) && value > 0 && value <= 2_147_483_647
    ? value
    : undefined;
}

/** A server deadline is a floor, including for focus/manual retry hints. */
export function readRetryDelay(error: unknown, failures: number, base = 1000): number {
  const backoff = Math.min(30_000, base * 2 ** Math.min(Math.max(0, failures - 1), 5));
  const server = serverRetryDelay(error);
  const floor = Math.max(backoff, server ?? 0);
  return Math.min(2_147_483_647, Math.ceil(floor + Math.random() * Math.min(floor / 4, 1000)));
}

export function retrySchedule(error: unknown, failures: number, base = 1000) {
  const delay = readRetryDelay(error, failures, base);
  return { next: delay, cooldown: delay, failed: true as const };
}

/** Retry callers retain their cadence unless a server floor or shared 429 applies. */
export function rateLimitDelay(error: unknown, fallback: number, failures = 1): number {
  return (error instanceof ApiError && error.status === 429) ||
    serverRetryDelay(error) !== undefined
    ? readRetryDelay(error, failures, fallback)
    : fallback;
}
