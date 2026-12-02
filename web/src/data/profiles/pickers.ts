import { useEffect, useState } from 'react';
import type {
  ProfilesClient,
  RepositoryResolver,
  ServiceCatalogClient,
  SkillCatalogClient,
  WorkspaceLocation,
} from '../../profiles/client';
import type { MarketplaceClient } from '../../profiles/marketplace/client';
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

export function usePickerProfiles(
  profiles: ProfilesClient,
  marketplace: Pick<MarketplaceClient, 'listMarketplace'>,
  kind: 'agent' | 'workspace',
  source: 'own' | 'public',
  query: string,
) {
  const settled = useSettledSearch(JSON.stringify([kind, source, query]));
  return useProfilePages(
    undefined,
    source === 'own' ? profiles : marketplace,
    ['profile-reference-picker', kind, source, query],
    async (cursor, signal) => {
      if (source === 'own') {
        const page = await profiles.listProfiles(kind, { cursor, signal });
        return {
          next: page.next,
          items: page.items.flatMap((item) =>
            item.latestRevision !== undefined && item.retiredAt === undefined
              ? [{ id: item.id, name: item.name, revision: item.latestRevision.revision }]
              : [],
          ),
        };
      }
      const page = await marketplace.listMarketplace(kind, query, { cursor, signal });
      return {
        next: page.next,
        items: page.items.map((item) => ({
          id: item.id,
          name: item.name,
          revision: item.latestRevision,
        })),
      };
    },
    settled,
  );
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

export type RepositoryLocation = Extract<WorkspaceLocation, { type: 'git_repository' }>;

export function usePickerRepository(
  resolver: RepositoryResolver | undefined,
  instance: string,
  sequence: number,
  location: RepositoryLocation | undefined,
) {
  return useProfileRead(
    undefined,
    resolver ?? unavailable,
    ['repository-verification', instance, sequence, location?.url, location?.reference],
    (signal) => resolver!.resolveRepository(location!, { signal }),
    resolver !== undefined && location !== undefined,
  );
}
