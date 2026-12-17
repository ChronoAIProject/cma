import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { browserStorage } from './persisted';

const prefix = 'cma:first-task-failure:';

function key(owner: string, agentId: string) {
  return prefix + JSON.stringify([owner, agentId]);
}

function stamp(storage: Storage, attempt: string) {
  return JSON.stringify([storage.getItem(SIGN_OUT_NOTICE_KEY), attempt]);
}

export function firstTaskFailureDismissed(owner: string, agentId: string, attempt: string) {
  try {
    const storage = browserStorage();
    return storage.getItem(key(owner, agentId)) === stamp(storage, attempt);
  } catch {
    return false;
  }
}

export function rememberFirstTaskFailureDismissal(owner: string, agentId: string, attempt: string) {
  try {
    const storage = browserStorage();
    storage.setItem(key(owner, agentId), stamp(storage, attempt));
  } catch {
    // The current view can still dismiss the notice.
  }
}

export function clearFirstTaskFailureDismissals() {
  try {
    const storage = browserStorage();
    for (let index = storage.length - 1; index >= 0; index--) {
      const name = storage.key(index);
      if (name?.startsWith(prefix)) storage.removeItem(name);
    }
  } catch {
    // The next sign-out generation invalidates any remaining records.
  }
}
