import { useCallback, useEffect, useState } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useAgentDetailRequest } from '../agentDetails/request';
import { useResourceAuthority } from '../resourceQuery';

export function useAgentPreferencesRead(
  client: CmaWebClient,
  agentId: string,
  viewerId: string | undefined,
) {
  const request = useAgentDetailRequest(agentId, viewerId);
  return useCallback(
    (intent: AbortSignal) =>
      request('agent-preferences', intent, (signal) =>
        client.readAgentPreferences!(agentId, { signal }),
      ),
    [agentId, client, request],
  );
}

export function usePromptAvailability(
  client: CmaWebClient,
  agentId: string,
  viewerId: string | undefined,
  enabled: boolean,
) {
  const readPreferences = useAgentPreferencesRead(client, agentId, viewerId);
  const { subject, enabled: authorized } = useResourceAuthority();
  const read =
    enabled &&
    authorized &&
    (subject === undefined || subject === viewerId) &&
    client.readAgentPreferences
      ? readPreferences
      : undefined;
  const [result, setResult] = useState<{
    signal: AbortSignal;
    read: typeof read;
    reason?: string;
  }>();
  useEffect(() => {
    if (!read) return;
    const abort = new AbortController();
    const check = async () => {
      try {
        const preferences = await read(abort.signal);
        if (!abort.signal.aborted)
          setResult({
            signal: abort.signal,
            read,
            reason: preferences.prompt_supported
              ? undefined
              : 'This runtime does not support system prompt updates. Include instructions in your next message instead.',
          });
      } catch {
        if (!abort.signal.aborted)
          setResult({
            signal: abort.signal,
            read,
            reason:
              'Could not check system prompt support. Close and reopen this menu to check again.',
          });
      }
    };
    void check();
    return () => abort.abort();
  }, [read]);
  return read && result?.read === read && !result.signal.aborted
    ? result.reason
    : 'Checking system prompt support…';
}
