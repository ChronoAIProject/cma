import { ApiError, type V2ResponseControls } from '@cma/client';
import { useLayoutEffect, useState } from 'react';
import type { StopEvent } from '../live/stop';
import type { ResponseControlAvailability } from '../controlReadiness';
import type { AgentResourceState } from '../controllerTypes';
import { transientReadFailure } from '../loadAgent';
import { useScheduledRead } from '../../data/readScheduler';
import { useResourceAuthority } from '../../data/resourceQuery';

interface FirstReplyControlObservation {
  readonly availability: ResponseControlAvailability;
  readonly controls?: V2ResponseControls;
}

/** Reports whether Stop can be used for the running response, apart from any request. */
export function useStopAvailability(
  state: AgentResourceState,
  baseline: ResponseControlAvailability,
  report: (event: StopEvent) => void,
) {
  const availability = useFirstReplyStop(state, baseline);
  useLayoutEffect(() => {
    report({
      type: 'availability',
      reason: availability === 'available' ? undefined : availability,
    });
  }, [availability, report]);
}

/** Observe the exact inline first reply without blocking history or issuing a command. */
function useFirstReplyStop(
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
  const commandId = responseId === undefined ? undefined : turn?.commandId;
  const cursor = state.status === 'ready' ? state.conversation.cursor : undefined;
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
    commandId ?? null,
  ] as const;
  const scope = JSON.stringify(identity);
  const [settled, setSettled] = useState<string>();
  const { observation } = useScheduledRead<FirstReplyControlObservation>({
    identity,
    resourceClass: 'operation',
    activity: settled === scope ? 'idle' : 'pending',
    enabled: !!session && responseId !== undefined && turnSequence !== undefined && !!commandId,
    read: async (signal) => {
      if (!session || responseId === undefined || turnSequence === undefined || !commandId)
        throw new DOMException('Read unavailable', 'AbortError');
      try {
        const controls = await session.responses.observeControls(
          session.journal.agentId,
          responseId,
          {
            signal,
          },
        );
        signal.throwIfAborted();
        if (
          !controls.target_active ||
          controls.target?.response_id !== responseId ||
          controls.target.turn_sequence !== turnSequence ||
          controls.response.receipt.command_id !== commandId
        )
          return { value: { availability: 'inactive' } };
        return controls.runtime_support.cancel
          ? { value: { availability: 'available', controls } }
          : { value: { availability: 'unsupported' } };
      } catch (error) {
        signal.throwIfAborted();
        if (error instanceof ApiError && error.status === 403)
          return { value: { availability: 'denied' } };
        if (!transientReadFailure(error)) return { value: { availability: 'check-failed' } };
        throw error;
      }
    },
  });

  const current =
    observation.kind === 'ready' && !observation.refreshing ? observation.result.value : undefined;
  const controls = current?.controls;
  useLayoutEffect(() => {
    if (controls && controls.response.observed_cursor === cursor)
      return session?.offerFirstReplyControls(controls);
  }, [session, scope, controls, cursor]);

  if (!session || responseId === undefined) return availability;
  if (current) {
    if (settled !== scope) setSettled(scope);
    return current.availability;
  }
  if (observation.kind === 'error' && observation.transient && settled === scope)
    setSettled(undefined);
  return observation.kind === 'error' && !observation.transient ? 'check-failed' : 'checking';
}
