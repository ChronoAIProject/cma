import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import { useTransientRead } from '../data/transientRead';
import { downloadAgentHistory } from './historyExport';
import { readRetainedHistory, type RetainedHistory } from './readRetainedHistory';

export const historyExportFailed = 'Couldn’t export the conversation. Try again.';
export const historyExportTimedOut = 'History export timed out. Please retry.';

export function useHistoryExport(
  client: CmaWebClient,
  viewerId: string,
  enabled: boolean,
  authority?: object,
) {
  const active = useRef<{ cancel: () => void } | undefined>(undefined);
  const read = useTransientRead();
  const scope = useMemo(
    () => ({ client, viewerId, enabled, authority, read }),
    [client, viewerId, enabled, authority, read],
  );
  const current = useRef<typeof scope | undefined>(undefined);
  const [result, setResult] = useState<{
    scope: typeof scope;
    pending: boolean;
    error?: string;
    notice?: string;
    completionId?: string;
  }>({ scope, pending: false });
  useLayoutEffect(() => {
    current.current = scope;
    return () => {
      current.current = undefined;
      active.current?.cancel();
      active.current = undefined;
    };
  }, [scope]);

  const run = async (
    agentId: string,
    retained: boolean,
    format: 'history' | 'transcript' = 'history',
  ) => {
    if (!enabled || current.current !== scope || active.current) return;
    const operation = read<Blob | RetainedHistory>(viewerId, (signal) =>
      retained
        ? readRetainedHistory(client, agentId, signal, format)
        : client.exportAgentHistory(agentId, { signal }),
    );
    active.current = operation;
    let timedOut = false;
    const timeout = window.setTimeout(() => {
      timedOut = true;
      operation.cancel();
    }, 120_000);
    setResult({ scope, pending: true });
    try {
      const source = await operation.result;
      if (timedOut || current.current !== scope) return;
      downloadAgentHistory(agentId, source);
      if (!(source instanceof Blob))
        setResult({
          scope,
          pending: true,
          completionId: crypto.randomUUID(),
          notice: source.toolEvents
            ? `Exported recorded messages, tool activity and turn outcomes through sequence ${source.transcript.throughSeq}.`
            : `Exported recorded messages and turn outcomes through sequence ${source.transcript.throughSeq}.`,
        });
    } catch {
      if (!timedOut && current.current === scope)
        setResult({
          scope,
          pending: true,
          error: historyExportFailed,
        });
    } finally {
      window.clearTimeout(timeout);
      if (active.current === operation) {
        active.current = undefined;
        setResult((previous) => ({
          ...previous,
          pending: false,
          ...(timedOut ? { error: historyExportTimedOut } : {}),
        }));
      }
    }
  };
  return {
    run,
    pending: result.scope === scope && result.pending,
    error: result.scope === scope ? result.error : undefined,
    notice: result.scope === scope ? result.notice : undefined,
    completionId: result.scope === scope ? result.completionId : undefined,
  };
}
