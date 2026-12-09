import { tabStorage } from './persisted';
import { matchesTabRecoveryScope, tabRecoveryScope } from './recoveryScope';

const handoffPrefix = 'cma.history-document.';

interface HistoryHandoff {
  readonly state: Record<string, unknown> | null;
  readonly destination: string;
}

export function isRetainableHistoryState(value: unknown, seen = new Set<object>()): boolean {
  if (value === null || ['string', 'boolean'].includes(typeof value)) return true;
  if (typeof value === 'number') return Number.isFinite(value);
  if (typeof value !== 'object' || seen.has(value)) return false;
  if (!Array.isArray(value) && Object.getPrototypeOf(value) !== Object.prototype) return false;
  seen.add(value);
  return Object.values(value).every((child) => isRetainableHistoryState(child, seen));
}

export function readHistoryHandoff(id: string): HistoryHandoff | undefined {
  let parsed: unknown;
  try {
    const stored = tabStorage().getItem(handoffPrefix + id);
    if (stored === null) return;
    parsed = JSON.parse(stored);
  } catch {
    return;
  }
  if (
    !parsed ||
    typeof parsed !== 'object' ||
    !('state' in parsed) ||
    !('destination' in parsed) ||
    !('scope' in parsed) ||
    !matchesTabRecoveryScope(parsed.scope)
  )
    return;
  const { state, destination } = parsed;
  if (
    (state !== null && (typeof state !== 'object' || Array.isArray(state))) ||
    !isRetainableHistoryState(state) ||
    typeof destination !== 'string'
  )
    return;
  return { state: state as HistoryHandoff['state'], destination };
}

export function saveHistoryHandoff(id: string, snapshot: HistoryHandoff): void {
  const scope = tabRecoveryScope();
  if (!scope) throw new Error('History recovery scope is unavailable.');
  tabStorage().setItem(handoffPrefix + id, JSON.stringify({ ...snapshot, scope }));
}

export function clearHistoryHandoff(id: string): void {
  tabStorage().removeItem(handoffPrefix + id);
}
