import { useCallback } from 'react';
import type { CmaWebClient } from '../api/client';
import { ApiError, type EffectiveAccess } from '@cma/client';
import type { ResourceViewsClient } from '../resources/client';
import { loadSharedAgentAccess, SharedAgentAccessChangedError } from '../resources/loadSharedAgent';
import { resourceScopeId, useResourceAuthority, useResourceQuery } from './resourceQuery';
import { useReadRuntime, watchRecovery } from './readScheduler';
function accessDeadline(
  access: EffectiveAccess,
  started: number,
  capability: 'manage_bridge' | 'view_artifacts',
) {
  const value = Math.min(
    started + 55_000,
    access.revalidate_at == null ? Infinity : Date.parse(access.revalidate_at),
  );
  if (!access.capabilities.includes(capability) || !Number.isFinite(value) || value <= Date.now())
    throw new Error(
      capability === 'manage_bridge'
        ? 'Current access does not allow channel history.'
        : 'Current access does not allow these artifacts.',
    );
  return value;
}
export async function authorizedArtifacts<Value>(
  client: ResourceViewsClient,
  id: string,
  signal: AbortSignal,
  read: () => Promise<Value>,
) {
  const started = Date.now();
  const initial = await client.resourceAccess.effective('agent', id, { signal });
  const expires = accessDeadline(initial, started, 'view_artifacts');
  signal.throwIfAborted();
  const value = await read();
  signal.throwIfAborted();
  const current = await client.resourceAccess.effective('agent', id, { signal });
  signal.throwIfAborted();
  const finalDeadline = Math.min(expires, accessDeadline(current, started, 'view_artifacts'));
  if (current.policy_revision !== initial.policy_revision || finalDeadline <= Date.now())
    throw new Error('Artifact access changed. Refresh to check current access.');
  return { value, revalidateAt: new Date(finalDeadline).toISOString() };
}

export function useArtifactAccess(client: ResourceViewsClient, id: string) {
  return useResourceQuery(client, {
    // Artifact permissions do not authorize publishing the Agent's detail or hierarchy rows.
    key: ['artifact-access', id],
    read: async (signal) => {
      const value = await client.resourceAccess.effective('agent', id, { signal });
      return { value, revalidateAt: value.revalidate_at };
    },
  });
}

export function useChannelHistory(
  client: ResourceViewsClient,
  id: string,
  cursor: string | undefined,
  enabled: boolean,
) {
  return useResourceQuery(client, {
    key: ['channel-history', id, cursor ?? null],
    read: !enabled
      ? undefined
      : async (signal: AbortSignal) => {
          const started = Date.now();
          const initial = await client.resourceAccess.effective('agent', id, { signal });
          const expires = accessDeadline(initial, started, 'manage_bridge');
          const value = await client.agents.channelUsageHistory(id, {
            cursor,
            limit: 20,
            signal,
          });
          signal.throwIfAborted();
          const current = await client.resourceAccess.effective('agent', id, { signal });
          const finalDeadline = Math.min(
            expires,
            accessDeadline(current, started, 'manage_bridge'),
          );
          if (current.policy_revision !== initial.policy_revision || finalDeadline <= Date.now())
            throw new Error('Channel access changed. Refresh to check your current access.');
          return { value, revalidateAt: new Date(finalDeadline).toISOString() };
        },
  });
}

export function useAgentArtifacts(
  client: ResourceViewsClient,
  id: string,
  cursor: string | undefined,
  enabled: boolean,
  onAccessChanged?: () => void,
) {
  return useResourceQuery(client, {
    key: ['artifacts', id, cursor ?? null],
    read: !enabled
      ? undefined
      : async (signal: AbortSignal) => {
          try {
            return await authorizedArtifacts(client, id, signal, () =>
              client.agents.listArtifacts(id, { cursor, limit: 20, signal }),
            );
          } catch (error) {
            if (
              !signal.aborted &&
              error instanceof ApiError &&
              [401, 403, 404, 409].includes(error.status)
            )
              onAccessChanged?.();
            throw error;
          }
        },
  });
}

export function useChannelUsage(client: ResourceViewsClient, id: string) {
  return useResourceQuery(client, {
    resourceClass: 'usage',
    key: ['channel-usage', id],
    read: async (signal: AbortSignal) => {
      const value = await client.agents.channelUsage(id, { signal });
      return { value };
    },
  });
}

export function useSharedAgentHistory(
  client: ResourceViewsClient,
  agentId: string,
  onAccessChanged: () => void,
) {
  return useResourceQuery(client, {
    key: ['shared-agent-history', agentId],
    read: async (signal: AbortSignal) => {
      try {
        return await loadSharedAgentAccess(client, agentId, signal);
      } catch (error) {
        if (
          !signal.aborted &&
          (error instanceof SharedAgentAccessChangedError ||
            (error instanceof ApiError && [401, 403, 404, 409].includes(error.status)))
        )
          onAccessChanged();
        throw error;
      }
    },
  });
}

/** Rebuild the durable snapshot after disconnect before opening a new live tail. */
export function useSharedAgentReplayRecovery(
  web: CmaWebClient,
  client: ResourceViewsClient,
  agentId: string,
  viewerId?: string,
) {
  const runtime = useReadRuntime();
  const { subject, epoch } = useResourceAuthority();
  return useCallback(
    (authority: string, revision: number, recover: () => void) =>
      watchRecovery<boolean>(
        runtime,
        {
          identity: [
            subject ?? viewerId ?? null,
            epoch,
            'manager',
            'agent',
            agentId,
            'shared-live-recovery',
            resourceScopeId(web),
            resourceScopeId(client),
            authority,
            revision,
          ],
          notBefore: Date.now() + 5000,
        },
        async (_signal, publish) => {
          publish(true);
          return undefined;
        },
        recover,
      ).dispose,
    [runtime, subject, epoch, agentId, web, client, viewerId],
  );
}
