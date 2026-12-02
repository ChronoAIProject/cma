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

export function rememberRetryFloor(client: QueryClient, scope: string, floor?: RetryFloor) {
  let entries = floors.get(client);
  if (!floor) {
    entries?.delete(scope);
    return;
  }
  if (!entries) {
    entries = new Map();
    floors.set(client, entries);
  }
  const now = Date.now();
  for (const [key, value] of entries) if (value.retryAt <= now) entries.delete(key);
  entries.set(scope, floor);
}

export function clearAuthorizedRetries(client: QueryClient) {
  floors.delete(client);
}

export async function waitForRetryFloor(client: QueryClient, scope: string, signal: AbortSignal) {
  signal.throwIfAborted();
  const delay = (retryFloor(client, scope)?.retryAt ?? 0) - Date.now();
  if (delay <= 0) return;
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
}
