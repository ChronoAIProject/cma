import { ApiError, raceWithAbortSignal } from '@cma/client';
import { loadSandbox, loadWorkspace } from '../resources/loadHierarchy';
import type { ResourceViewsClient } from '../resources/client';
import { loadSharing, type ShareTarget } from '../resources/sharing';
import type { CmaWebClient } from '../api/client';
import type { SandboxDetail } from '../api/types';
import { detailReadSource } from '../api/detailReads';
import { useCmaClient } from '../api/context';
import { ReadRevisionBehind } from './readFailure';
import { sandboxRefreshDelay } from '../sandbox/lifecycle';
import { sandboxHasParkedRuntimeUpdate } from '../sandbox/parkedRuntimeUpdate';
import type { ReadDescriptor } from './readScheduler';
import { resourceScopeId, useResourceAuthority, useResourceQuery } from './resourceQuery';
import { beginReadLifetime, retainedRead } from './authorizedObservation';
import type { OwnerViews } from '../resources/retainedOwnerViews';
import { takeAgentStartupRead } from './agentStartupReads';

type Kind = Parameters<ResourceViewsClient['resourceAccess']['effective']>[0];

export function useResourceOrganizations(client: ResourceViewsClient | undefined, enabled = true) {
  const { session, subject } = useResourceAuthority();
  return useResourceQuery(client, {
    resourceClass: 'membership',
    key: ['organizations'],
    read:
      client && enabled
        ? async (signal) => ({
            value: (
              await (takeAgentStartupRead(session, subject, signal, 'organizations') ??
                client.resourceAccess.organizations({ signal }))
            ).items,
          })
        : undefined,
  });
}

export function useEffectiveResourceAccess(
  client: ResourceViewsClient | undefined,
  kind: Kind | undefined,
  id: string | undefined,
  enabled = true,
  retainStale = false,
  standaloneViewer?: string,
) {
  const { session, subject } = useResourceAuthority();
  return useResourceQuery(client, {
    retainStale,
    standaloneViewer,
    key: ['effective-access', kind ?? null, id ?? null],
    read:
      client && kind && id !== undefined && enabled
        ? async (signal) => {
            const initial =
              kind === 'agent' && takeAgentStartupRead(session, subject, signal, 'access', id);
            const value = await (initial || client.resourceAccess.effective(kind, id, { signal }));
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

function reportHierarchyPolicyChange<Value>(
  read: (signal: AbortSignal) => Promise<Value>,
  onAccessChanged?: () => void,
) {
  return async (signal: AbortSignal) => {
    try {
      return await read(signal);
    } catch (error) {
      // Resource queries already withdraw point refusals and refresh affected projections.
      if (!signal.aborted && error instanceof ApiError && error.status === 409) onAccessChanged?.();
      throw error;
    }
  };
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
    read: enabled
      ? reportHierarchyPolicyChange((signal) => loadSandbox(client, id, signal), onAccessChanged)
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
    read: enabled
      ? reportHierarchyPolicyChange(
          (signal) => loadWorkspace(client, id, signal, sandboxId),
          onAccessChanged,
        )
      : undefined,
  });
}

export function useAccessibleSandbox(
  client: ResourceViewsClient | undefined,
  id: string,
  views: OwnerViews | undefined,
) {
  const authority = useResourceAuthority();
  const web = useCmaClient();
  const ownerScope =
    views !== undefined &&
    views.client === detailReadSource(web) &&
    web.resourceViews === client &&
    views.viewerId === authority.subject &&
    views.epoch === authority.epoch;
  const owner = useEffectiveResourceAccess(client, 'sandbox', id, ownerScope, true);
  const detail = useResourceQuery(client, {
    resourceClass: 'lifecycle',
    key: ['sandbox-detail', id, resourceScopeId(views)],
    retryWhen: (error) => error.status === 503 && error.retryAfterMs !== undefined,
    read: client ? (signal) => loadSandbox(client, id, signal) : undefined,
  });
  const proof = owner.state.status === 'ready' ? owner.state.value : undefined;
  const canViewAsOwner =
    proof?.owner?.kind === 'person' &&
    proof.owner.is_current_person &&
    proof.capabilities.includes('view_details');
  const snapshot = ownerScope ? views.sandboxes.get(id)?.sandbox : undefined;
  const matchingSnapshot = snapshot?.id === id && snapshot.owner === authority.subject;
  const fresh = detail.state.status === 'ready' ? detail.state.value : undefined;
  const shared = fresh?.detail.access === 'shared';
  const freshOwner = fresh?.access.owner;
  const ownerLost =
    ownerScope &&
    ((proof !== undefined &&
      (!proof.capabilities.includes('view_details') ||
        (proof.owner !== undefined && !canViewAsOwner))) ||
      (owner.state.status === 'error' && !owner.state.transient));
  const terminate =
    !authority.enabled ||
    ownerLost ||
    (freshOwner !== undefined && (freshOwner.kind !== 'person' || !freshOwner.is_current_person)) ||
    (detail.state.status === 'error' && !detail.state.transient);
  const retained =
    !terminate && !shared && canViewAsOwner && matchingSnapshot
      ? retainedRead(
          snapshot,
          owner.leaseUntil,
          detail.state.status === 'error' ? detail.state : undefined,
        )
      : undefined;
  const freshPersonal = fresh && !shared && !terminate;
  const ownerStale = owner.state.status === 'ready' && owner.state.stale;
  const personal = freshPersonal
    ? detail.refreshing || ownerStale
      ? 'read-only'
      : 'fresh'
    : retained
      ? 'read-only'
      : 'withdrawn';
  const forgetPersonal =
    shared ||
    terminate ||
    (fresh !== undefined && ['retiring', 'retired'].includes(fresh.detail.status)) ||
    (personal === 'withdrawn' && (owner.leaseExpired || owner.state.status === 'error'));
  return { ...detail, personal, forgetPersonal };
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
  const parked = sandboxHasParkedRuntimeUpdate(sandbox);
  const pending =
    !parked &&
    (awaitingReceipt ||
      sandboxRefreshDelay(sandbox, childrenChanging) < 5000 ||
      sandbox.lifecycle === undefined);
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
      const { signal, dispose } = beginReadLifetime(lifetime, lifecycleTimeoutMs);
      try {
        const sandbox = await raceWithAbortSignal(signal, () =>
          client.readSandbox(sandboxId, { signal }),
        );
        signal.throwIfAborted();
        if (sandbox.id !== sandboxId)
          throw new ApiError(409, 'Sandbox projection referred to another resource.');
        if (prior && sandbox.revision < prior.value.revision) throw new ReadRevisionBehind();
        const expected = Math.max(prior?.expectedRevision ?? 0, receiptRevision?.() ?? 0);
        return {
          value: sandbox,
          readVersion,
          ...sandboxLifecycleSample(sandbox, sandbox.revision < expected),
          expectedRevision: sandbox.revision < expected ? expected : undefined,
        };
      } finally {
        dispose();
      }
    },
  };
}
