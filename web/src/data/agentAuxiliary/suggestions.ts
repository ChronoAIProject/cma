import { ApiError } from '@cma/client';
import { useEffect, useMemo, useState } from 'react';
import type { SuggestedReplySet } from '../../agent/suggestions';
import { observeRead } from '../../agent/transport/readObserver';
import { retrySchedule } from '../../agent/transport/readRetry';
import { useCmaClient } from '../../api/context';
import { useAgentDetailRequest } from '../agentDetails/request';
import { useResourceAuthority } from '../resourceQuery';

export function useSuggestedReplyRead(
  agentId: string,
  viewerId: string,
  turn: string | undefined,
  sequence: number | undefined,
) {
  const client = useCmaClient();
  const request = useAgentDetailRequest(agentId, viewerId);
  const { subject, enabled } = useResourceAuthority();
  const ready = enabled && (subject === undefined || subject === viewerId);
  const scope = useMemo(
    () => ({ agentId, client, turn, sequence, ready, request }),
    [agentId, client, turn, sequence, ready, request],
  );
  const [saved, setSaved] = useState<{ scope: typeof scope; set: SuggestedReplySet | null }>();
  useEffect(() => {
    const { agentId, client, turn, sequence, ready, request } = scope;
    const { deliverables } = client;
    const read = deliverables?.suggestions;
    if (!ready || !read || !turn || sequence === undefined) return;
    const answer = { turn_sequence: Number(turn), answer_sequence: sequence };
    let failures = 0;
    let reads = 0;
    const observer = observeRead(async (signal) => {
      try {
        reads += 1;
        const result = await request('suggested-replies', signal, (active) =>
          read.call(deliverables, agentId, answer, { signal: active }),
        );
        if (signal.aborted) return;
        setSaved({ scope, set: result.status === 'ready' ? result.set : null });
        failures = 0;
        if ((result.status === 'pending' || result.status === 'running') && reads < 50)
          return { next: 1500, cooldown: 1500 };
      } catch (error) {
        if (!signal.aborted) {
          setSaved({ scope, set: null });
          if (error instanceof ApiError && [401, 403, 404].includes(error.status)) return;
          if (reads < 50) return retrySchedule(error, ++failures);
        }
      }
    });
    const deadline = setTimeout(() => observer.dispose(), 75_000);
    return () => {
      observer.dispose();
      clearTimeout(deadline);
    };
  }, [scope]);
  if (!ready) return null;
  return client.deliverables?.suggestions ? (saved?.scope === scope ? saved.set : null) : undefined;
}
