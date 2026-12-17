import { browserStorage } from './persisted';

const prefix = 'cma:first-task-failure:';

function key(owner: string, agentId: string, attempt: string) {
  return prefix + JSON.stringify([owner, agentId, attempt]);
}

export function firstTaskFailureDismissed(owner: string, agentId: string, attempt: string) {
  try {
    const storage = browserStorage();
    if (storage.getItem(key(owner, agentId, attempt)) === '1') return true;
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
    browserStorage().setItem(key(owner, agentId, attempt), '1');
  } catch {
    // The current view can still dismiss the notice.
  }
}
