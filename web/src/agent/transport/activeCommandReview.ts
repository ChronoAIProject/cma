import { useEffect, useMemo, useState } from 'react';
import type { ConversationState } from '../model';
import { transientReadFailure } from '../loadAgent';
import type { AgentV2Session } from './client';
import { commandOutcome, type QueuedInputOutcome } from './queuedCommandOutcomes';
import { retrySchedule } from './readRetry';
import { isIdentityChanged } from './identity';
import { watchRead, useReadRuntime, type ReadResult } from '../../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';

type ReviewRead =
  { kind: 'review'; outcome: QueuedInputOutcome } | { kind: 'identity-changed'; error: unknown };

/** A fresh tab can discover review from the active turn's server-issued binding. */
export function useActiveCommandReview(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
) {
  const { commandId, responseId, turnSequence } = binding ?? {};
  const runtime = useReadRuntime();
  const authority = useResourceAuthority();
  const scope = useMemo(
    () => ({ session, commandId, responseId, turnSequence }),
    [session, commandId, responseId, turnSequence],
  );
  const [review, setReview] = useState<{ scope: typeof scope; outcome: QueuedInputOutcome }>();

  useEffect(() => {
    const { session, commandId, responseId, turnSequence } = scope;
    if (!session || !commandId || !responseId || turnSequence === undefined) return;
    if (session.journal.queuedInputs.managedCommands().has(commandId)) return;
    let failures = 0;
    let delivered: ReviewRead | undefined;
    const observer = watchRead(
      runtime,
      {
        identity: [
          session.owner,
          authority.epoch,
          'responses',
          'agent',
          session.journal.agentId,
          'active-command-review',
          commandId,
          responseId,
          turnSequence,
          resourceScopeId(session.responses),
        ],
        resourceClass: 'conversation',
        activity: 'pending',
        enabled: true,
        forgetOnDispose: true,
        read: async (signal): Promise<ReadResult<ReviewRead | undefined>> => {
          try {
            await session.authorize(signal);
            const status = await session.responses.readCommand(commandId, { signal });
            await session.authorize(signal);
            signal.throwIfAborted();
            const outcome =
              status.review_required === true &&
              status.receipt.command_id === commandId &&
              status.receipt.agent_id === session.journal.agentId &&
              status.receipt.response_id === responseId &&
              status.turn_sequence === turnSequence
                ? { commandId, responseId, ...commandOutcome(status) }
                : undefined;
            return {
              value: outcome ? { kind: 'review', outcome } : undefined,
              recovery: { kind: 'settled' },
            };
          } catch (error) {
            signal.throwIfAborted();
            if (isIdentityChanged(error))
              return { value: { kind: 'identity-changed', error }, recovery: { kind: 'settled' } };
            if (transientReadFailure(error) && ++failures < 3) {
              const due = Date.now() + retrySchedule(error, failures).next;
              return { value: undefined, recovery: { kind: 'pending', nextAt: due, retryAt: due } };
            }
            return { value: undefined, recovery: { kind: 'settled' } };
          }
        },
      },
      (observation) => {
        if (observation.kind !== 'ready') return;
        const value = observation.result.value;
        if (!value || value === delivered) return;
        delivered = value;
        if (value.kind === 'identity-changed') {
          setReview(undefined);
          onIdentityChange(value.error);
          return;
        }
        if (!session.journal.queuedInputs.managedCommands().has(commandId))
          setReview({ scope, outcome: value.outcome });
      },
    );
    return observer.dispose;
  }, [scope, onIdentityChange, runtime, authority.epoch]);

  return review?.scope === scope ? review.outcome : undefined;
}
