import { useMutation } from '@tanstack/react-query';
import { useState } from 'react';
import { createQueryClient } from './queryClient';

/** Connection commands can run while the session is still being established. */
export function useBootstrapMutation<Value>() {
  const [client] = useState(createQueryClient);
  return useMutation(
    {
      mutationFn: (send: () => Promise<Value>) => send(),
      gcTime: 0,
      retry: false,
      networkMode: 'always',
    },
    client,
  );
}
