import { useEffect, useState } from 'react';
import type { ServiceCatalogClient, SkillCatalogClient } from '../../profiles/client';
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

export function usePickerServices(catalog: ServiceCatalogClient | undefined) {
  const read = useProfileRead(
    undefined,
    catalog ?? unavailable,
    ['service-picker'],
    (signal) => catalog!.listServices({ signal }),
    catalog !== undefined,
  );
  return {
    ...read,
    loading: catalog !== undefined && read.data === undefined && read.error === null,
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

function usePickerScopeKey(client?: object, secondaryClient?: object) {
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
