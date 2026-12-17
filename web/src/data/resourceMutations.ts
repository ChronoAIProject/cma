import { useMutationState, useQueryClient } from '@tanstack/react-query';
import { raceWithAbortSignal } from '@cma/client';
import { useId } from 'react';
import { useConcurrentCommands } from './command';
import { useResourceQueryClient } from './resourceQuery';

export function useResourceMutations() {
  const instance = useId();
  const key = ['resource-mutation', instance];
  const client = useQueryClient(useResourceQueryClient());
  const start = useConcurrentCommands(client);
  const operations = useMutationState(
    {
      filters: { mutationKey: key, status: 'pending' },
      select: (mutation) => {
        const name = mutation.options.mutationKey?.at(-1);
        return typeof name === 'string' ? name : undefined;
      },
    },
    client,
  );
  return {
    operation: operations.at(-1),
    start: <Value>(name: string, send: (signal: AbortSignal) => Promise<Value>) =>
      start((signal) => raceWithAbortSignal(signal, () => send(signal)), [...key, name]),
  };
}
