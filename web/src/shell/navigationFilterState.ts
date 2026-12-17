import { useNavigationFilters } from '../state/navigation';
import { navigationStatuses, type NavigationView } from './navigationStatuses';

function valid(view: NavigationView, value: unknown, scope: string): value is string {
  return navigationStatuses(view, scope !== '').some((option) => option.value === value);
}

export function useNavigationFilterState(viewerId: string, scope: string) {
  return useNavigationFilters(viewerId, scope, valid);
}
