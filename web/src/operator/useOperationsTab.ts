import { useCallback, useEffect } from 'react';
import type { SearchOf } from '../routing/routes';
import { useSearch } from '../routing/useRouter';
import { isSettingAnchor, settingsItem, settingsSection } from './settingsSections';

export type OperationsTab = SearchOf<'operations'>['tab'];

export function useOperationsTab(activityOnly = false) {
  const [search, setSearch] = useSearch('operations');
  const { tab } = search;
  const setSelected = useCallback(
    (next: OperationsTab) =>
      setSearch(
        ({ hash }) => ({
          tab: next,
          ...(next !== 'settings' && {
            section: '',
            item: '',
            ...(isSettingAnchor(hash) && { hash: '' }),
          }),
        }),
        { ask: true },
      ),
    [setSearch],
  );
  useEffect(() => {
    if (activityOnly && tab !== 'activity') setSelected('activity');
  }, [activityOnly, tab, setSelected]);
  return [
    activityOnly ? 'activity' : tab,
    setSelected,
    settingsSection(search),
    settingsItem(search),
  ] as const;
}
