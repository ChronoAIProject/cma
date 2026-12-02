import { useCallback, useMemo, useRef } from 'react';
import { ApiError, type AgentEnvironment } from '@cma/client';
import type { AgentFilesClient } from '../api/agentFiles';
import { useResourceQuery } from './resourceQuery';

export function useAgentEnvironment(
  client: AgentFilesClient | undefined,
  agentId: string,
  active: boolean,
  subject?: string,
  runtimeVersion?: string,
  recovery = false,
  authEpoch?: number,
) {
  const scope = useMemo(
    () => ({ client, agentId, subject, runtimeVersion, authEpoch }),
    [client, agentId, subject, runtimeVersion, authEpoch],
  );
  const observationScope = useMemo(() => ({ scope, active, recovery }), [scope, active, recovery]);
  const observed = useRef<{
    scope: typeof observationScope;
    value: AgentEnvironment;
    scheduledPendingRefresh: boolean;
  }>(undefined);
  const read = useMemo(() => {
    const { scope: current, active: enabled } = observationScope;
    if (!enabled || !current.client?.environment) return undefined;
    return async (signal: AbortSignal) => {
      try {
        const response = observationScope.recovery
          ? await current.client!.environment!(current.agentId, { signal }, true)
          : await current.client!.environment!(current.agentId, { signal });
        signal.throwIfAborted();
        if (response.agent_id !== current.agentId)
          throw new Error('Agent environment identity changed.');
        const previous =
          observed.current?.scope === observationScope ? observed.current : undefined;
        const value = retainBrowserObservation(response, previous?.value);
        const accessDeadline = value.access_revalidate_at;
        const pending =
          response.browser.reason === 'observation_pending' ||
          response.control.reason === 'observation_pending';
        const alreadyScheduled =
          previous?.scheduledPendingRefresh &&
          previous.value.runtime_incarnation === response.runtime_incarnation &&
          previous.value.policy_revision === response.policy_revision;
        // A recovery probe can succeed while the separate Screen cache is cold.
        // Use its original refresh hint once while the observation is pending.
        const refreshAt =
          accessDeadline !== undefined && (!value.recovery || (pending && !alreadyScheduled))
            ? value.revalidate_at
            : undefined;
        observed.current = {
          scope: observationScope,
          value,
          scheduledPendingRefresh: pending && Boolean(alreadyScheduled || refreshAt),
        };
        return {
          value,
          revalidateAt: accessDeadline === undefined ? value.revalidate_at : accessDeadline,
          refreshAt,
        };
      } catch (error) {
        signal.throwIfAborted();
        observed.current = undefined;
        if (error instanceof ApiError && error.status === 404) return { value: undefined };
        throw error;
      }
    };
  }, [observationScope]);
  const { state, reload, refreshing } = useResourceQuery(client, {
    key: [
      'environment',
      agentId,
      subject ?? null,
      runtimeVersion ?? null,
      authEpoch ?? null,
      recovery,
    ],
    read,
    retryWhen: ownerRetryDeadline,
    // A same-owner session recheck can remount the panel during Retry-After.
    retryKey: ['environment', agentId, subject ?? null, runtimeVersion ?? null, authEpoch ?? null],
    observerOwned: true,
  });
  const reloadEnvironment = useCallback(() => {
    observed.current = undefined;
    reload();
  }, [reload]);
  return { state, reload: reloadEnvironment, refreshing };
}

function retainBrowserObservation(current: AgentEnvironment, previous?: AgentEnvironment) {
  // An observation can be pending on a different replica even with the same
  // current access policy and runtime. Control always uses the current response.
  if (
    current.access_revalidate_at !== undefined &&
    current.browser.state === 'temporarily_unavailable' &&
    current.browser.reason === 'observation_pending' &&
    current.runtime_incarnation !== null &&
    previous?.runtime_incarnation === current.runtime_incarnation &&
    previous.policy_revision === current.policy_revision &&
    (previous.browser.state === 'available' || previous.browser.state === 'not_enabled')
  )
    return { ...current, browser: previous.browser };
  return current;
}

function ownerRetryDeadline(error: ApiError): boolean {
  return (
    error.status === 503 &&
    error.code === 'agent_owner_unavailable' &&
    error.retryAfterMs !== undefined
  );
}
