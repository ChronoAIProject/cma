import { ApiError, type V2ResponseControls } from '@cma/client';
import { useEffect, useLayoutEffect, useMemo, useState } from 'react';
import type { ResponseControlAvailability } from '../controlReadiness';
import type { AgentResourceState } from '../controllerTypes';
import { transientReadFailure } from '../loadAgent';
import { observeRead } from './readObserver';
import { retrySchedule } from './readRetry';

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
  const commandId = responseId === undefined ? undefined : turn?.commandId;
  const cursor = state.status === 'ready' ? state.conversation.cursor : undefined;
  const target = useMemo(
    () =>
      session && responseId && turnSequence && commandId
        ? { session, responseId, turnSequence, commandId }
        : undefined,
    [session, responseId, turnSequence, commandId],
  );
  const [read, setRead] = useState<{
    target: NonNullable<typeof target>;
    availability: ResponseControlAvailability;
    observed?: V2ResponseControls;
  }>();

  useEffect(() => {
    if (!target) return;
    const { session, responseId, turnSequence, commandId } = target;
    const publish = (availability: ResponseControlAvailability, observed?: V2ResponseControls) =>
      setRead({ target, availability, observed });
    let failures = 0;
    const observer = observeRead(async (signal) => {
      try {
        const observed = await session.responses.observeControls(
          session.journal.agentId,
          responseId,
          {
            signal,
          },
        );
        if (signal.aborted) return;
        if (
          !observed.target_active ||
          observed.target?.turn_sequence !== turnSequence ||
          observed.response.receipt.command_id !== commandId
        )
          publish('inactive');
        else if (observed.runtime_support.cancel) publish('available', observed);
        else publish('unsupported');
      } catch (error) {
        if (signal.aborted) return;
        if (error instanceof ApiError && error.status === 403) publish('denied');
        else if (transientReadFailure(error)) return retrySchedule(error, ++failures);
        else publish('check-failed');
      }
    });
    return () => observer.dispose();
  }, [target]);

  const current = read?.target === target ? read : undefined;
  const observed = current?.observed;
  useLayoutEffect(() => {
    if (observed && observed.response.observed_cursor === cursor)
      return session?.offerFirstReplyControls(observed);
  }, [session, observed, cursor]);
  if (!session || responseId === undefined) return availability;
  return current?.availability ?? 'checking';
}
