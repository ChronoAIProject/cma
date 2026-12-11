import { ApiError } from '@cma/client';
import { useState } from 'react';
import type { ResponseControlAvailability } from '../controlReadiness';
import type { AgentResourceState } from '../controllerTypes';
import { transientReadFailure } from '../loadAgent';
import { useScheduledRead } from '../../data/readScheduler';
import { useResourceAuthority } from '../../data/resourceQuery';

/** Observe the exact inline first reply without blocking history or issuing a command. */
export function useFirstReplyStop(
  state: AgentResourceState,
  availability: ResponseControlAvailability,
): ResponseControlAvailability {
  const first = state.status === 'ready' ? state.detail.firstMessage : undefined;
  const turn = state.status === 'ready' ? state.conversation.responseBinding : undefined;
  const session = state.status === 'ready' ? state.v2 : undefined;
  const isFirstReply =
    first?.purpose !== undefined &&
    turn !== undefined &&
    (first.turnSequence !== undefined
      ? first.turnSequence === turn.turnSequence
      : first.state === 'queued' ||
        first.state === 'dispatch_fenced' ||
        first.state === 'write_confirmed' ||
        first.state === 'execution_observed');
  const responseId = availability === 'available' && isFirstReply ? turn.responseId : undefined;
  const turnSequence = responseId === undefined ? undefined : turn?.turnSequence;
  const authority = useResourceAuthority();
  const identity = [
    session?.owner ?? null,
    authority.epoch,
    'manager',
    'agent',
    session?.journal.agentId ?? '',
    'first-reply-controls',
    responseId ?? null,
    turnSequence ?? null,
  ] as const;
  const scope = JSON.stringify(identity);
  const [settled, setSettled] = useState<string>();
  const { observation } = useScheduledRead<ResponseControlAvailability>({
    identity,
    resourceClass: 'operation',
    activity: settled === scope ? 'idle' : 'pending',
    enabled: !!session && responseId !== undefined && turnSequence !== undefined,
    read: async (signal) => {
      if (!session || responseId === undefined || turnSequence === undefined)
        throw new DOMException('Read unavailable', 'AbortError');
      try {
        const observed = await session.responses.observeControls(
          session.journal.agentId,
          responseId,
          {
            signal,
          },
        );
        signal.throwIfAborted();
        if (!observed.target_active || observed.target?.turn_sequence !== turnSequence)
          return { value: 'inactive' };
        return { value: observed.runtime_support.cancel ? 'available' : 'unsupported' };
      } catch (error) {
        signal.throwIfAborted();
        if (error instanceof ApiError && error.status === 403) return { value: 'denied' };
        if (!transientReadFailure(error)) return { value: 'check-failed' };
        throw error;
      }
    },
  });

  if (!session || responseId === undefined) return availability;
  if (observation.kind === 'ready' && !observation.refreshing) {
    if (settled !== scope) setSettled(scope);
    return observation.result.value;
  }
  if (observation.kind === 'error' && observation.transient && settled === scope)
    setSettled(undefined);
  return observation.kind === 'error' && !observation.transient ? 'check-failed' : 'checking';
}
