import { raceWithAbortSignal } from '@cma/client';
import { isCancelledError, useQueryClient } from '@tanstack/react-query';
import { useCallback, useId, useLayoutEffect, useMemo, useRef } from 'react';
import { useQuerySession } from '../queryIdentity';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';

/** A read that an editor or download explicitly starts retains its own cancellation. */
export function useAgentDetailRequest(agentId: string, viewer?: string) {
  const queryClient = useQueryClient(useResourceQueryClient());
  const observer = useId();
  const { ready, subject, epoch, signal: sessionSignal } = useQuerySession();
  const scope = useMemo(
    () => ({ subject, viewer, epoch, agentId, sessionSignal, ready }),
    [subject, viewer, epoch, agentId, sessionSignal, ready],
  );
  const lifetime = useRef<{ scope: typeof scope; cancel: Set<() => void> } | undefined>(undefined);
  const serial = useRef(0);
  useLayoutEffect(() => {
    const current = { scope, cancel: new Set<() => void>() };
    lifetime.current = current;
    return () => {
      lifetime.current = undefined;
      for (const cancel of current.cancel) cancel();
    };
  }, [scope]);

  return useCallback(
    async <Value>(
      purpose: string,
      signal: AbortSignal | undefined,
      read: (signal: AbortSignal) => Promise<Value>,
    ): Promise<Value> => {
      if (!scope.ready || (scope.viewer && scope.subject && scope.viewer !== scope.subject))
        throw new DOMException('Agent read authority changed.', 'AbortError');
      const current = lifetime.current;
      if (current?.scope !== scope)
        throw new DOMException('Agent read is no longer active.', 'AbortError');
      signal?.throwIfAborted();
      const { sessionSignal } = scope;
      sessionSignal?.throwIfAborted();
      const queryKey = [
        scope.subject ?? scope.viewer ?? observer,
        scope.epoch,
        resourceScopeId(sessionSignal),
        'agent-detail-request',
        scope.agentId,
        purpose,
        observer,
        ++serial.current,
      ];
      const cancel = () => queryClient.removeQueries({ queryKey, exact: true });
      current.cancel.add(cancel);
      let response: { value: Value } | undefined;
      try {
        await queryClient.fetchQuery({
          queryKey,
          queryFn: async ({ signal: querySignal }) => {
            const inputs = [querySignal];
            if (signal) inputs.push(signal);
            if (sessionSignal) inputs.push(sessionSignal);
            const active = AbortSignal.any(inputs);
            response = { value: await raceWithAbortSignal(active, () => read(active)) };
            // Explicit reads can return a download or a browser control token.
            return true;
          },
          gcTime: 0,
          networkMode: 'always',
          retry: false,
        });
        signal?.throwIfAborted();
        sessionSignal?.throwIfAborted();
        if (lifetime.current !== current)
          throw new DOMException('Agent read is no longer active.', 'AbortError');
        if (!response) throw new Error('Agent read completed without a response.');
        return response.value;
      } catch (error) {
        if (isCancelledError(error)) {
          signal?.throwIfAborted();
          sessionSignal?.throwIfAborted();
          throw new DOMException('Agent read is no longer active.', 'AbortError');
        }
        throw error;
      } finally {
        current.cancel.delete(cancel);
        cancel();
      }
    },
    [observer, queryClient, scope],
  );
}
