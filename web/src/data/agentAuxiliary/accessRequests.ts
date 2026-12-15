import { useEffect, useMemo, useRef, useState } from 'react';
import {
  accessRequests,
  AgentAccessError,
  type AgentAccessRequest,
} from '../../agent/accessRequests';
import { observeAccessRequests } from '../../agent/accessRequestObservation';
import { useAgentDetailRequest } from '../agentDetails/request';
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
  return previous && progress[previous.status] > progress[observed.status] ? previous : observed;
}

export function useAccessRequests(
  agentId: string,
  owner: string | undefined,
  enabled: boolean,
  running: boolean,
  eventRevision: string | number,
) {
  const read = useAgentDetailRequest(agentId, owner);
  const { enabled: authorized, subject, session } = useResourceAuthority();
  const ready = enabled && authorized && (subject === undefined || subject === owner);
  const scope = useMemo(() => ({ agentId, read, session, ready }), [agentId, read, session, ready]);
  const [state, setState] = useState<{
    scope: typeof scope;
    requests: readonly AgentAccessRequest[];
    error?: string;
  }>();
  const observer = useRef<ReturnType<typeof observeAccessRequests> | undefined>(undefined);
  const observedRevision = useRef(eventRevision);
  const currentRunning = useRef(running);
  useEffect(() => {
    const started = !currentRunning.current && running;
    currentRunning.current = running;
    if (started) observer.current?.refresh();
  }, [running]);
  useEffect(() => {
    if (!scope.ready) return;
    const next = observeAccessRequests({
      running: () => currentRunning.current,
      read: (intent) =>
        scope.read('access-requests', intent, (signal) =>
          accessRequests.list(scope.agentId, signal),
        ),
      publish: (requests) =>
        setState((previous) => {
          const retained = new Map(
            previous?.scope === scope
              ? previous.requests.map((request) => [request.id, request])
              : [],
          );
          return {
            scope,
            requests: requests.map((request) => currentRequest(retained.get(request.id), request)),
          };
        }),
      failed: (cause) => {
        if (scope.session?.aborted) return;
        const refused = cause instanceof AgentAccessError && [401, 403, 404].includes(cause.status);
        setState((previous) => ({
          scope,
          requests: !refused && previous?.scope === scope ? previous.requests : [],
          error:
            cause instanceof Error ? cause.message : 'Agent access requests could not be checked.',
        }));
      },
    });
    observer.current = next;
    return () => {
      next.dispose();
      observer.current = undefined;
    };
  }, [scope]);
  useEffect(() => {
    if (observedRevision.current !== eventRevision) {
      observedRevision.current = eventRevision;
      if (running) observer.current?.hint();
    }
  }, [eventRevision, running]);
  return {
    requests: ready && state?.scope === scope ? state.requests : [],
    error: ready && state?.scope === scope ? state.error : undefined,
    refresh: () => observer.current?.refresh(),
    update: (value: AgentAccessRequest) =>
      setState((previous) =>
        previous?.scope === scope
          ? {
              ...previous,
              requests: previous.requests.map((request) =>
                request.id === value.id ? currentRequest(request, value) : request,
              ),
            }
          : previous,
      ),
  };
}
