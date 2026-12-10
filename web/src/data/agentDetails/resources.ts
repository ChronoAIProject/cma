import { ApiError, type AgentResources } from '@cma/client';
import { useMemo, useRef } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useQuerySession } from '../queryIdentity';
import { useResourceQuery } from '../resourceQuery';

interface ResourceReading {
  readonly reading?: AgentResources;
  readonly cpu?: number;
  readonly unsupported?: boolean;
}

export function cpuMillis(
  previous: AgentResources | undefined,
  current: AgentResources,
): number | undefined {
  if (
    previous === undefined ||
    previous.sandbox_id !== current.sandbox_id ||
    previous.cpu_usage_usec === null ||
    current.cpu_usage_usec === null ||
    current.uptime_ms <= previous.uptime_ms ||
    current.cpu_usage_usec < previous.cpu_usage_usec
  )
    return undefined;
  return (
    (current.cpu_usage_usec - previous.cpu_usage_usec) / (current.uptime_ms - previous.uptime_ms)
  );
}

export function useAgentResourceReadings(
  client: CmaWebClient,
  agentId: string | undefined,
  sandboxId: string,
  runtimeVersion: string | undefined,
): (Omit<ResourceReading, 'unsupported'> & { readonly error?: string }) | undefined {
  const { epoch, signal: sessionSignal } = useQuerySession();
  const scope = useMemo(
    () => ({ client, agentId, sandboxId, runtimeVersion, epoch, sessionSignal }),
    [client, agentId, sandboxId, runtimeVersion, epoch, sessionSignal],
  );
  const previous = useRef<{ scope: typeof scope; reading: AgentResources } | undefined>(undefined);
  const read = useMemo(() => {
    if (runtimeVersion === undefined || agentId === undefined) return undefined;
    return async (signal: AbortSignal) => {
      let reading: AgentResources;
      try {
        reading = await client.readAgentResources(agentId, { signal });
        signal.throwIfAborted();
      } catch (error) {
        signal.throwIfAborted();
        previous.current = undefined;
        if (error instanceof ApiError) {
          if (error.code === 'agent_resources_unsupported')
            return { value: { unsupported: true as const } };
          throw error;
        }
        throw new TypeError('Usage readings are unavailable right now.', { cause: error });
      }
      if (reading.agent_id !== agentId || reading.sandbox_id !== sandboxId) {
        previous.current = undefined;
        throw new Error('Resource identity mismatch');
      }
      const cpu = cpuMillis(
        previous.current?.scope === scope ? previous.current.reading : undefined,
        reading,
      );
      previous.current = { scope, reading };
      return { value: { reading, cpu }, refreshAt: new Date(Date.now() + 5000).toISOString() };
    };
  }, [agentId, client, runtimeVersion, sandboxId, scope]);
  const { state } = useResourceQuery<ResourceReading>(client, {
    key: ['agent-resources', agentId ?? null, sandboxId, runtimeVersion ?? null],
    read,
    retainStale: true,
    observerOwned: true,
  });
  if (state.status === 'ready') {
    if (state.value.unsupported) return { error: 'This Sandbox does not report usage readings.' };
    return {
      ...state.value,
      error: state.refreshError ? 'Last reading; reconnecting' : undefined,
    };
  }
  if (state.status === 'error')
    return {
      error:
        state.httpStatus === 403
          ? 'Resources are not permitted for this Agent'
          : 'Usage readings are unavailable right now. Your Agent keeps working.',
    };
}

export function useAgentSandboxCapacity(
  client: CmaWebClient,
  sandboxId: string,
  agentId: string | undefined,
  runtimeVersion: string | undefined,
  active: boolean,
) {
  const read = useMemo(
    () =>
      active
        ? async (signal: AbortSignal) => ({
            value: await client.readSandboxAllocation(sandboxId, { signal }),
          })
        : undefined,
    [active, client, sandboxId],
  );
  const { state } = useResourceQuery(client, {
    key: ['agent-sandbox-capacity', agentId ?? null, sandboxId, runtimeVersion ?? null],
    read,
    observerOwned: true,
  });
  return state.status === 'ready' ? state.value : undefined;
}
