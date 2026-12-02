import { useEffect, useMemo } from 'react';
import { useStore } from 'zustand';
import { createStore } from 'zustand/vanilla';
import { browserPreference } from './browserPreference';
import { tabStorage } from './persisted';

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
  return {
    collapsed,
    toggle(node: string) {
      const next = new Set(decodeCollapsed(preference.read()));
      // Merge unrelated updates from storage while honoring the action the user saw.
      if (collapsed.has(node)) next.delete(node);
      else next.add(node);
      preference.set(JSON.stringify([...next]));
    },
  };
}

function storageKey(viewerId: string, scope: string) {
  return `cma:navigation-filters:v1:${JSON.stringify([location.origin, viewerId, scope])}`;
}

function read(key: string, scope: string, valid: IsStatus): SavedFilters {
  let raw: string | null;
  try {
    raw = tabStorage().getItem(key);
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
    if (statuses.agent === 'all' && statuses.sandbox === 'all') tabStorage().removeItem(key);
    else tabStorage().setItem(key, JSON.stringify(statuses));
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
        readonly entries: ReadonlyMap<string, SavedFilters>;
      }>(() => ({ viewerId, entries: new Map() })),
    [viewerId],
  );
  const entries = useStore(store, (state) => state.entries);
  const key = storageKey(viewerId, scope);
  const saved = entries.get(key);
  const current = useMemo(() => saved ?? read(key, scope, valid), [saved, key, scope, valid]);
  return {
    ...current,
    select(view: View, value: string, targetScope = scope) {
      if (!valid(view, value, targetScope)) return;
      const targetKey = storageKey(viewerId, targetScope);
      const latest = store.getState().entries;
      const target = latest.get(targetKey) ?? read(targetKey, targetScope, valid);
      const next = new Map(latest);
      next.set(targetKey, save(targetKey, { ...target.statuses, [view]: value }));
      store.setState({ entries: next });
    },
    clear() {
      const next = new Map(store.getState().entries);
      next.set(key, save(key, defaults));
      if (scope !== '') {
        const personalKey = storageKey(viewerId, '');
        next.set(personalKey, save(personalKey, defaults));
      }
      store.setState({ entries: next });
    },
  };
}
