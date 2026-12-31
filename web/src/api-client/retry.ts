import { ApiError } from './errors.js';

/** The longest wait a browser timer can hold. */
export const MAX_RETRY_DELAY_MS = 2_147_483_647;

const maxDoublings = 5;
const policies = {
  read: { base: 1000, cap: 30_000 },
  account: { base: 3000, cap: 30_000 },
  usage: { base: 1000, cap: 30_000 },
  connect: { base: 2000, cap: 15_000 },
};

export type RetryPolicy = keyof typeof policies;

/** Accept only a whole, positive delay that a timer can hold. */
export function validRetryDelay(milliseconds: number | undefined): number | undefined {
  return milliseconds !== undefined &&
    Number.isSafeInteger(milliseconds) &&
    milliseconds > 0 &&
    milliseconds <= MAX_RETRY_DELAY_MS
    ? milliseconds
    : undefined;
}

/** The Retry-After delay of a service refusal, when it is usable. */
export function serverDelay(error: unknown): number | undefined {
  return error instanceof ApiError ? validRetryDelay(error.retryAfterMs) : undefined;
}

/** Add up to 10%, so clients given the same delay do not return together or early. */
export function jitteredRetryDelay(milliseconds: number): number {
  const base = Number.isFinite(milliseconds) ? Math.max(1000, milliseconds) : 1000;
  return Math.round(base * (1 + Math.random() * 0.1));
}

/**
 * How long to wait after the latest of `failures` consecutive failures. A server
 * delay is a floor: jitter and local backoff can lengthen it but never shorten it.
 */
export function retryDelay(
  error: unknown,
  failures: number,
  policy: RetryPolicy,
  base = policies[policy].base,
): number {
  const server = serverDelay(error);
  const doublings = Math.min(Math.max(0, failures - 1), maxDoublings);
  const backoff = Math.min(policies[policy].cap, base * 2 ** doublings);
  if (policy === 'usage')
    // A 429 throttles every usage view of a client, so its delay is spread as well.
    return error instanceof ApiError && error.status === 429
      ? jitteredRetryDelay(server ?? 60_000)
      : Math.max(server ?? 0, jitteredRetryDelay(backoff));
  const floor = Math.max(backoff, server ?? 0);
  const jitter = policy === 'read' ? Math.random() * Math.min(floor / 4, 1000) : 0;
  return Math.min(MAX_RETRY_DELAY_MS, Math.ceil(floor + jitter));
}

/** Rejects with the signal's reason once it aborts. */
export function waitForDelay(milliseconds: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted();
    const abort = () => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    const timer = setTimeout(
      () => {
        signal.removeEventListener('abort', abort);
        resolve();
      },
      Math.min(MAX_RETRY_DELAY_MS, Math.max(0, Math.ceil(milliseconds))),
    );
    signal.addEventListener('abort', abort, { once: true });
  });
}

/** Wait for a wall-clock deadline. */
export function waitUntil(at: number, signal: AbortSignal): Promise<void> {
  return waitForDelay(at - Date.now(), signal);
}
