import { browserStorage } from './persisted';

const prefix = 'cma:first-task-failure:';
const maxMarkers = 128;

function key(owner: string, agentId: string, attempt: string) {
  return prefix + JSON.stringify([owner, agentId, attempt]);
}

export function firstTaskFailureDismissed(owner: string, agentId: string, attempt: string) {
  try {
    const storage = browserStorage();
    if (Number(storage.getItem(key(owner, agentId, attempt))) > 0) return true;
    const previous = storage.getItem(prefix + JSON.stringify([owner, agentId]));
    if (previous === null) return false;
    const record: unknown = JSON.parse(previous);
    return Array.isArray(record) && record.length === 2 && record[1] === attempt;
  } catch {
    return false;
  }
}

export function rememberFirstTaskFailureDismissal(owner: string, agentId: string, attempt: string) {
  try {
    const storage = browserStorage();
    const marker = key(owner, agentId, attempt);
    storage.setItem(marker, String(Date.now()));
    const previous = Array.from({ length: storage.length }, (_, index) =>
      storage.key(index),
    ).filter(
      (entry): entry is string => entry !== null && entry !== marker && entry.startsWith(prefix),
    );
    if (previous.length >= maxMarkers) {
      const age = (entry: string) => Number(storage.getItem(entry)) || 0;
      previous.sort((a, b) => age(b) - age(a) || a.localeCompare(b));
      for (const entry of previous.slice(maxMarkers - 1)) storage.removeItem(entry);
    }
  } catch {
    // The current view can still dismiss the notice.
  }
}
