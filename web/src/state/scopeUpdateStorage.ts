import { tabStorage } from './persisted';
import { validAccessServices } from '../agent/accessRequests';

export interface ScopeObservation {
  readonly revision: number;
  readonly services: readonly string[];
}

export interface ScopeUpdateIntent {
  readonly key: string;
  readonly services: readonly string[];
  readonly expectedServices: readonly string[];
  readonly observation?: ScopeObservation;
  readonly requestId?: string;
}
function storageKey(owner: string, agent: string) {
  return `cma:scope-update:${JSON.stringify([location.origin, owner, agent])}`;
}
export function loadScopeUpdate(owner: string | undefined, agent: string) {
  if (!owner) return {};
  try {
    const raw = tabStorage().getItem(storageKey(owner, agent));
    if (raw === null) return {};
    const saved = JSON.parse(raw) as { version?: number; intent?: ScopeUpdateIntent };
    const intent = saved.intent;
    if (
      saved.version !== 1 ||
      !intent ||
      typeof intent.key !== 'string' ||
      !/^[a-zA-Z0-9-]{1,200}$/.test(intent.key) ||
      !validAccessServices(intent.services) ||
      !validAccessServices(intent.expectedServices) ||
      (intent.observation !== undefined &&
        (!intent.observation ||
          !Number.isSafeInteger(intent.observation.revision) ||
          intent.observation.revision < 0 ||
          !validAccessServices(intent.observation.services))) ||
      (intent.requestId !== undefined &&
        (!intent.requestId || typeof intent.requestId !== 'string'))
    )
      throw new Error();
    return { intent };
  } catch {
    return {
      error:
        'The saved scope update could not be read. Restore browser session storage before continuing.',
    };
  }
}
export function saveScopeUpdate(owner: string, agent: string, intent?: ScopeUpdateIntent) {
  const key = storageKey(owner, agent);
  if (intent) tabStorage().setItem(key, JSON.stringify({ version: 1, intent }));
  else tabStorage().removeItem(key);
}
