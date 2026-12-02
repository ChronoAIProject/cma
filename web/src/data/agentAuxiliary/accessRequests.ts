import { useEffect, useMemo, useRef, useState } from 'react';
import {
  accessRequests,
  AgentAccessError,
  type AgentAccessRequest,
} from '../../agent/accessRequests';
import { observeAccessRequests } from '../../agent/accessRequestObservation';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

export function useAccessRequests(
  agentId: string,
  owner: string | undefined,
  enabled: boolean,
  running: boolean,
  eventRevision: string | number,
) {
  const queries = useResourceQueryClient();
  const { enabled: authorized, subject, epoch, session } = useResourceAuthority();
  const ready = enabled && authorized && (subject === undefined || subject === owner);
  const scope = useMemo(
    () => ({ agentId, owner, epoch, session, ready }),
    [agentId, owner, epoch, session, ready],
  );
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
      read: async (intent) => {
        const authority = scope.session ? AbortSignal.any([intent, scope.session]) : intent;
        authority.throwIfAborted();
        const queryKey = [
          scope.owner,
          'agent-access-requests',
          scope.epoch,
          scope.agentId,
          resourceScopeId(intent),
        ];
        try {
          return await queries.fetchQuery({
            queryKey,
            queryFn: ({ signal }) =>
              accessRequests.list(scope.agentId, AbortSignal.any([authority, signal])),
            retry: false,
            gcTime: Infinity,
            staleTime: 0,
            networkMode: 'always',
          });
        } finally {
          queries.removeQueries({ queryKey, exact: true });
        }
      },
      publish: (requests) => setState({ scope, requests }),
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
  }, [queries, scope]);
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
                request.id === value.id ? value : request,
              ),
            }
          : previous,
      ),
  };
}
