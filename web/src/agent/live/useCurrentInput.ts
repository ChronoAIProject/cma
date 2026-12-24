import { useRetryCooldown } from '../../ui/useRetryCooldown';
import type { Input } from './input';

/** The input for a screen. It loses each time that the server named as soon as that has passed. */
export function useCurrentInput(input: Input): Input {
  const retryAt = useCurrentTime(input.retryAt);
  const statusRetryAt = useCurrentTime(input.statusRetryAt);
  return retryAt === input.retryAt && statusRetryAt === input.statusRetryAt
    ? input
    : { ...input, retryAt, statusRetryAt };
}

const useCurrentTime = (time: number | undefined) => (useRetryCooldown(time) ? time : undefined);
