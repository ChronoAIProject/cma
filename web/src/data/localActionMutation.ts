import { useMutation } from '@tanstack/react-query';
import { useState } from 'react';
import { createQueryClient } from './queryClient';

/** The caller owns cancellation and settlement, including recovery across identity refresh. */
export function useLocalActionMutation() {
  const [client] = useState(createQueryClient);
  const { mutate, isPending } = useMutation(
    {
      mutationFn: (result: Promise<void>) => result,
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    },
    client,
  );

  // Popup dispatch and write-ahead storage must run within the initiating event.
  const run = (execute: () => Promise<void>) => mutate(execute());
  return { run, isPending };
}
