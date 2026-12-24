import { useCallback, useEffect, useMemo } from 'react';
import { readSearch, writeSearch } from '../routing/routes';
import { router } from '../routing/router';
import { useSearch } from '../routing/useRouter';
import { clearUsageReturn, readUsageReturn, saveUsageReturn } from '../state/usageReturn';
import { defaultSelection, type Selection } from './metrics/model';

const fields = Object.keys(defaultSelection) as (keyof Selection)[];

function selectionFrom(filters: Partial<Selection>): Selection {
  return Object.fromEntries(
    fields.map((field) => [field, filters[field] ?? defaultSelection[field]]),
  ) as unknown as Selection;
}

/** Your usage has the address itself, and not only a place in front of another page. */
const atUsage = () => router.visit().route.kind === 'usage';

export function retainUsageSelectionForSignIn(principal: string | undefined): void {
  if (!principal || !atUsage()) return;
  const filters = readSearch('usage', router.location());
  saveUsageReturn(principal, writeSearch('usage', filters).search);
}

/** The filters from before sign-in, while the address has none of its own. */
function savedSearch(principal: string | undefined): string {
  return principal && atUsage() && !router.location().search ? readUsageReturn(principal) : '';
}

const savedFilters = (search: string) => readSearch('usage', { search, hash: '' });

export function useUsageSelection(admin: boolean, principal?: string) {
  const [filters, setSearch] = useSearch(admin ? 'operations' : 'usage');
  const saved = admin ? '' : savedSearch(principal);
  const selection = useMemo(
    () => selectionFrom(saved ? savedFilters(saved) : filters),
    [saved, filters],
  );
  const update = useCallback((next: Selection) => setSearch(next), [setSearch]);
  useEffect(() => {
    if (admin || !principal || !atUsage()) return;
    if (saved) setSearch(savedFilters(saved));
    clearUsageReturn();
  }, [admin, principal, saved, setSearch]);
  return [selection, update] as const;
}

/** Old measured sort links cannot request hidden measurement-based ordering. */
export function allocationSelection(selection: Selection): Selection {
  if (!['cpu_mean_cores', 'memory_mean_bytes', 'disk_latest_bytes'].includes(selection.sort))
    return selection;
  return { ...selection, sort: 'last_activity_at', order: 'desc' };
}
