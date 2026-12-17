import { useMutation } from '@tanstack/react-query';
import { useResourceQueryClient } from './resourceQuery';

export function useQueuedMessageMutation<Input>(change: (input: Input) => Promise<void>) {
  return useMutation(
    { mutationFn: (input: Input) => change(input), networkMode: 'always' },
    useResourceQueryClient(),
  );
}
