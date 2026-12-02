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
