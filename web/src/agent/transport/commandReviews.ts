import { useEffect, useMemo, useState } from 'react';
import { transientReadFailure } from '../loadAgent';
import type { ConversationState } from '../model';
import type { AgentV2Session } from './client';
import { isIdentityChanged } from './identity';
import type { QueuedInputOutcome } from './queuedCommandOutcomes';
import { retrySchedule } from './readRetry';
import { watchRecovery, useReadRuntime } from '../../data/readScheduler';
import type { ReadRuntime } from '../../data/readRuntime';
import { useResourceAuthority, resourceScopeId } from '../../data/resourceQuery';

type ReadEvidence<T> = { value: T } | { error: unknown };

export function watchCommandReview<T>(
  runtime: ReadRuntime,
  session: AgentV2Session,
  epoch: number,
  operation: string,
  args: readonly (string | number | null)[],
  read: (signal: AbortSignal) => Promise<T | undefined>,
  accept: (value: T) => void,
  reject: (error: unknown) => void,
) {
  let failures = 0;
  return watchRecovery<ReadEvidence<T>>(
    runtime,
    {
      identity: [
        session.owner,
        epoch,
        'responses',
        'agent',
        session.journal.agentId,
        operation,
        ...args,
        resourceScopeId(session.responses),
      ],
    },
    async (signal, publish) => {
      try {
        const value = await read(signal);
        if (value !== undefined) publish({ value });
      } catch (error) {
        signal.throwIfAborted();
        if (isIdentityChanged(error)) publish({ error });
        else if (transientReadFailure(error) && ++failures < 3)
          return retrySchedule(error, failures);
      }
    },
    (evidence) => {
      if ('error' in evidence) reject(evidence.error);
      else accept(evidence.value);
    },
  ).dispose;
}

export function useCommandReviews(
  session: AgentV2Session | undefined,
  binding: ConversationState['responseBinding'],
  onIdentityChange: (error: unknown) => boolean,
  enabled: boolean,
) {
  const [revision, setRevision] = useState(0);
  const { commandId, responseId } = binding ?? {};
  const runtime = useReadRuntime();
  const authority = useResourceAuthority();
  const scope = useMemo(
    () => ({ session, revision, commandId, responseId, epoch: authority.epoch }),
    [session, revision, commandId, responseId, authority.epoch],
  );
  type Reviews = { reviews: readonly QueuedInputOutcome[]; absent?: true };
  const [observed, setObserved] = useState<Reviews & { scope: typeof scope }>();

  useEffect(() => {
    const { session } = scope;
    if (!session || !enabled || observed?.scope === scope) return;
    return watchCommandReview<Reviews>(
      runtime,
      session,
      scope.epoch,
      'command-reviews',
      [commandId ?? null, responseId ?? null, revision],
      async (signal) => {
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
          if (result === null) return { reviews: [], absent: true };
          for (const item of result.data)
            reviews.set(item.command_id, {
              commandId: item.command_id,
              responseId: item.response_id,
              kind: 'review',
              terminal: false,
            });
          after = result.next_after ?? undefined;
        } while (after !== undefined);
        return { reviews: [...reviews.values()] };
      },
      (value) => setObserved({ scope, ...value }),
      (error) => {
        setObserved(undefined);
        onIdentityChange(error);
      },
    );
  }, [scope, onIdentityChange, runtime, commandId, responseId, revision, observed, enabled]);

  const current = enabled && observed?.scope === scope ? observed : undefined;
  return { current, setRevision };
}
