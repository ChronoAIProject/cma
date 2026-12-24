import type { VisitStateOf } from '../routing/visitState';
import { useVisitState } from '../routing/useRouter';

type LibraryFilters = VisitStateOf<'artifacts'>;

const defaults: LibraryFilters = { scope: 'all', query: '' };

/** The filters stay with the history entry. A search never becomes part of a link. */
export function useLibraryFilters(viewer: string) {
  const [saved, save] = useVisitState('artifacts', { owner: viewer });
  const replace = (filters: LibraryFilters) => {
    if (!save(filters)) console.warn('Artifact library filters could not be retained in history.');
  };
  return [saved ?? defaults, replace] as const;
}
