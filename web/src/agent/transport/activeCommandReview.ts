import { useEffect, useMemo, useState } from 'react';
import type { ConversationState } from '../model';
import { transientReadFailure } from '../loadAgent';
import type { AgentV2Session } from './client';
import { commandOutcome, type QueuedInputOutcome } from './queuedCommandOutcomes';
import { retrySchedule } from './readRetry';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';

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
    let failures = 0;
    const observer = watchRecovery(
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
          resourceScopeId(session.journal),
        ],
      },
      async (signal) => {
        try {
          await session.authorize(signal);
          // The queue observer already reads commands retained by this tab.
          if (session.journal.queuedInputs.managedCommands().has(commandId)) return;
          const status = await session.responses.readCommand(commandId, { signal });
          await session.authorize(signal);
          if (
            !signal.aborted &&
            status.review_required === true &&
            status.receipt.agent_id === session.journal.agentId &&
            status.receipt.response_id === responseId &&
            status.turn_sequence === turnSequence
          )
            setReview({ scope, outcome: { commandId, responseId, ...commandOutcome(status) } });
        } catch (error) {
          if (signal.aborted || onIdentityChange(error)) return;
          if (transientReadFailure(error) && ++failures < 3) return retrySchedule(error, failures);
        }
      },
    );
    return observer.dispose;
  }, [scope, onIdentityChange, runtime, authority.epoch]);

  return review?.scope === scope ? review.outcome : undefined;
}
