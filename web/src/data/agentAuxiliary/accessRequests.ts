import { useEffect, useRef, useState } from 'react';
import { accessRequests, type AgentAccessRequest } from '../../agent/accessRequests';
import { useScheduledRead } from '../readScheduler';
import { useResourceAuthority } from '../resourceQuery';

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
  const { observation, refresh } = useScheduledRead({
    identity: [owner ?? null, epoch, 'manager', 'agent', agentId, 'access-requests'],
    resourceClass: 'accessRequests',
    activity: running ? 'running' : 'idle',
    enabled: ready,
    read: async (signal) => {
      const value = await accessRequests.list(agentId, signal);
      return {
        value,
        activity: value.some(
          ({ status }) => status === 'pending' || status === 'connecting' || status === 'applying',
        )
          ? 'pending'
          : undefined,
      };
    },
  });
  const result =
    observation.kind === 'ready'
      ? observation.result
      : observation.kind === 'error'
        ? observation.retained
        : undefined;
  const [overrides, setOverrides] = useState<{
    source: typeof result;
    values: ReadonlyMap<string, AgentAccessRequest>;
  }>();
  const requests = result?.value ?? [];
  const observed = useRef({ running, eventRevision });
  useEffect(() => {
    if (running && !observed.current.running) refresh('mutation');
    else if (running && observed.current.eventRevision !== eventRevision) refresh('event');
    observed.current = { running, eventRevision };
  }, [running, eventRevision, refresh]);

  return {
    requests:
      overrides && result && overrides.source === result
        ? requests.map((request) => overrides.values.get(request.id) ?? request)
        : requests,
    error: ready && observation.kind === 'error' ? ('unavailable' as const) : undefined,
    refresh: () => refresh('user'),
    update: (value: AgentAccessRequest) => {
      if (!result) return;
      setOverrides((previous) => {
        const values = new Map(previous?.source === result ? previous.values : []);
        values.set(value.id, value);
        return { source: result, values };
      });
    },
  };
}
