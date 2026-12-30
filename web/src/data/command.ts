import {
  useMutation,
  type MutationKey,
  type QueryClient,
  type QueryFilters,
} from '@tanstack/react-query';
import { useCallback, useLayoutEffect, useMemo, useRef } from 'react';
import { createRequestCancellation, retryDelay } from '@cma/client';
import { useResourceAuthority, useResourceQueryClient } from './resourceQuery';

interface CommandContext {
  readonly signal: AbortSignal;
  readonly idempotencyKey: string;
}

interface CommandOptions<Input, Output> {
  readonly send: (input: Input, context: CommandContext) => Promise<Output>;
  readonly retry?: (failures: number, error: unknown) => boolean;
  readonly invalidate?: readonly QueryFilters[];
}

interface Attempt<Input, Output> {
  readonly input: Input;
  readonly context: CommandContext;
  readonly send: CommandOptions<Input, Output>['send'];
}

/** The lifetime of an admitted command. It also ends with the `session`, if there is one. */
export function commandRequest(session?: AbortSignal) {
  const controller = createRequestCancellation();
  const signal = session ? AbortSignal.any([controller.signal, session]) : controller.signal;
  return { controller, signal };
}

/** Each invocation owns its variables. Only TanStack retries replay them automatically. */
export function useSessionMutation<Input, Output>({
  send,
  retry,
  invalidate,
}: CommandOptions<Input, Output>) {
  const client = useResourceQueryClient();
  const { subject, epoch, session, enabled } = useResourceAuthority();
  const authority = useMemo(
    () => ({ subject, epoch, session, enabled }),
    [subject, epoch, session, enabled],
  );
  const committed = useRef<typeof authority | undefined>(undefined);
  const active = useRef<AbortController | undefined>(undefined);

  useLayoutEffect(() => {
    committed.current = authority;
    return () => {
      committed.current = undefined;
      active.current?.abort();
      active.current = undefined;
    };
  }, [authority]);

  const { isPending, mutateAsync, variables } = useMutation(
    {
      mutationFn: async ({ input, context, send }: Attempt<Input, Output>) => {
        context.signal.throwIfAborted();
        const result = await send(input, context);
        context.signal.throwIfAborted();
        return result;
      },
      networkMode: 'always',
      gcTime: 0,
      retry: (failures, error) =>
        active.current !== undefined &&
        !(error instanceof DOMException && error.name === 'AbortError') &&
        (retry?.(failures, error) ?? false),
      retryDelay: (attempt, error) => retryDelay(error, attempt + 1, 'read'),
    },
    client,
  );

  const run = useCallback(
    async (input: Input, retainedKey?: string) => {
      if (!authority.enabled || authority.session?.aborted || committed.current !== authority)
        throw new DOMException('Command authority changed.', 'AbortError');
      if (active.current) throw new Error('Command is already pending.');
      const { controller, signal } = commandRequest(authority.session);
      const idempotencyKey = retainedKey ?? crypto.randomUUID();
      active.current = controller;
      try {
        const result = await mutateAsync({ input, context: { signal, idempotencyKey }, send });
        signal.throwIfAborted();
        if (committed.current !== authority)
          throw new DOMException('Command authority changed.', 'AbortError');
        for (const filter of invalidate ?? []) void client?.invalidateQueries(filter);
        return result;
      } finally {
        if (active.current === controller) active.current = undefined;
      }
    },
    [authority, client, invalidate, mutateAsync, send],
  );

  return { run, isPending, input: variables?.input };
}

/** Independent commands, such as uploads and votes, each retain their own cancellation. */
export function useConcurrentCommands(
  queryClient?: QueryClient,
  { finishAdmittedOnReadRefresh = false }: { finishAdmittedOnReadRefresh?: boolean } = {},
) {
  const fallback = useResourceQueryClient();
  const client = queryClient ?? fallback;
  const { subject, epoch, session, enabled } = useResourceAuthority();
  const admission = useRef({ session, enabled });
  useLayoutEffect(() => {
    admission.current = { session, enabled };
  }, [session, enabled]);
  // An admitted write can settle during a read recheck, but owner and epoch
  // changes still cancel its lifetime.
  const cancellationSession = finishAdmittedOnReadRefresh ? undefined : session;
  const cancellationEnabled = finishAdmittedOnReadRefresh || enabled;
  const authority = useMemo(
    () => ({ subject, epoch, cancellationSession, cancellationEnabled }),
    [subject, epoch, cancellationSession, cancellationEnabled],
  );
  const current = useRef<typeof authority | undefined>(undefined);
  const active = useRef(new Set<AbortController>());
  useLayoutEffect(() => {
    current.current = authority;
    const controllers = active.current;
    return () => {
      current.current = undefined;
      for (const controller of controllers) controller.abort();
      controllers.clear();
    };
  }, [authority]);

  return useCallback(
    function start<Value>(
      send: (signal: AbortSignal) => Promise<Value>,
      mutationKey?: MutationKey,
    ) {
      const { controller, signal } = commandRequest(authority.cancellationSession);
      const cancel = () => controller.abort();
      const access = admission.current;
      if (
        !client ||
        !access.enabled ||
        access.session?.aborted ||
        current.current !== authority ||
        signal.aborted
      ) {
        cancel();
        return { signal, cancel, result: Promise.reject(signal.reason) as Promise<Value> };
      }
      active.current.add(controller);
      const cache = client.getMutationCache();
      const mutation = cache.build<Value, unknown, void, unknown>(client, {
        mutationKey,
        mutationFn: async () => {
          signal.throwIfAborted();
          const value = await send(signal);
          signal.throwIfAborted();
          return value;
        },
        networkMode: 'always',
        retry: false,
        gcTime: Infinity,
      });
      const result = mutation.execute(undefined).finally(() => {
        active.current.delete(controller);
        cache.remove(mutation);
      });
      return { signal, cancel, result };
    },
    [authority, client],
  );
}
