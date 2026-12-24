import { waitUntil, type ApiError } from '@cma/client';
import { focusManager, type QueryClient } from '@tanstack/react-query';
import { clearResourceRefusals } from './resourceRefusal';
import { createRetryDeadlines } from './retryDeadlines';

interface RetryFloor {
  readonly retryAt: number;
  readonly failures: number;
  readonly httpStatus: number;
  readonly transient?: true;
  /** The answer that stated the time, for the page to explain why it waits. */
  readonly stated?: ApiError;
}

// The retry deadline outlives individual observers. The store contains only
// retry metadata and is collected with its identity's QueryClient.
const floors = createRetryDeadlines<RetryFloor>();

export function retryFloor(client: QueryClient, scope: string) {
  return floors.get(client, scope);
}

export function rememberRetryFloor(client: QueryClient, scope: string, floor: RetryFloor) {
  return floors.extend(client, scope, floor).retryAt;
}

export function clearObservedRetryFloor(
  client: QueryClient,
  scope: string,
  observed: RetryFloor | undefined,
) {
  // A concurrent response can install a new obligation while this read is in flight.
  if (observed && observed.retryAt <= Date.now()) floors.clear(client, scope, observed);
}

export function clearAuthorizedRetries(client: QueryClient) {
  floors.reset(client);
  clearResourceRefusals(client);
}

export async function waitForRetryFloor(client: QueryClient, scope: string, signal: AbortSignal) {
  for (;;) {
    signal.throwIfAborted();
    // Return the current floor so settlement can clear only the one this read observed.
    const observed = retryFloor(client, scope);
    if (!observed || observed.retryAt <= Date.now()) return observed;
    await waitUntil(observed.retryAt, signal);
    // A queued poll can reach its deadline after the page hides. Recheck the
    // floor after returning to the foreground because it may have changed.
    if (!focusManager.isFocused()) await waitForRetryFocus(signal);
  }
}

export function waitForRetryFocus(signal: AbortSignal) {
  signal.throwIfAborted();
  return new Promise<void>((resolve, reject) => {
    const unsubscribe = focusManager.subscribe((focused) => {
      if (!focused) return;
      unsubscribe();
      signal.removeEventListener('abort', abort);
      resolve();
    });
    function abort() {
      unsubscribe();
      reject(signal.reason);
    }
    signal.addEventListener('abort', abort, { once: true });
  });
}
