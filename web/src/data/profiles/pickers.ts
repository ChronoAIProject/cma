import { useEffect, useState } from 'react';
import type {
  RequestableServiceCatalogClient,
  ServiceCatalogEntry,
  SkillCatalogClient,
} from '../../profiles/client';
import { isCodexConnection } from '../../profiles/modelProvider';
import { useProfilePages, useProfileRead } from '../profileReads';
import { resourceScopeId, useResourceAuthority } from '../resourceQuery';

const unavailable = {};

function useSettledSearch(key: string) {
  const [settled, setSettled] = useState<string>();
  useEffect(() => {
    const timer = setTimeout(() => setSettled(key), 200);
    return () => clearTimeout(timer);
  }, [key]);
  return settled === key;
}

export type CatalogRead =
  | { readonly kind: 'complete'; readonly items: readonly ServiceCatalogEntry[] }
  | { readonly kind: 'checking' | 'unavailable' | 'unsupported' };

export type Listing =
  | { readonly kind: 'requestable' | 'granted'; readonly label: string }
  | { readonly kind: 'checking' | 'unlisted' | 'unavailable' };

export function resolveListing(
  service: string,
  catalog: CatalogRead,
  granted: ReadonlySet<string>,
): Listing {
  const entry =
    catalog.kind === 'complete' ? catalog.items.find(({ id }) => id === service) : undefined;
  if (granted.has(service)) return { kind: 'granted', label: entry?.name ?? 'Service unavailable' };
  if (entry) return { kind: 'requestable', label: entry.name };
  if (catalog.kind === 'complete') return { kind: 'unlisted' };
  if (catalog.kind === 'checking') return { kind: 'checking' };
  return { kind: 'unavailable' };
}

export function projectServicePicker({
  entries,
  fixed,
  granted = [],
  selected,
  search,
  catalog,
  optionalTools = false,
}: {
  entries: readonly ServiceCatalogEntry[];
  fixed: readonly { readonly id: string; readonly reason: string }[];
  granted?: readonly string[];
  selected: readonly string[];
  search: string;
  catalog?: CatalogRead;
  optionalTools?: boolean;
}) {
  const byId = new Map(entries.map((entry) => [entry.id, entry]));
  const fixedIds = new Set(fixed.map(({ id }) => id));
  const selectedIds = new Set(selected);
  const grantedIds = new Set(optionalTools ? granted : []);
  const selectable = entries.filter(({ id }) => !fixedIds.has(id) && !isCodexConnection(id));
  const legacy = catalog === undefined || catalog.kind === 'unsupported';
  const showAll = optionalTools && legacy && !search;
  const projected: ServiceCatalogEntry[] = [
    ...(optionalTools ? [] : fixed).map(({ id, reason }): ServiceCatalogEntry => {
      if (legacy) return { id, name: id, description: reason };
      const entry = byId.get(id);
      const name =
        catalog.kind === 'complete' && reason === 'Requested'
          ? 'Service not listed'
          : 'Service unavailable';
      return { ...entry, id, name: entry?.name ?? name, description: reason };
    }),
    ...selectable,
    ...[...new Set([...selected, ...grantedIds])]
      .filter((id) => !byId.has(id) && !fixedIds.has(id) && !isCodexConnection(id))
      .map((id) => ({ id, name: 'Service unavailable' })),
  ];
  const visibleEntries = projected.flatMap((entry) => {
    const pinned = fixedIds.has(entry.id);
    const selected = selectedIds.has(entry.id);
    const pendingRemoval = !selected && grantedIds.has(entry.id);
    const matches =
      search !== '' &&
      (pinned || byId.has(entry.id)) &&
      entry.name.toLocaleLowerCase().includes(search);
    return pinned || selected || matches || pendingRemoval || (showAll && byId.has(entry.id))
      ? [{ entry, pinned, selected, matches, pendingRemoval }]
      : [];
  });
  return {
    visibleEntries,
    catalogIds: new Set(byId.keys()),
    matchCount: visibleEntries.filter(({ matches, pinned }) => matches && (!pinned || legacy))
      .length,
    hasSearchableServices:
      legacy && !optionalTools
        ? entries.some(({ id }) => !isCodexConnection(id))
        : selectable.length > 0,
  };
}

export function usePickerServices(
  source: RequestableServiceCatalogClient | undefined,
  view: 'legacy' | 'requestable' = 'legacy',
  scope?: string,
) {
  const read = useProfileRead(
    undefined,
    source ?? unavailable,
    ['service-picker', view, scope],
    async (signal) => {
      if (source === undefined) throw new Error('Service catalog is unavailable');
      const negotiated =
        view === 'requestable' ? await source.listRequestableServices?.({ signal }) : undefined;
      if (negotiated?.kind === 'complete') return negotiated;
      return { kind: 'legacy' as const, items: await source.listServices({ signal }) };
    },
    source !== undefined,
  );
  const settling = read.fetching && view === 'requestable';
  const current = settling || read.error !== null ? undefined : read.data;
  const catalog: CatalogRead =
    source === undefined || read.error !== null
      ? { kind: 'unavailable' }
      : current === undefined
        ? { kind: 'checking' }
        : current.kind === 'legacy'
          ? { kind: 'unsupported' }
          : current;
  return {
    ...read,
    data: current?.items,
    catalog,
    listing:
      view === 'requestable'
        ? source?.listRequestableServices === undefined
          ? { kind: 'unsupported' as const }
          : catalog
        : undefined,
    loading: catalog.kind === 'checking',
  };
}

export function usePickerSkills(catalog: SkillCatalogClient | undefined, query: string) {
  const settled = useSettledSearch(query);
  const pages = useProfilePages(
    undefined,
    catalog ?? unavailable,
    ['skill-picker', query],
    (cursor, signal) => catalog!.searchSkills(query, { cursor, signal }),
    catalog !== undefined && settled,
  );
  return { ...pages, loading: catalog !== undefined && pages.loading };
}

export function usePickerScopeKey(client?: object, secondaryClient?: object) {
  const { subject, epoch, session, enabled } = useResourceAuthority();
  return JSON.stringify([
    subject,
    epoch,
    enabled,
    resourceScopeId(session),
    resourceScopeId(client),
    resourceScopeId(secondaryClient),
  ]);
}

export function useKnownChoices<Choice extends { readonly id: string }>(
  items: readonly Choice[],
  client: object | undefined,
  secondaryClient?: object,
) {
  const key = usePickerScopeKey(client, secondaryClient);
  const [known, setKnown] = useState<{ key: string; items: ReadonlyMap<string, Choice> }>();
  const current = known?.key === key ? known.items : undefined;
  if (items.some((item) => current?.get(item.id) !== item)) {
    const next = new Map(current);
    for (const item of items) next.set(item.id, item);
    setKnown({ key, items: next });
    return next;
  }
  return current;
}
