import { useMutation, type MutationKey } from '@tanstack/react-query';
import { useState } from 'react';
import { createQueryClient } from './queryClient';

/** The caller owns cancellation and settlement, including recovery across identity refresh. */
export function useLocalActionMutation<Result = void>(mutationKey?: MutationKey) {
  const [client] = useState(createQueryClient);
  const { mutate, isPending, data } = useMutation(
    {
      mutationKey,
      mutationFn: (result: Promise<Result>) => result,
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    },
    client,
  );

  // Popup dispatch and write-ahead storage must run within the initiating event.
  const run = (execute: () => Promise<Result>) => mutate(execute());
  return { run, isPending, data };
}
