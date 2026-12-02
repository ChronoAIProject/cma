import { raceWithAbortSignal } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from '../resourceQuery';

export function useOriginalRequestRead(
  client: CmaWebClient,
  identity: { readonly viewerId: string; readonly authEpoch: number; readonly agentId: string },
) {
  const queries = useResourceQueryClient();
  const { subject, session, enabled } = useResourceAuthority();
  const source = client.readAgentOriginalRequest;
  if (!source) return undefined;

  return async (intent: AbortSignal) => {
    if (!enabled || (subject !== undefined && subject !== identity.viewerId))
      throw new DOMException('Agent access changed.', 'AbortError');

    const authority = session ? AbortSignal.any([intent, session]) : intent;
    authority.throwIfAborted();
    const queryKey = [
      identity.viewerId,
      'agent-original-request',
      identity.authEpoch,
      identity.agentId,
      resourceScopeId(client),
      resourceScopeId(intent),
    ];
    try {
      return await queries.fetchQuery({
        queryKey,
        queryFn: ({ signal }) => {
          const scoped = AbortSignal.any([authority, signal]);
          return raceWithAbortSignal(scoped, () => source(identity.agentId, { signal: scoped }));
        },
        retry: false,
        staleTime: 0,
        gcTime: Infinity,
        networkMode: 'always',
      });
    } finally {
      // The exact task text belongs to the active import offer.
      queries.removeQueries({ queryKey, exact: true });
    }
  };
}
