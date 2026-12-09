import { useMutation } from '@tanstack/react-query';
import type { PublicClient } from '../../public/client';
import { useResourceQueryClient } from '../resourceQuery';

interface PublicAdmission {
  readonly owner: string;
  readonly client: PublicClient;
  readonly signal: AbortSignal;
  readonly settle: () => Promise<void>;
}

export function usePublicAdmissionMutation() {
  return useMutation(
    {
      mutationFn: async ({ signal, settle }: PublicAdmission) => {
        if (!signal.aborted) await settle();
      },
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    },
    useResourceQueryClient(),
  );
}
