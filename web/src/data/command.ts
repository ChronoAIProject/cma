import { useMutation, type QueryFilters } from '@tanstack/react-query';
import { useCallback, useLayoutEffect, useMemo, useRef } from 'react';
import { readRetryDelay } from '../agent/transport/readRetry';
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

/** Each invocation owns its variables. Only TanStack retries replay them automatically. */
export function useCommand<Input, Output>({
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
      retryDelay: (attempt, error) => readRetryDelay(error, attempt + 1),
    },
    client,
  );

  const run = useCallback(
    async (input: Input, retainedKey?: string) => {
      if (!authority.enabled || authority.session?.aborted || committed.current !== authority)
        throw new DOMException('Command authority changed.', 'AbortError');
      if (active.current) throw new Error('Command is already pending.');
      const controller = new AbortController();
      const signal = authority.session
        ? AbortSignal.any([controller.signal, authority.session])
        : controller.signal;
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
