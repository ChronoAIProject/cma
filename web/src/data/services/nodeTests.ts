import { useIsMutating, useMutation } from '@tanstack/react-query';
import { useId } from 'react';
import { serviceRequest } from '../../services/client';
import { useResourceQueryClient } from '../resourceQuery';

export interface NodeCheck {
  readonly id: string;
  readonly label: string;
  readonly status: 'passed' | 'unavailable';
  readonly detail: string;
}

interface NodeTestResult {
  readonly first_text?: string;
  readonly accepted_after_ms?: number;
  readonly checks?: readonly NodeCheck[];
}

export function useChannelNodeTest(target: string) {
  const client = useResourceQueryClient();
  const observer = useId();
  const mutationKey = ['event-gateway', 'node-test', observer, target];
  const busy = useIsMutating({ mutationKey, exact: true }, client) > 0;
  const { mutateAsync } = useMutation(
    {
      mutationKey,
      mutationFn: (path: string) =>
        serviceRequest<NodeTestResult>('event-gateway', path, {
          method: 'POST',
          signal: AbortSignal.timeout(125_000),
        }),
      networkMode: 'always',
      retry: false,
      gcTime: 0,
    },
    client,
  );
  return { busy, run: mutateAsync };
}
