import { ApiError } from '@cma/client';
import type { ReadOptions } from '../../api/client';
import { useCmaClient } from '../../api/context';
import { useResourceQuery } from '../resourceQuery';

export type AgentFactState<Value> =
  | { readonly status: 'loading' | 'unavailable'; readonly agentId: string }
  | { readonly status: 'ready'; readonly agentId: string; readonly value: Value };

/** Optional facts never block conversation loading or survive a changed read context. */
export function useAgentFact<Value extends { readonly agent_id: string }>(
  agentId: string,
  enabled: boolean,
  kind: 'source' | 'provenance',
  read: (id: string, options?: ReadOptions) => Promise<Value>,
): AgentFactState<Value> {
  const client = useCmaClient();
  const { state } = useResourceQuery(client, {
    key: ['agent-fact', agentId, kind],
    resourceClass: 'facts',
    retryWhen: (error: ApiError) => error.isRetryable && error.retryAfterMs !== undefined,
    read: enabled
      ? async (signal) => {
          const value = await read.call(client, agentId, { signal });
          if (value.agent_id !== agentId) throw new Error('Agent fact identity mismatch');
          return { value };
        }
      : undefined,
  });
  if (state.status === 'ready') return { status: 'ready', agentId, value: state.value };
  return { status: state.status === 'error' ? 'unavailable' : 'loading', agentId };
}
