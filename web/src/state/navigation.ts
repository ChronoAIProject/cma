import { useEffect, useLayoutEffect, useMemo } from 'react';
import { useStore } from 'zustand';
import { createStore } from 'zustand/vanilla';
import { browserPreference } from './browserPreference';
import { navigationFiltersKey } from './navigationStorageKeys';
import { ownedTabStorage, registerPersistedTabStore } from './persisted';

type View = 'agent' | 'sandbox';
type Statuses = Readonly<Record<View, string>>;
type IsStatus = (view: View, value: unknown, scope: string) => value is string;

interface SavedFilters {
  readonly statuses: Statuses;
  readonly unavailable: boolean;
}

const defaults: Statuses = { agent: 'all', sandbox: 'all' };

function decodeCollapsed(raw: unknown): string[] | undefined {
  if (typeof raw !== 'string') return undefined;
  try {
    const saved: unknown = JSON.parse(raw);
    return Array.isArray(saved)
      ? saved.filter((entry): entry is string => typeof entry === 'string')
      : undefined;
  } catch {
    return undefined;
  }
}

export function useTreeCollapse(viewerId: string) {
  // The existing local key carries a per-owner preference across tabs and reloads.
  const preference = useMemo(
    () =>
      browserPreference<string>(
        `cma:tree:${viewerId}:collapsed`,
        '[]',
        (raw): raw is string => decodeCollapsed(raw) !== undefined,
      ),
    [viewerId],
  );
  useEffect(() => preference.start(), [preference]);
  const value = preference.useValue();
  const collapsed = useMemo(() => new Set(decodeCollapsed(value)), [value]);
  const isExpanded = (node: string, defaultExpanded = true) =>
    !collapsed.has(node) && (defaultExpanded || collapsed.has(`expanded:${node}`));
  function setExpanded(node: string, expanded: boolean, defaultExpanded: boolean) {
    const next = new Set(decodeCollapsed(preference.read()));
    const expansion = `expanded:${node}`;
    if (expanded) {
      next.delete(node);
      if (!defaultExpanded) next.add(expansion);
    } else {
      next.delete(expansion);
      next.add(node);
    }
    preference.set(JSON.stringify([...next]));
  }
  return {
    collapsed,
    isExpanded,
    toggle(node: string, defaultExpanded = true) {
      setExpanded(node, !isExpanded(node, defaultExpanded), defaultExpanded);
    },
    collapse(node: string) {
      setExpanded(node, false, true);
    },
  };
}

function read(key: string, scope: string, valid: IsStatus): SavedFilters {
  let raw: string | null;
  try {
    raw = ownedTabStorage().getItem(key);
  } catch {
    return { statuses: defaults, unavailable: true };
  }

  try {
    const value: unknown = JSON.parse(raw ?? 'null');
    if (
      value &&
      typeof value === 'object' &&
      Object.keys(value).length === 2 &&
      'agent' in value &&
      'sandbox' in value &&
      valid('agent', value.agent, '') &&
      valid('sandbox', value.sandbox, '')
    )
      return {
        statuses: {
          agent: valid('agent', value.agent, scope) ? value.agent : defaults.agent,
          sandbox: value.sandbox,
        },
        unavailable: false,
      };
  } catch {
    // Invalid records carry no usable preference.
  }
  return { statuses: defaults, unavailable: false };
}

function save(key: string, statuses: Statuses): SavedFilters {
  try {
    const storage = ownedTabStorage();
    if (statuses.agent === 'all' && statuses.sandbox === 'all') storage.removeItem(key);
    else storage.setItem(key, JSON.stringify(statuses));
    return { statuses, unavailable: false };
  } catch {
    return { statuses, unavailable: true };
  }
}

export function useNavigationFilters(viewerId: string, scope: string, valid: IsStatus) {
  const store = useMemo(
    () =>
      createStore<{
        readonly viewerId: string;
        readonly active: boolean;
        readonly entries: ReadonlyMap<string, SavedFilters>;
      }>(() => ({ viewerId, active: true, entries: new Map() })),
    [viewerId],
  );
  useLayoutEffect(
    () =>
      registerPersistedTabStore(store.getState().viewerId, () =>
        store.setState({ active: false, entries: new Map() }),
      ),
    [store],
  );
  const { active, entries } = useStore(store);
  const key = navigationFiltersKey(viewerId, scope);
  const saved = entries.get(key);
  const current = useMemo(
    () =>
      active ? (saved ?? read(key, scope, valid)) : { statuses: defaults, unavailable: false },
    [active, saved, key, scope, valid],
  );
  return {
    ...current,
    select(view: View, value: string, targetScope = scope) {
      const latest = store.getState();
      if (!latest.active || !valid(view, value, targetScope)) return;
      const targetKey = navigationFiltersKey(viewerId, targetScope);
      const target = latest.entries.get(targetKey) ?? read(targetKey, targetScope, valid);
      const next = new Map(latest.entries);
      next.set(targetKey, save(targetKey, { ...target.statuses, [view]: value }));
      store.setState({ entries: next });
    },
    clear() {
      const latest = store.getState();
      if (!latest.active) return;
      const next = new Map(latest.entries);
      next.set(key, save(key, defaults));
      if (scope !== '') {
        const personalKey = navigationFiltersKey(viewerId, '');
        next.set(personalKey, save(personalKey, defaults));
      }
      store.setState({ entries: next });
    },
  };
}
