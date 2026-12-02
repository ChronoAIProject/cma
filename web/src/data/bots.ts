import { ApiError, type Bot } from '@cma/client';
import { focusManager, useQuery, useQueryClient, type QueryFunction } from '@tanstack/react-query';
import { denied, problem, type BotClient } from '../bots/model';
import { useLayoutEffect, useRef } from 'react';
import { useQuerySession } from './queryIdentity';

const sources = new WeakMap<BotClient, number>();
let nextSource = 0;

function botKey(viewer: string, client: BotClient, epoch: number) {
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

function useBotQuery<T>(queryKey: readonly unknown[], read: QueryFunction<T>) {
  const query = useQuery({
    queryKey,
    queryFn: async (context): Promise<BotRead<T>> => {
      try {
        return { value: await read(context) };
      } catch (error) {
        // Replace the cached record on denial so a later outage cannot reveal it again.
        if (error instanceof ApiError && denied(error)) return { denial: error };
        throw error;
      }
    },
    staleTime: 10_000,
    refetchInterval: 5_000,
    refetchOnWindowFocus: 'always',
  });
  const denial = query.data?.denial;
  const error = query.error ?? denial;
  return {
    value: query.data?.value,
    error: error === undefined ? undefined : problem(error),
    fresh: query.isSuccess && !query.isStale && !query.isFetching && denial === undefined,
    denial,
    reload: () => {
      if (focusManager.isFocused()) void query.refetch({ cancelRefetch: false });
    },
  };
}

export function useBots(viewer: string, client: BotClient, after: string | undefined) {
  const { epoch } = useQuerySession();
  return useBotQuery(botKeys.list(botKey(viewer, client, epoch), after), ({ signal }) =>
    client.bots.list({ after, limit: 50, timeoutMs: readDeadline, signal }),
  );
}

export function useBot(viewer: string, client: BotClient, id: string) {
  const queryClient = useQueryClient();
  const { epoch, ready, signal: session } = useQuerySession();
  const committedEpoch = useRef<number | undefined>(undefined);
  useLayoutEffect(() => {
    committedEpoch.current = ready ? epoch : undefined;
    return () => {
      committedEpoch.current = undefined;
    };
  }, [epoch, ready, session]);
  const scope = botKey(viewer, client, epoch);
  const queryKey = botKeys.detail(scope, id);
  const current = useBotQuery(queryKey, ({ signal }) =>
    client.bots.get(id, { timeoutMs: readDeadline, signal }),
  );
  return {
    ...current,
    acceptCommand: async (value: Bot, signal: AbortSignal) => {
      if (committedEpoch.current !== epoch || session?.aborted || signal.aborted) return;
      // An observation started before the command can carry the previous state.
      await queryClient.cancelQueries({ queryKey, exact: true });
      if (committedEpoch.current !== epoch || session?.aborted || signal.aborted) return;
      const observed = queryClient.getQueryData<BotRead<Bot>>(queryKey);
      if (observed?.denial === undefined)
        queryClient.setQueryData<BotRead<Bot>>(queryKey, { value }, { updatedAt: 0 });
      void queryClient.invalidateQueries({ queryKey, exact: true });
      void queryClient.invalidateQueries({ queryKey: botKeys.lists(scope) });
    },
  };
}

export function useBotConnections(viewer: string, client: BotClient) {
  const { epoch } = useQuerySession();
  return useBotQuery(botKeys.connections(botKey(viewer, client, epoch)), ({ signal }) =>
    client.bots.connections({ timeoutMs: readDeadline, signal }),
  );
}
