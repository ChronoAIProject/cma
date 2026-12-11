import { useEffect, useMemo, useState } from 'react';
import { transientReadFailure } from '../loadAgent';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { isIdentityChanged } from './identity';
import type { QueuedInputOutcome } from './queuedCommandOutcomes';
import { retrySchedule } from './readRetry';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';

export function useCommandReviews(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
) {
  const [revision, setRevision] = useState(0);
  const { commandId, responseId } = binding ?? {};
  const runtime = useReadRuntime();
  const authority = useResourceAuthority();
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
    const observer = watchRecovery(
      runtime,
      {
        identity: [
          session.owner,
          authority.epoch,
          'responses',
          'agent',
          session.journal.agentId,
          'command-reviews',
          commandId ?? null,
          responseId ?? null,
          revision,
          resourceScopeId(session.journal),
        ],
      },
      async (signal) => {
        try {
          const reviews = new Map<string, QueuedInputOutcome>();
          let after: string | undefined;
          do {
            await session.authorize(signal);
            const result = await session.responses.listCommandReviews(session.journal.agentId, {
              after,
              signal,
            });
            await session.authorize(signal);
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
      },
    );
    return observer.dispose;
  }, [scope, onIdentityChange, runtime, authority.epoch, commandId, responseId, revision]);

  const current = observed?.scope === scope ? observed : undefined;
  return { current, setRevision };
}
