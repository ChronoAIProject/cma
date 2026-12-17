import { ApiError } from '@cma/client';
import { useRef } from 'react';
import type { AgentSkillsView, CmaWebClient } from '../../api/client';
import { observeAuthority, type Observation } from '../authorizedObservation';
import { readIsDenied } from '../readPolicy';
import { useReadRuntime, useScheduledRead } from '../readScheduler';
import { resourceScopeId, useResourceAuthority } from '../resourceQuery';

export function useInstalledSkills(
  client: CmaWebClient,
  agentId: string,
  viewerId: string | undefined,
  active: boolean,
  recoveringInstallation: boolean,
) {
  const { epoch, subject } = useResourceAuthority();
  const ownerRefusals = useRef(0);
  const identity = [
    viewerId ?? subject ?? null,
    epoch,
    'manager',
    'agent',
    agentId,
    'installed-skills',
    resourceScopeId(client),
  ] as const;
  const runtime = useReadRuntime();
  return useScheduledRead<Observation<AgentSkillsView>>(
    {
      identity,
      resourceClass: 'operation',
      activity: 'idle',
      enabled: active && !!client.readAgentSkills,
      forgetOnDispose: true,
      async read(signal, _publish, previous, refusal) {
        const value = await observeAuthority<AgentSkillsView>({
          signal,
          read: async (signal) => ({ value: await client.readAgentSkills!(agentId, { signal }) }),
          previous: previous?.value,
          retry: { client: runtime.queryClient, scope: JSON.stringify(identity) },
          retryWhen: (error) => {
            if (error.status === 503 && error.code === 'agent_owner_unavailable') {
              return ++ownerRefusals.current < 3 || recoveringInstallation;
            }
            ownerRefusals.current = 0;
            return error.isRetryable;
          },
          authority: false,
        });
        signal.throwIfAborted();
        if (value.kind === 'authorized') {
          ownerRefusals.current = 0;
          return { value, activity: value.value.pending ? ('pending' as const) : undefined };
        }
        const { httpStatus, retryAt, transient } = value.error;
        if (httpStatus !== undefined && (readIsDenied(httpStatus) || httpStatus === 410))
          throw new ApiError(httpStatus, 'Skill installation status could not be loaded.');
        if (refusal && (transient || (httpStatus !== undefined && httpStatus >= 500)))
          throw refusal;
        return { value, refreshAt: retryAt };
      },
    },
    runtime,
  );
}
