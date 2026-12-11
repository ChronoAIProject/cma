import { useEffect, useMemo, useState } from 'react';
import type { ConversationState } from '../model';
import { transientReadFailure } from '../loadAgent';
import type { AgentV2Session } from './client';
import { commandOutcome, type QueuedInputOutcome } from './queuedCommandOutcomes';
import { retrySchedule } from './readRetry';
import { isIdentityChanged } from './identity';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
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
    const observer = watchRecovery<ReviewRead>(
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
      },
      async (signal, publish) => {
        try {
          await session.authorize(signal);
          const status = await session.responses.readCommand(commandId, { signal });
          await session.authorize(signal);
          if (
            status.review_required === true &&
            status.receipt.command_id === commandId &&
            status.receipt.agent_id === session.journal.agentId &&
            status.receipt.response_id === responseId &&
            status.turn_sequence === turnSequence
          )
            publish({
              kind: 'review',
              outcome: { commandId, responseId, ...commandOutcome(status) },
            });
        } catch (error) {
          signal.throwIfAborted();
          if (isIdentityChanged(error)) publish({ kind: 'identity-changed', error });
          else if (transientReadFailure(error) && ++failures < 3)
            return retrySchedule(error, failures);
        }
      },
      (value) => {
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
