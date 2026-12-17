import { ApiError } from '@cma/client';
import { useRef } from 'react';
import { retrySchedule } from '../../agent/transport/readRetry';
import { useCmaClient } from '../../api/context';
import { useScheduledRead } from '../readScheduler';
import { resourceScopeId, useResourceAuthority } from '../resourceQuery';

export function useSuggestedReplyRead(
  agentId: string,
  viewerId: string,
  turn: string | undefined,
  sequence: number | undefined,
) {
  const client = useCmaClient();
  const { epoch, subject, enabled } = useResourceAuthority();
  const deliverables = client.deliverables;
  const read = deliverables?.suggestions;
  const authorized = enabled && (subject === undefined || subject === viewerId);
  const identity = [
    viewerId,
    epoch,
    'manager',
    'agent',
    agentId,
    'suggestions',
    resourceScopeId(client),
    turn ?? null,
    sequence ?? null,
  ] as const;
  const scope = JSON.stringify(identity);
  const progress = useRef<{
    scope: string;
    expires: number;
    remaining: number;
    failures: number;
    next: number;
    terminal?: { value: Awaited<ReturnType<NonNullable<typeof read>>> };
  }>(undefined);
  const { observation } = useScheduledRead({
    identity,
    resourceClass: 'conversation',
    activity: 'idle',
    enabled: authorized && read !== undefined && !!turn && sequence !== undefined,
    read: async (signal) => {
      if (!read || !turn || sequence === undefined)
        throw new Error('Suggested reply selection is incomplete.');
      const now = Date.now();
      if (progress.current?.scope !== scope)
        progress.current = { scope, expires: now + 75_000, remaining: 50, failures: 0, next: 0 };
      const budget = progress.current;
      if (budget.terminal)
        return {
          value: budget.terminal.value.status === 'ready' ? budget.terminal.value.set : null,
        };
      if (now >= budget.expires || budget.remaining === 0) return { value: null };
      const schedule = (delay: number) => {
        budget.next = Date.now() + delay;
        return budget.remaining > 0 && budget.next < budget.expires ? budget.next : undefined;
      };
      if (budget.next > now) return { value: null, refreshAt: budget.next };
      budget.remaining -= 1;
      try {
        const active = AbortSignal.any([
          signal,
          AbortSignal.timeout(Math.max(1, budget.expires - Date.now())),
        ]);
        const result = await read.call(
          deliverables,
          agentId,
          {
            turn_sequence: Number(turn),
            answer_sequence: sequence,
          },
          { signal: active },
        );
        active.throwIfAborted();
        budget.failures = 0;
        if (result.status === 'pending' || result.status === 'running')
          return { value: null, refreshAt: schedule(1500) };
        budget.terminal = { value: result };
        return { value: result.status === 'ready' ? result.set : null };
      } catch (error) {
        signal.throwIfAborted();
        if (error instanceof ApiError && [401, 403, 404].includes(error.status)) throw error;
        return { value: null, refreshAt: schedule(retrySchedule(error, ++budget.failures).next) };
      }
    },
  });
  if (!authorized) return null;
  if (!read) return undefined;
  return observation.kind === 'ready' ? observation.result.value : null;
}
