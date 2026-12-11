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
  type Reviews = { reviews: readonly QueuedInputOutcome[]; absent?: true };
  type Discovery =
    { kind: 'reviews'; result: Reviews } | { kind: 'identity-changed'; error: unknown };
  const [observed, setObserved] = useState<Reviews & { scope: typeof scope }>();

  useEffect(() => {
    const { session } = scope;
    if (!session) return;
    let failures = 0;
    const observer = watchRecovery<Discovery>(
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
          resourceScopeId(session.responses),
        ],
      },
      async (signal, publish) => {
        try {
          const reviews = new Map<string, QueuedInputOutcome>();
          let after: string | undefined;
          let absent = false;
          do {
            await session.authorize(signal);
            const result = await session.responses.listCommandReviews(session.journal.agentId, {
              after,
              signal,
            });
            await session.authorize(signal);
            signal.throwIfAborted();
            if (result === null) {
              absent = true;
              break;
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
          publish({
            kind: 'reviews',
            result: {
              reviews: absent ? [] : [...reviews.values()],
              ...(absent ? { absent: true } : {}),
            },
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
          setObserved(undefined);
          onIdentityChange(value.error);
        } else setObserved({ scope, ...value.result });
      },
    );
    return observer.dispose;
  }, [scope, onIdentityChange, runtime, authority.epoch, commandId, responseId, revision]);

  const current = observed?.scope === scope ? observed : undefined;
  return { current, setRevision };
}
