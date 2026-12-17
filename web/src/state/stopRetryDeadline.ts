import { tabStorage } from './persisted';

function storageKey(viewer: string, agent: string) {
  return `cma:stop-retry:${encodeURIComponent(viewer)}:${encodeURIComponent(agent)}`;
}

export function readStopRetryDeadline(viewer: string | undefined, agent: string) {
  if (!viewer) return;
  try {
    const deadline = Number(tabStorage().getItem(storageKey(viewer, agent)));
    const remaining = deadline - Date.now();
    if (Number.isSafeInteger(deadline) && remaining > 0 && remaining <= 2_147_483_647)
      return deadline;
  } catch {
    return undefined;
  }
}

export function saveStopRetryDeadline(
  viewer: string | undefined,
  agent: string,
  deadline: number | null | undefined,
) {
  if (!viewer) return;
  try {
    const storage = tabStorage();
    const key = storageKey(viewer, agent);
    if (deadline == null) storage.removeItem(key);
    else storage.setItem(key, String(deadline));
  } catch {
    // The mounted dialog still observes the deadline when tab storage is unavailable.
  }
}
