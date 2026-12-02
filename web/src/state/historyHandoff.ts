import { tabRecords } from './tabRecords';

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
  const stored = tabRecords.get(handoffPrefix + id);
  if (stored === null) return;
  let parsed: unknown;
  try {
    parsed = JSON.parse(stored);
  } catch {
    return;
  }
  if (!parsed || typeof parsed !== 'object' || !('state' in parsed) || !('destination' in parsed))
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
  tabRecords.write(handoffPrefix + id, JSON.stringify(snapshot));
}

export function clearHistoryHandoff(id: string): void {
  tabRecords.clear(handoffPrefix + id);
}
