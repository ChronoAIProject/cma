import { useEffect, useMemo, useState } from 'react';
import { transientReadFailure } from '../loadAgent';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { isIdentityChanged } from './identity';
import type { QueuedInputOutcome } from './queuedCommandOutcomes';
import { observeRead } from './readObserver';
import { retrySchedule } from './readRetry';

export function useCommandReviews(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
) {
  const [revision, setRevision] = useState(0);
  const { commandId, responseId } = binding ?? {};
  const scope = useMemo(
    () => ({ session, revision, commandId, responseId }),
    [session, revision, commandId, responseId],
  );
  const [observed, setObserved] = useState<{
    scope: typeof scope;
    reviews: readonly QueuedInputOutcome[];
    absent?: true;
  }>();

  useEffect(() => {
    const { session } = scope;
    if (!session) return;
    let failures = 0;
    const observer = observeRead(async (signal) => {
      try {
        const reviews = new Map<string, QueuedInputOutcome>();
        let after: string | undefined;
        do {
          await session.authorize(signal);
          const result = await session.responses.listCommandReviews(session.journal.agentId, {
            after,
            signal,
          });
          // Intermediate pages stay private. The next page starts with a fresh
          // identity check, and only the final page can publish a result.
          if (result === null || result.next_after === null) await session.authorize(signal);
          signal.throwIfAborted();
          if (result === null) {
            setObserved({ scope, reviews: [], absent: true });
            return;
          }
          for (const item of result.data)
            reviews.set(item.command_id, {
              commandId: item.command_id,
              responseId: item.response_id,
              kind: 'review',
              terminal: false,
            });
          after = result.next_after ?? undefined;
        } while (after !== undefined);
        setObserved({ scope, reviews: [...reviews.values()] });
      } catch (error) {
        if (signal.aborted) return;
        if (isIdentityChanged(error)) {
          onIdentityChange(error);
          return;
        }
        if (transientReadFailure(error) && ++failures < 3) return retrySchedule(error, failures);
      }
    });
    return observer.dispose;
  }, [scope, onIdentityChange]);

  const current = observed?.scope === scope ? observed : undefined;
  return { current, setRevision };
}
