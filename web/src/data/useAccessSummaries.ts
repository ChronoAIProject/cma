import { useMemo } from 'react';
import type { EffectiveAccess, OrganizationChoice } from '@cma/client';
import type { ResourceViewsClient } from '../resources/client';
import { useResourceQuery } from './resourceQuery';
import { summarizeAccess, type AccessSummaryState } from '../resources/accessSummary';

export interface AccessSummaries {
  readonly status: 'pending' | 'ready' | 'unavailable';
  readonly pending: boolean;
  readonly get: (id: string) => AccessSummaryState;
}

const pendingState: AccessSummaryState = { status: 'pending' };
const unavailableState: AccessSummaryState = { status: 'unavailable' };

const emptySummaries: AccessSummaries = {
  status: 'ready',
  pending: false,
  get: () => unavailableState,
};

const pendingSummaries: AccessSummaries = {
  status: 'pending',
  pending: true,
  get: () => pendingState,
};

const unavailableSummaries: AccessSummaries = {
  status: 'unavailable',
  pending: false,
  get: () => unavailableState,
};

/** Bounded current metadata for visible resources, without any ancestry reads. */
export function useAccessSummaries(
  client: ResourceViewsClient,
  kind: 'agent' | 'sandbox' | 'workspace',
  ids: readonly string[],
  scope = '',
): AccessSummaries {
  const uniqueIds = [...new Set(ids)].sort();
  const hasTargets = uniqueIds.length > 0;
  const identity = JSON.stringify({ scope, ids: uniqueIds });
  const read = useMemo(
    () =>
      !hasTargets
        ? undefined
        : async (signal: AbortSignal) => {
            const targets = (JSON.parse(identity) as { ids: string[] }).ids;
            const access = new Map<string, EffectiveAccess>();
            const deadline = performance.now() + 12_000;
            let next = 0;
            let expires = Date.now() + 55_000;
            const worker = async () => {
              while (next < targets.length) {
                signal.throwIfAborted();
                const remaining = Math.floor(deadline - performance.now());
                if (remaining <= 0) return;
                const id = targets[next++];
                if (id === undefined) return;
                try {
                  const value = await client.resourceAccess.effective(kind, id, {
                    signal,
                    timeoutMs: Math.min(3_000, remaining),
                  });
                  signal.throwIfAborted();
                  const expiration =
                    value.revalidate_at == null ? expires : Date.parse(value.revalidate_at);
                  if (
                    !value.capabilities.includes('view_details') ||
                    !Number.isFinite(expiration) ||
                    expiration <= Date.now()
                  )
                    continue;
                  expires = Math.min(expires, expiration);
                  access.set(id, value);
                } catch {
                  signal.throwIfAborted();
                }
              }
            };
            await Promise.all(Array.from({ length: Math.min(4, targets.length) }, worker));
            let organizations: readonly OrganizationChoice[] = [];
            const remaining = Math.floor(deadline - performance.now());
            if (
              remaining > 0 &&
              [...access.values()].some((value) => value.owner?.kind === 'organization')
            ) {
              try {
                organizations = (
                  await client.resourceAccess.organizations({
                    signal,
                    timeoutMs: Math.min(3_000, remaining),
                  })
                ).items;
              } catch {
                signal.throwIfAborted();
              }
            }
            return {
              value: new Map(
                [...access].map(([id, value]) => [id, summarizeAccess(value, organizations)]),
              ),
              revalidateAt: new Date(expires).toISOString(),
            };
          },
    [client, kind, hasTargets, identity],
  );
  const current = useResourceQuery(client, { key: ['access-summaries', kind, identity], read });
  return useMemo(() => {
    if (!hasTargets) return emptySummaries;
    if (current.state.status === 'loading') return pendingSummaries;
    if (current.state.status === 'error') return unavailableSummaries;
    const values = current.state.value;
    return {
      status: 'ready',
      pending: false,
      get: (id: string) => {
        const summary = values.get(id);
        return summary === undefined ? unavailableState : { status: 'ready', summary };
      },
    };
  }, [hasTargets, current.state]);
}
