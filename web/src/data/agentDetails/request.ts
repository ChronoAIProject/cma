import { raceWithAbortSignal } from '@cma/client';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useId, useLayoutEffect, useMemo, useRef } from 'react';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';

/** A read that an editor or download explicitly starts retains its own cancellation. */
export function useAgentDetailRequest(agentId: string, viewer?: string) {
  const queryClient = useQueryClient(useResourceQueryClient());
  const observer = useId();
  const { ready, subject, epoch, signal: sessionSignal } = useQuerySession();
  const scope = useMemo(
    () => ({ subject, viewer, epoch, agentId, sessionSignal, ready }),
    [subject, viewer, epoch, agentId, sessionSignal, ready],
  );
  const lifetime = useRef<{ scope: typeof scope; controller: AbortController } | undefined>(
    undefined,
  );
  const serial = useRef(0);
  useLayoutEffect(() => {
    const current = new AbortController();
    lifetime.current = { scope, controller: current };
    return () => {
      current.abort();
      lifetime.current = undefined;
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
      const inputs = [current.controller.signal];
      if (signal) inputs.push(signal);
      if (scope.sessionSignal) inputs.push(scope.sessionSignal);
      const request = AbortSignal.any(inputs);
      request.throwIfAborted();
      const queryKey = [
        scope.subject ?? scope.viewer ?? observer,
        scope.epoch,
        'agent-detail-request',
        scope.agentId,
        purpose,
        observer,
        ++serial.current,
      ];
      let response: { value: Value } | undefined;
      try {
        await queryClient.fetchQuery({
          queryKey,
          queryFn: async ({ signal: querySignal }) => {
            const active = AbortSignal.any([request, querySignal]);
            response = { value: await raceWithAbortSignal(active, () => read(active)) };
            // Explicit reads can return a download or a browser control token.
            return true;
          },
          gcTime: 0,
          networkMode: 'always',
          retry: false,
        });
        request.throwIfAborted();
        if (!response) throw new Error('Agent read completed without a response.');
        return response.value;
      } finally {
        queryClient.removeQueries({ queryKey, exact: true });
      }
    },
    [observer, queryClient, scope],
  );
}
