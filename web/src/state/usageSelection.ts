import { useCallback, useEffect, useMemo, useSyncExternalStore } from 'react';
import {
  defaultSelection,
  sorts,
  statuses,
  type Range,
  type Selection,
} from '../usage/metrics/model';

const ranges: readonly Range[] = ['1h', '24h', '7d', '30d', 'custom'];
const fields = [
  'range',
  'from',
  'to',
  'owner',
  'status',
  'runtime',
  'search',
  'sandbox',
  'agent',
  'sort',
  'order',
] as const;
const signInSelectionKey = 'cma:usage-sign-in-selection';
const signInSelectionLifetime = 10 * 60 * 1000;
export function readUsageSelection(search: string, admin: boolean): Selection {
  const values = new URLSearchParams(search);
  const selected = { ...defaultSelection };
  for (const field of ['from', 'to', 'runtime', 'search', 'sandbox', 'agent'] as const)
    selected[field] = (values.get(field) ?? '').slice(0, 255);
  const range = values.get('range');
  if (ranges.includes(range as Range)) selected.range = range as Range;
  if (admin) selected.owner = (values.get('owner') ?? '').slice(0, 255);
  const status = values.get('status');
  if (statuses.some((value) => value === status)) selected.status = status as Selection['status'];
  const sort = values.get('sort');
  if (sorts.includes(sort as Selection['sort']) && (admin || sort !== 'owner'))
    selected.sort = sort as Selection['sort'];
  if (values.get('order') === 'asc') selected.order = 'asc';
  return selected;
}
export function usageSearch(selection: Selection, admin: boolean, search = ''): string {
  const params = new URLSearchParams(search);
  for (const field of fields) {
    const value = field === 'owner' && !admin ? '' : selection[field];
    if (!value || value === defaultSelection[field]) params.delete(field);
    else params.set(field, value);
  }
  return params.toString();
}
function subscribe(listener: () => void) {
  window.addEventListener('popstate', listener);
  window.addEventListener('cma:usage-query', listener);
  return () => {
    window.removeEventListener('popstate', listener);
    window.removeEventListener('cma:usage-query', listener);
  };
}

export function retainUsageSelectionForSignIn(principal: string | undefined): void {
  if (!principal || window.location.pathname !== '/usage') return;
  const search = usageSearch(readUsageSelection(window.location.search, false), false);
  try {
    if (search) {
      sessionStorage.setItem(
        signInSelectionKey,
        JSON.stringify({ principal, search, expiresAt: Date.now() + signInSelectionLifetime }),
      );
    } else {
      sessionStorage.removeItem(signInSelectionKey);
    }
  } catch {
    // The login link can still restore the Usage page when storage is unavailable.
    return;
  }
}

function readSignInSelection(principal: string | undefined) {
  if (!principal || window.location.pathname !== '/usage' || window.location.search) return '';
  try {
    const saved: unknown = JSON.parse(sessionStorage.getItem(signInSelectionKey) ?? 'null');
    if (typeof saved !== 'object' || saved === null) return '';
    if (
      'principal' in saved &&
      saved.principal === principal &&
      'expiresAt' in saved &&
      typeof saved.expiresAt === 'number' &&
      saved.expiresAt > Date.now() &&
      'search' in saved &&
      typeof saved.search === 'string'
    ) {
      return usageSearch(readUsageSelection(saved.search, false), false);
    }
  } catch {
    return '';
  }
  return '';
}

export function useUsageSelection(admin: boolean, principal?: string) {
  const search = useSyncExternalStore(subscribe, () => {
    if (window.location.search || admin) return window.location.search;
    const restoredSearch = readSignInSelection(principal);
    return restoredSearch ? `?${restoredSearch}` : '';
  });
  const selection = useMemo(() => readUsageSelection(search, admin), [search, admin]);
  const update = useCallback(
    (next: Selection) => {
      const query = usageSearch(next, admin, window.location.search);
      window.history.replaceState(
        window.history.state,
        '',
        `${window.location.pathname}${query ? `?${query}` : ''}${window.location.hash}`,
      );
      window.dispatchEvent(new Event('cma:usage-query'));
    },
    [admin],
  );
  useEffect(() => {
    if (admin || !principal || window.location.pathname !== '/usage') return;
    const restoredSearch = readSignInSelection(principal);
    if (restoredSearch) update(readUsageSelection(restoredSearch, false));
    try {
      sessionStorage.removeItem(signInSelectionKey);
    } catch {
      // The selection can still be restored in the current document.
    }
  }, [admin, principal, update]);
  return [selection, update] as const;
}

/** Old measured sort links cannot request hidden measurement-based ordering. */
export function allocationSelection(selection: Selection): Selection {
  if (!['cpu_mean_cores', 'memory_mean_bytes', 'disk_latest_bytes'].includes(selection.sort))
    return selection;
  return { ...selection, sort: 'last_activity_at', order: 'desc' };
}
