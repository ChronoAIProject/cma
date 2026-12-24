import { useCallback, useEffect, useMemo } from 'react';
import { readSearch, writeSearch } from '../routing/addressSearch';
import { currentPlace } from '../routing/navigation';
import { operationsRoute, usageRoute } from '../routing/routes';
import { usePageSearch } from '../routing/useRouter';
import { clearUsageReturn, readUsageReturn, saveUsageReturn } from '../state/usageReturn';
import { defaultSelection, type Selection } from './metrics/model';

const fields = Object.keys(defaultSelection) as (keyof Selection)[];

function selectionFrom(filters: Partial<Selection>): Selection {
  return Object.fromEntries(
    fields.map((field) => [field, filters[field] ?? defaultSelection[field]]),
  ) as unknown as Selection;
}

/** The address of Your usage while it is open. */
const usageAddress = () => currentPlace().usage;

export function retainUsageSelectionForSignIn(principal: string | undefined): void {
  const at = usageAddress();
  if (principal && at)
    saveUsageReturn(principal, writeSearch(usageRoute, readSearch(usageRoute, at)).search);
}

/** The filters from before sign-in, while the address has none of its own. */
function savedSearch(principal: string | undefined): string {
  return principal && usageAddress()?.search === '' ? readUsageReturn(principal) : '';
}

const savedFilters = (search: string) => readSearch(usageRoute, { search, hash: '' });

export function useUsageSelection(admin: boolean, principal?: string) {
  const [filters, setSearch] = usePageSearch(admin ? operationsRoute : usageRoute);
  const saved = admin ? '' : savedSearch(principal);
  const selection = useMemo(
    () => selectionFrom(saved ? savedFilters(saved) : filters),
    [saved, filters],
  );
  const update = useCallback((next: Selection) => setSearch(next), [setSearch]);
  useEffect(() => {
    if (admin || !principal || !usageAddress()) return;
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
