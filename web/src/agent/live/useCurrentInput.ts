import { useRetryCooldown } from '../../ui/useRetryCooldown';
import type { Input } from './input';

/** The input for a screen. It loses the time that the server named as soon as that has passed. */
export function useCurrentInput(input: Input): Input {
  const waiting = useRetryCooldown(input.retryAt);
  return waiting || input.retryAt === undefined ? input : { ...input, retryAt: undefined };
}
