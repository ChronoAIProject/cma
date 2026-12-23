import { tabStorage } from './persisted';

export interface StopRetryState {
  readonly retryAt?: number | null;
  readonly uncertainKey?: string;
}

function storageKey(viewer: string, agent: string) {
  return `cma:stop-retry:${encodeURIComponent(viewer)}:${encodeURIComponent(agent)}`;
}

export function readStopRetryState(viewer: string | undefined, agent: string): StopRetryState {
  if (!viewer) return {};
  try {
    const stored = JSON.parse(tabStorage().getItem(storageKey(viewer, agent)) ?? 'null');
    const deadline = typeof stored === 'number' ? stored : stored?.retryAt;
    const remaining = deadline - Date.now();
    return {
      retryAt:
        Number.isSafeInteger(deadline) && remaining > 0 && remaining <= 2_147_483_647
          ? deadline
          : undefined,
      uncertainKey: typeof stored?.uncertainKey === 'string' ? stored.uncertainKey : undefined,
    };
  } catch {
    return {};
  }
}

export function saveStopRetryState(
  viewer: string | undefined,
  agent: string,
  state: StopRetryState,
) {
  if (!viewer) return;
  try {
    const storage = tabStorage();
    const key = storageKey(viewer, agent);
    if (state.retryAt != null || state.uncertainKey !== undefined)
      storage.setItem(key, JSON.stringify(state));
    else storage.removeItem(key);
  } catch {
    // The mounted dialog still observes the deadline when tab storage is unavailable.
  }
}
