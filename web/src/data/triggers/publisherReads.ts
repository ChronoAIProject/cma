import type { ProfileKind, ProfileReference } from '@cma/client';
import type { TriggerPublisherClient } from '../../trigger-publisher/client';
import { useQuerySession } from '../queryIdentity';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';
import { useAuthorizedQuery } from '../useAuthorizedQuery';

export interface TriggerPublisherReadScope {
  readonly owner: string | undefined;
  readonly client: TriggerPublisherClient;
}

function usePublisherRead<Value>(
  { client, owner }: TriggerPublisherReadScope,
  key: readonly (string | number | boolean | null)[],
  read: ((signal: AbortSignal) => Promise<Value>) | undefined,
) {
  const { epoch } = useQuerySession();
  const queryClient = useResourceQueryClient();
  return useAuthorizedQuery(
    {
      identity: owner ? { userId: owner, authEpoch: epoch } : undefined,
      key: ['trigger-publisher', resourceScopeId(client), ...key],
      read: read ? async (signal) => ({ value: await read(signal) }) : undefined,
    },
    queryClient,
  );
}

export function usePublisherTriggers(scope: TriggerPublisherReadScope, cursor?: string) {
  return usePublisherRead(scope, ['list', cursor ?? null], async (signal) => {
    const page = await scope.client.triggers.list({ cursor, signal });
    if (cursor !== undefined && page.next === cursor)
      throw new Error('Pagination did not advance.');
    return page;
  });
}

export function usePublisherTrigger(scope: TriggerPublisherReadScope, id?: string) {
  return usePublisherRead(
    scope,
    ['detail', id ?? null],
    id ? (signal) => scope.client.triggers.read(id, { signal }) : undefined,
  );
}

export function usePublisherEmbed(
  scope: TriggerPublisherReadScope,
  selection:
    { readonly id: string; readonly placementId: string; readonly revision: number } | undefined,
) {
  return usePublisherRead(
    scope,
    ['embed', selection?.id ?? null, selection?.placementId ?? null, selection?.revision ?? null],
    selection
      ? (signal) => scope.client.triggers.embed(selection.id, selection.placementId, { signal })
      : undefined,
  );
}

export function usePublisherStats(scope: TriggerPublisherReadScope, id?: string) {
  return usePublisherRead(
    scope,
    ['stats', id ?? null],
    id ? (signal) => scope.client.triggers.stats(id, { signal }) : undefined,
  );
}

export function usePublisherProfiles(
  scope: TriggerPublisherReadScope,
  kind: ProfileKind,
  source: 'own' | 'public',
  cursor?: string,
) {
  return usePublisherRead(scope, ['profiles', kind, source, cursor ?? null], async (signal) => {
    const page = await scope.client.listProfiles(kind, source, { cursor, signal });
    if (cursor !== undefined && page.next === cursor)
      throw new Error('Pagination did not advance.');
    return page;
  });
}

export function usePublisherProfile(
  scope: TriggerPublisherReadScope,
  kind: ProfileKind,
  reference?: ProfileReference,
) {
  return usePublisherRead(
    scope,
    ['profile', kind, reference?.id ?? null, reference?.revision ?? null],
    reference ? (signal) => scope.client.readProfile(kind, reference, { signal }) : undefined,
  );
}
