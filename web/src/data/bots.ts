import { useContext } from 'react';
import { ApiError, type Bot } from '@cma/client';
import { focusManager, hashKey, useQuery, useQueryClient } from '@tanstack/react-query';
import { QueryIdentity, runQueryRead, type QueryAuthority } from './queryIdentity';
import {
  clearObservedRetryFloor,
  rememberRetryFloor,
  retryFloor,
  waitForRetryFloor,
} from './authorizedRetry';
import { readRetryDelay } from '../agent/transport/readRetry';
import { denied, problem, type BotClient } from '../bots/model';

const sources = new WeakMap<BotClient, number>();
let nextSource = 0;

function botKey(viewer: string, epoch: number, client: BotClient) {
  // A replacement client must revalidate even when the viewer and route are the same.
  let source = sources.get(client);
  if (source === undefined) {
    source = nextSource++;
    sources.set(client, source);
  }
  return [viewer, 'bots', epoch, source] as const;
}

const botKeys = {
  lists: (scope: ReturnType<typeof botKey>) => [...scope, 'list'] as const,
  list: (scope: ReturnType<typeof botKey>, after: string | undefined) =>
    [...botKeys.lists(scope), after ?? null] as const,
  detail: (scope: ReturnType<typeof botKey>, id: string) => [...scope, 'detail', id] as const,
  connections: (scope: ReturnType<typeof botKey>) => [...scope, 'connections'] as const,
};

type BotRead<T> = { value: T; denial?: never } | { value?: never; denial: ApiError };
const readDeadline = 15_000;

function useBotQuery<T>(
  authority: QueryAuthority,
  queryKey: readonly unknown[],
  read: (signal: AbortSignal) => Promise<T>,
) {
  const cache = useQueryClient();
  const retryScope = hashKey(queryKey);
  // The scope includes the authorization epoch and the requested Bot inputs.
  // eslint-disable-next-line @tanstack/query/exhaustive-deps
  const query = useQuery({
    queryKey,
    enabled: authority.ready,
    queryFn: ({ signal }) =>
      runQueryRead(authority, signal, async (request): Promise<BotRead<T>> => {
        const observedFloor = retryFloor(cache, retryScope);
        await waitForRetryFloor(cache, retryScope, request);
        const observedFloor = retryFloor(cache, retryScope);
        try {
          const value = await read(request);
          request.throwIfAborted();
          clearObservedRetryFloor(cache, retryScope, observedFloor);
          return { value };
        } catch (error) {
          request.throwIfAborted();
          if (
            error instanceof ApiError &&
            error.isRetryable &&
            (error.status === 429 || error.retryAfterMs)
          ) {
            // A polling or user-triggered fetch can start a new Query retryer.
            const failures = (retryFloor(cache, retryScope)?.failures ?? 0) + 1;
            rememberRetryFloor(cache, retryScope, {
              retryAt: Date.now() + readRetryDelay(error, failures),
              failures,
              httpStatus: error.status,
            });
          } else {
            clearObservedRetryFloor(cache, retryScope, observedFloor);
          }
          // Replace the cached record on denial so a later outage cannot reveal it again.
          if (error instanceof ApiError && denied(error)) return { denial: error };
          throw error;
        }
      }),
    staleTime: 10_000,
    refetchInterval: 5_000,
    refetchOnWindowFocus: 'always',
  });
  const data = authority.ready ? query.data : undefined;
  const denial = data?.denial;
  const error = authority.ready ? (query.error ?? denial) : undefined;
  return {
    value: data?.value,
    error: error === undefined ? undefined : problem(error),
    fresh:
      authority.ready &&
      query.isSuccess &&
      !query.isStale &&
      !query.isFetching &&
      denial === undefined,
    denial,
    reload: () => {
      if (authority.canRead() && focusManager.isFocused())
        void query.refetch({ cancelRefetch: false });
    },
  };
}

export function useBots(viewer: string, client: BotClient, after: string | undefined) {
  const authority = useContext(QueryIdentity);
  return useBotQuery(
    authority,
    botKeys.list(botKey(viewer, authority.epoch, client), after),
    (signal) => client.bots.list({ after, limit: 50, timeoutMs: readDeadline, signal }),
  );
}

export function useBot(viewer: string, client: BotClient, id: string) {
  const queryClient = useQueryClient();
  const authority = useContext(QueryIdentity);
  const scope = botKey(viewer, authority.epoch, client);
  const queryKey = botKeys.detail(scope, id);
  const current = useBotQuery(authority, queryKey, (signal) =>
    client.bots.get(id, { timeoutMs: readDeadline, signal }),
  );
  return {
    ...current,
    acceptCommand: async (value: Bot, signal: AbortSignal) => {
      // An observation started before the command can carry the previous state.
      if (signal.aborted || !authority.canRead()) return;
      await queryClient.cancelQueries({ queryKey, exact: true });
      if (signal.aborted || !authority.canRead()) return;
      const observed = queryClient.getQueryData<BotRead<Bot>>(queryKey);
      if (observed?.denial === undefined)
        queryClient.setQueryData<BotRead<Bot>>(queryKey, { value }, { updatedAt: 0 });
      void queryClient.invalidateQueries({ queryKey, exact: true });
      void queryClient.invalidateQueries({ queryKey: botKeys.lists(scope) });
    },
  };
}

export function useBotConnections(viewer: string, client: BotClient) {
  const authority = useContext(QueryIdentity);
  return useBotQuery(
    authority,
    botKeys.connections(botKey(viewer, authority.epoch, client)),
    (signal) => client.bots.connections({ timeoutMs: readDeadline, signal }),
  );
}
