import { useIsFetching, useQueryClient } from '@tanstack/react-query';
import { raceWithAbortSignal } from '@cma/client';
import { useCallback, useId, useLayoutEffect, useMemo } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

export function useReviewConfirmation(
  agentId: string,
  binding: string,
  files: AgentFilesClient | undefined,
  allowed: boolean,
) {
  const client = useQueryClient(useResourceQueryClient());
  const { subject, session, epoch, enabled } = useResourceAuthority();
  const observer = useId();
  const sessionScope = resourceScopeId(session);
  const queryKey = useMemo(
    () => [
      subject ?? observer,
      epoch,
      'review-confirmation',
      agentId,
      binding,
      resourceScopeId(files),
      sessionScope,
      observer,
    ],
    [subject, epoch, agentId, binding, files, sessionScope, observer],
  );
  const cancel = useCallback(
    () => client.removeQueries({ queryKey, exact: true }),
    [client, queryKey],
  );
  const available = enabled && allowed;
  useLayoutEffect(() => {
    if (!available) cancel();
    return cancel;
  }, [available, cancel]);

  const preparing = useIsFetching({ queryKey, exact: true }, client) > 0;
  async function run(
    accept: (
      value: Awaited<ReturnType<NonNullable<AgentFilesClient['environment']>>>,
      signal: AbortSignal,
    ) => void,
    fail: () => void,
  ) {
    if (
      !available ||
      !files?.environment ||
      client.getQueryState(queryKey)?.fetchStatus === 'fetching'
    )
      return;
    let request: AbortSignal | undefined;
    try {
      // The key includes the session's stable ID so the signal stays out of the cache key.
      // eslint-disable-next-line @tanstack/query/exhaustive-deps
      await client.fetchQuery({
        queryKey,
        queryFn: async ({ signal }) => {
          const active = session ? AbortSignal.any([session, signal]) : signal;
          request = active;
          const result = await raceWithAbortSignal(active, () =>
            files.environment!(agentId, { signal: active }, true),
          );
          active.throwIfAborted();
          accept(result, active);
          return true;
        },
        gcTime: Infinity,
        networkMode: 'always',
        retry: false,
      });
    } catch {
      if (request && !request.aborted) fail();
    } finally {
      // A cancelled read may have been replaced while its promise settled.
      if (request && client.getQueryState(queryKey)?.fetchStatus !== 'fetching') cancel();
    }
  }

  return { preparing, cancel, run };
}
