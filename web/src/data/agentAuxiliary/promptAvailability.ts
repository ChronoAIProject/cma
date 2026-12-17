import { useCallback, useEffect, useMemo, useState } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useAgentDetailRequest } from '../agentDetails/request';
import { useResourceAuthority } from '../resourceQuery';
import { useTransientRead } from '../transientRead';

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
  const start = useTransientRead();
  const { subject, enabled: authorized } = useResourceAuthority();
  const read = client.readAgentPreferences;
  const [result, setResult] = useState<{ scope: object; reason?: string }>();
  const scope = useMemo(
    () => ({ start, client, agentId, viewerId, enabled, authorized, subject, read }),
    [start, client, agentId, viewerId, enabled, authorized, subject, read],
  );
  useEffect(() => {
    const { start, agentId, viewerId, enabled, authorized, subject, read } = scope;
    if (!read || !enabled || !authorized || (subject !== undefined && subject !== viewerId)) return;
    let active = true;
    const request = start(viewerId, (signal) => read.call(scope.client, agentId, { signal }));
    void request.result.then(
      (preferences) => {
        if (active)
          setResult({
            scope,
            reason: preferences.prompt_supported
              ? undefined
              : 'This runtime does not support system prompt updates. Include instructions in your next message instead.',
          });
      },
      () => {
        if (active)
          setResult({
            scope,
            reason:
              'Could not check system prompt support. Close and reopen this menu to check again.',
          });
      },
    );
    return () => {
      active = false;
      request.cancel();
    };
  }, [scope]);
  return result?.scope === scope ? result.reason : 'Checking system prompt support…';
}
