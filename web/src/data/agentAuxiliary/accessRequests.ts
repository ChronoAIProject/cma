import { useEffect, useRef } from 'react';
import { accessRequests, type AgentAccessRequest } from '../../agent/accessRequests';
import { useScheduledRead, type ReadResult } from '../readScheduler';
import { useResourceAuthority } from '../resourceQuery';

const progress = {
  pending: 0,
  connecting: 1,
  applying: 2,
  succeeded: 3,
  denied: 3,
  failed: 3,
} satisfies Record<AgentAccessRequest['status'], number>;

function currentRequest(previous: AgentAccessRequest | undefined, observed: AgentAccessRequest) {
  if (!previous || previous.status === observed.status) return observed;
  return progress[previous.status] >= progress[observed.status] ? previous : observed;
}

function accessReadResult(
  value: readonly AgentAccessRequest[],
): ReadResult<readonly AgentAccessRequest[]> {
  return {
    value,
    activity: value.some(({ status }) => progress[status] < progress.succeeded)
      ? 'pending'
      : undefined,
  };
}

export function useAccessRequests(
  agentId: string,
  owner: string | undefined,
  enabled: boolean,
  running: boolean,
  eventRevision: string | number,
) {
  const { enabled: authorized, subject, epoch } = useResourceAuthority();
  const ready =
    enabled && authorized && owner !== undefined && (subject === undefined || subject === owner);
  const { observation, refresh, updateResult } = useScheduledRead<readonly AgentAccessRequest[]>({
    identity: [owner ?? null, epoch, 'manager', 'agent', agentId, 'access-requests'],
    resourceClass: 'accessRequests',
    activity: running ? 'running' : 'idle',
    enabled: ready,
    read: async (signal, _publish, previous, refusal) => {
      const observed = await accessRequests.list(agentId, signal);
      const retained = new Map(
        refusal ? [] : previous?.value.map((request) => [request.id, request]),
      );
      return accessReadResult(
        observed.map((request) => currentRequest(retained.get(request.id), request)),
      );
    },
  });
  const result =
    observation.kind === 'ready'
      ? observation.result
      : observation.kind === 'error'
        ? observation.retained
        : undefined;
  const requests = ready ? (result?.value ?? []) : [];
  const observed = useRef({ running, eventRevision });
  useEffect(() => {
    if (running && !observed.current.running) refresh('mutation');
    else if (running && observed.current.eventRevision !== eventRevision) refresh('event');
    observed.current = { running, eventRevision };
  }, [running, eventRevision, refresh]);

  return {
    requests,
    error: ready && observation.kind === 'error' ? ('unavailable' as const) : undefined,
    refresh: () => refresh('user'),
    update: (value: AgentAccessRequest) => {
      if (value.agent_id !== agentId) return;
      updateResult((current) => {
        const observed = current.value.find((request) => request.id === value.id);
        if (!observed) return current;
        const decision = currentRequest(observed, value);
        if (decision === observed) return current;
        const next = current.value.map((request) => (request.id === value.id ? decision : request));
        return { ...current, ...accessReadResult(next) };
      });
    },
  };
}
