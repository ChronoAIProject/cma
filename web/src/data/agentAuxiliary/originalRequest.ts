import { useCallback } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useAgentDetailRequest } from '../agentDetails/request';
import { useResourceAuthority } from '../resourceQuery';

export function useOriginalRequestRead(
  client: CmaWebClient,
  identity: { readonly viewerId: string; readonly agentId: string },
) {
  const { agentId, viewerId } = identity;
  const { enabled, subject } = useResourceAuthority();
  const request = useAgentDetailRequest(agentId, viewerId);
  const read = useCallback(
    (intent: AbortSignal) =>
      request('original-request', intent, (signal) =>
        client.readAgentOriginalRequest!(agentId, { signal }),
      ),
    [agentId, client, request],
  );
  return {
    ready: enabled && (subject === undefined || subject === viewerId),
    read: client.readAgentOriginalRequest ? read : undefined,
  };
}
