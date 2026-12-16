import { useMutation } from '@tanstack/react-query';
import { useResourceQueryClient } from './resourceQuery';

export function useQueuedMessageMutation<Input, Result>(change: (input: Input) => Promise<Result>) {
  return useMutation(
    { mutationFn: (input: Input) => change(input), networkMode: 'always' },
    useResourceQueryClient(),
  );
}
