import { isRetainableHistoryState } from '../state/historyHandoff';
import { matchesTabRecoveryScope, tabRecoveryScope } from '../state/recoveryScope';
import { readInventoryStatus, type InventoryStatus } from './inventoryStatus';

export interface InventorySelection {
  readonly status: InventoryStatus;
  readonly origin: string;
  readonly channel: string;
  readonly cursors: readonly string[];
}

type InventoryOwner = { readonly owner: string; readonly signOutNotice: string | null };
type InventoryEntry = string;
type InventoryArrival = {
  readonly sequence: number;
  readonly entry: InventoryEntry | undefined;
  active: boolean;
};
const arrivals = new WeakMap<object, InventoryArrival>();
let arrivalSequence = 0;

export function inventoryOwner(
  subject: string | undefined,
  scope = tabRecoveryScope(),
): InventoryOwner | undefined {
  if (subject && scope?.owner === subject)
    return { owner: subject, signOutNotice: scope.signOutNotice };
}

const encoder = new TextEncoder();

export function isInventoryContinuation(value: unknown, previous?: string): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    !/^\p{White_Space}|\p{White_Space}$/u.test(value) &&
    !/[\uD800-\uDFFF]/u.test(value) &&
    encoder.encode(value).length <= 256 &&
    (previous === undefined || previous < value)
  );
}

function readCursors(value: unknown): readonly string[] {
  if (!Array.isArray(value)) return [];
  const cursors: string[] = [];
  for (const cursor of value) {
    if (!isInventoryContinuation(cursor, cursors.at(-1))) return [];
    cursors.push(cursor);
  }
  return cursors;
}

export function readInventoryVisit(value: unknown, path: string, scope: InventoryOwner) {
  if (
    !value ||
    typeof value !== 'object' ||
    !('version' in value) ||
    value.version !== 1 ||
    !('path' in value) ||
    value.path !== path ||
    !('scope' in value) ||
    !value.scope ||
    typeof value.scope !== 'object' ||
    !('owner' in value.scope) ||
    value.scope.owner !== scope.owner ||
    !matchesTabRecoveryScope(value.scope) ||
    !('status' in value) ||
    !('origin' in value) ||
    typeof value.origin !== 'string' ||
    !('channel' in value) ||
    typeof value.channel !== 'string'
  )
    return;
  const status = value.status === 'all' ? 'all' : readInventoryStatus(value.status);
  if (status === undefined) return;
  return {
    status,
    origin: value.origin,
    channel: value.channel,
    cursors: readCursors('cursors' in value ? value.cursors : undefined),
  } satisfies InventorySelection;
}

export function inventoryEntry(path: string): InventoryEntry | undefined {
  const marker: unknown = window.history.state?.cmaNavigation;
  if (
    path === window.location.pathname &&
    marker &&
    typeof marker === 'object' &&
    'session' in marker &&
    typeof marker.session === 'string' &&
    'index' in marker &&
    Number.isSafeInteger(marker.index)
  )
    return JSON.stringify([marker.session, marker.index]);
}

export function recordInventoryArrival(route: object, path: string): void {
  arrivals.set(route, { sequence: ++arrivalSequence, entry: inventoryEntry(path), active: true });
}

export function inventoryArrival(route: object): InventoryArrival | undefined {
  return arrivals.get(route);
}

export function retireInventoryArrival(route: object): void {
  const arrival = arrivals.get(route);
  if (arrival) arrival.active = false;
}

export function readCurrentInventoryVisit(
  path: string,
  arrival: InventoryArrival | undefined,
  scope: InventoryOwner,
): InventorySelection | undefined {
  if (!arrival?.active || !arrival.entry || arrival.entry !== inventoryEntry(path)) return;
  return readInventoryVisit(window.history.state?.inventoryVisit, path, scope);
}

export function rememberInventoryVisit({
  path,
  entry,
  scope,
  selection,
}: {
  readonly path: string;
  readonly entry: InventoryEntry;
  readonly scope: InventoryOwner;
  readonly selection: InventorySelection;
}) {
  if (entry !== inventoryEntry(path) || !matchesTabRecoveryScope(scope)) return;
  const { status, origin, channel } = selection;
  const visit = {
    version: 1,
    path,
    scope,
    status,
    origin,
    channel,
    cursors: readCursors(selection.cursors),
  };
  if (!isRetainableHistoryState(visit)) return;
  try {
    window.history.replaceState({ ...window.history.state, inventoryVisit: visit }, '');
  } catch {
    console.warn('Could not save the Agent inventory visit.');
  }
}
