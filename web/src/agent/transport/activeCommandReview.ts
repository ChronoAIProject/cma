import { useEffect, useMemo, useState } from 'react';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { commandOutcome, type QueuedInputOutcome } from './queuedCommandOutcomes';
import { useReadRuntime } from '../../data/readScheduler';
import { useResourceAuthority } from '../../data/resourceQuery';
import { watchCommandReview } from './commandReviews';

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
    return watchCommandReview<QueuedInputOutcome>(
      runtime,
      session,
      authority.epoch,
      'active-command-review',
      [commandId, responseId, turnSequence],
      async (signal) => {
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
          return { commandId, responseId, ...commandOutcome(status) };
      },
      (outcome) => {
        if (!session.journal.queuedInputs.managedCommands().has(commandId))
          setReview({ scope, outcome });
      },
      (error) => {
        setReview(undefined);
        onIdentityChange(error);
      },
    );
  }, [scope, onIdentityChange, runtime, authority.epoch]);

  return review?.scope === scope ? review.outcome : undefined;
}
