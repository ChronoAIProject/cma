import { ApiError, TimeoutError, raceWithAbortSignal } from '@cma/client';
import { loadSandbox, loadWorkspace } from '../resources/loadHierarchy';
import type { ResourceViewsClient } from '../resources/client';
import { loadSharing, type ShareTarget } from '../resources/sharing';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail } from '../api/types';
import { detailReadSource } from '../api/detailReads';
import { sandboxRefreshDelay } from '../sandbox/lifecycle';
import { sandboxHasParkedRuntimeUpdate } from '../sandbox/parkedRuntimeUpdate';
import type { ReadDescriptor } from './readScheduler';
import { resourceScopeId, useResourceQuery } from './resourceQuery';

type Kind = Parameters<ResourceViewsClient['resourceAccess']['effective']>[0];

export function useResourceOrganizations(client: ResourceViewsClient | undefined, enabled = true) {
  return useResourceQuery(client, {
    resourceClass: 'membership',
    key: ['organizations'],
    read:
      client && enabled
        ? async (signal) => ({
            value: (await client.resourceAccess.organizations({ signal })).items,
          })
        : undefined,
  });
}

export function useEffectiveResourceAccess(
  client: ResourceViewsClient | undefined,
  kind: Kind | undefined,
  id: string | undefined,
  enabled = true,
) {
  return useResourceQuery(client, {
    key: ['effective-access', kind ?? null, id ?? null],
    read:
      client && kind && id !== undefined && enabled
        ? async (signal) => {
            const value = await client.resourceAccess.effective(kind, id, { signal });
            return { value, revalidateAt: value.revalidate_at };
          }
        : undefined,
  });
}

export function useResourceShares(
  client: ResourceViewsClient,
  kind: ShareTarget['kind'],
  id: string,
) {
  return useResourceQuery(client, {
    key: ['shares', kind, id],
    read: (signal) => loadSharing(client, { kind, id, name: '' }, signal),
  });
}

function reportDenial(error: unknown, signal: AbortSignal, onAccessChanged?: () => void) {
  if (!signal.aborted && error instanceof ApiError && [401, 403, 404, 409].includes(error.status))
    onAccessChanged?.();
}

export function useSandboxHierarchy(
  client: ResourceViewsClient,
  id: string,
  onAccessChanged: () => void,
  enabled = true,
) {
  return useResourceQuery(client, {
    resourceClass: 'hierarchy',
    key: ['sandbox-hierarchy', id],
    observerOwned: true,
    read: enabled
      ? async (signal) => {
          try {
            return await loadSandbox(client, id, signal);
          } catch (error) {
            reportDenial(error, signal, onAccessChanged);
            throw error;
          }
        }
      : undefined,
  });
}

export function useWorkspaceHierarchy(
  client: ResourceViewsClient,
  id: string,
  sandboxId?: string,
  onAccessChanged?: () => void,
  enabled = true,
) {
  return useResourceQuery(client, {
    resourceClass: 'hierarchy',
    key: ['workspace-hierarchy', id, sandboxId ?? null],
    observerOwned: true,
    read: enabled
      ? async (signal) => {
          try {
            return await loadWorkspace(client, id, signal, sandboxId);
          } catch (error) {
            reportDenial(error, signal, onAccessChanged);
            throw error;
          }
        }
      : undefined,
  });
}

export function useAccessibleSandbox(
  client: ResourceViewsClient | undefined,
  id: string,
  observed: (value: Awaited<ReturnType<typeof loadSandbox>>['value']) => void,
  views: object | undefined,
) {
  return useResourceQuery(client, {
    resourceClass: 'lifecycle',
    key: ['sandbox-detail', id, resourceScopeId(views)],
    observerOwned: true,
    retryWhen: (error) => error.status === 503 && error.retryAfterMs !== undefined,
    read: client
      ? async (signal) => {
          const result = await loadSandbox(client, id, signal);
          signal.throwIfAborted();
          observed(result.value);
          return result;
        }
      : undefined,
  });
}

const lifecycleTimeoutMs = 10_000;
let sandboxReadVersion = 0;

export function currentSandboxReadVersion() {
  return sandboxReadVersion;
}

export function sandboxLifecycleSample(sandbox: SandboxDetail, awaitingReceipt = false) {
  const childrenChanging = sandbox.workspaces.some(
    (workspace) => workspace.status === 'preparing' || workspace.status === 'removing',
  );
  const pending =
    awaitingReceipt ||
    sandboxRefreshDelay(sandbox, childrenChanging) < 5000 ||
    sandbox.lifecycle === undefined;
  const parked = sandboxHasParkedRuntimeUpdate(sandbox);
  return {
    observedAt: Date.now(),
    expiresAt: performance.now() + (pending ? 2000 : parked ? 5000 : 60_000) + lifecycleTimeoutMs,
    activity: pending ? ('pending' as const) : undefined,
    refreshAt: parked ? Date.now() + 5000 : undefined,
  };
}

export function sandboxLifecycleRead({
  client,
  sandboxId,
  viewer,
  epoch,
  enabled,
  receiptRevision,
}: {
  client: CmaWebClient;
  sandboxId: string;
  viewer: string | null;
  epoch: number;
  enabled: boolean;
  receiptRevision?: () => number | undefined;
}): ReadDescriptor<SandboxDetail> {
  return {
    identity: [
      viewer,
      epoch,
      'manager',
      'sandbox',
      sandboxId,
      'lifecycle',
      resourceScopeId(detailReadSource(client)),
    ],
    resourceClass: 'lifecycle',
    activity: 'idle',
    enabled,
    read: async (lifetime, _publish, prior) => {
      const readVersion = ++sandboxReadVersion;
      const timeout = new AbortController();
      const timer = setTimeout(
        () => timeout.abort(new TimeoutError(lifecycleTimeoutMs)),
        lifecycleTimeoutMs,
      );
      const signal = AbortSignal.any([lifetime, timeout.signal]);
      try {
        const sandbox = await raceWithAbortSignal(signal, () =>
          client.readSandbox(sandboxId, { signal }),
        );
        signal.throwIfAborted();
        if (sandbox.id !== sandboxId)
          throw new ApiError(409, 'Sandbox projection referred to another resource.');
        if (prior && sandbox.revision < prior.value.revision)
          throw new Error('Sandbox lifecycle revision moved backwards.');
        const expected = Math.max(prior?.expectedRevision ?? 0, receiptRevision?.() ?? 0);
        return {
          value: sandbox,
          readVersion,
          ...sandboxLifecycleSample(sandbox, sandbox.revision < expected),
          expectedRevision: sandbox.revision < expected ? expected : undefined,
        };
      } finally {
        clearTimeout(timer);
      }
    },
  };
}
