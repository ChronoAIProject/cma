import { focusManager, type QueryClient } from '@tanstack/react-query';

interface RetryFloor {
  readonly retryAt: number;
  readonly failures: number;
  readonly httpStatus: number;
  readonly transient?: true;
}

// The retry deadline outlives individual observers. The store contains only
// retry metadata and is collected with its identity's QueryClient.
const floors = new WeakMap<QueryClient, Map<string, RetryFloor>>();

export function retryFloor(client: QueryClient, scope: string) {
  return floors.get(client)?.get(scope);
}

export function rememberRetryFloor(client: QueryClient, scope: string, floor: RetryFloor) {
  let entries = floors.get(client);
  if (!entries) {
    entries = new Map();
    floors.set(client, entries);
  }
  const now = Date.now();
  for (const [key, value] of entries) if (value.retryAt <= now) entries.delete(key);
  const current = entries.get(scope);
  const deadline = current && current.retryAt >= floor.retryAt ? current : floor;
  const merged = { ...deadline, failures: Math.max(current?.failures ?? 0, floor.failures) };
  entries.set(scope, merged);
  return merged.retryAt;
}

export function clearObservedRetryFloor(
  client: QueryClient,
  scope: string,
  observed: RetryFloor | undefined,
) {
  // A concurrent response can install a new obligation while this read is in flight.
  const entries = floors.get(client);
  if (observed && observed.retryAt <= Date.now() && entries?.get(scope) === observed)
    entries.delete(scope);
}

export function clearAuthorizedRetries(client: QueryClient) {
  floors.delete(client);
}

export async function waitForRetryFloor(client: QueryClient, scope: string, signal: AbortSignal) {
  signal.throwIfAborted();
  // Return the floor that governed the wait so settlement cannot clear a concurrent update.
  const observed = retryFloor(client, scope);
  const delay = (observed?.retryAt ?? 0) - Date.now();
  if (delay <= 0) return observed;
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', abort);
      resolve();
    }, delay);
    function abort() {
      clearTimeout(timer);
      reject(signal.reason);
    }
    signal.addEventListener('abort', abort, { once: true });
  });
  signal.throwIfAborted();
  // A poll queued in the foreground can reach its deadline after the page hides.
  if (!focusManager.isFocused()) {
    await new Promise<void>((resolve, reject) => {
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
    signal.throwIfAborted();
  }
  return observed;
}
