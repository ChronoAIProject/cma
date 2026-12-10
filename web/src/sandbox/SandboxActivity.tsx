import { useCallback, useEffect, useState } from 'react';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { activityEntry, activityLimit, type ActivityEntry } from './activity';
import { LiveActivity } from './LiveActivity';
import { SandboxActivityHistory } from './SandboxActivityHistory';
import { readSandboxEventPage, sandboxHistoryAccessDenied } from './eventHistory';
import { SandboxReadStatus } from './SandboxReadStatus';

interface Observation {
  readonly id: string;
  readonly client: CmaWebClient;
  readonly denied: boolean;
  readonly retry: number;
  readonly entries: readonly ActivityEntry[];
  readonly syncedAt?: string;
  readonly stale: boolean;
  readonly loading: boolean;
  readonly recovered: boolean;
}

export function SandboxActivity({
  client,
  sandboxId,
  agentNames,
  settled = false,
  parked = false,
  browseHistory = false,
}: {
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly agentNames?: ReadonlyMap<string, string>;
  readonly settled?: boolean;
  readonly parked?: boolean;
  readonly browseHistory?: boolean;
}) {
  const [observation, setObservation] = useState<Observation>();
  const [retry, setRetry] = useState(0);
  const historyDenied = useCallback(() => {
    setRetry((current) => current + 1);
  }, []);

  useEffect(() => {
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let reading = false;
    let retryAt = 0;
    let cursor = 0;
    let entries: ActivityEntry[] = [];
    let syncedAt: string | undefined;
    let finished = false;
    let interrupted = false;
    let recovered = false;
    const poll = async () => {
      if (abort.signal.aborted || document.hidden || reading || finished) return;
      clearTimeout(timer);
      if (Date.now() < retryAt) {
        timer = setTimeout(() => void poll(), retryAt - Date.now());
        return;
      }
      reading = true;
      let delay = parked ? 5000 : 1500;
      try {
        let caughtUp = false;
        // Bound each catch-up batch as well as retained display state.
        for (let pages = 0; pages < 4; pages += 1) {
          const page = await readSandboxEventPage(client, sandboxId, cursor, abort.signal);
          cursor = page.next;
          const nextEntries = page.events.flatMap((event) => activityEntry(event, 'sandbox') ?? []);
          entries = [...entries, ...nextEntries].slice(-activityLimit);
          if (page.events.length === 0) {
            caughtUp = true;
            break;
          }
        }
        if (caughtUp) {
          recovered ||= interrupted;
          interrupted = false;
          syncedAt = new Date().toISOString();
        } else {
          recovered = false;
        }
        setObservation({
          id: sandboxId,
          client,
          retry,
          denied: false,
          entries,
          syncedAt,
          stale: false,
          loading: !caughtUp,
          recovered,
        });
        finished = settled && caughtUp;
        retryAt = 0;
      } catch (error) {
        if (abort.signal.aborted) return;
        const denied = error instanceof ApiError && sandboxHistoryAccessDenied(error.status);
        if (denied) {
          entries = [];
          cursor = 0;
          syncedAt = undefined;
        }
        interrupted = true;
        setObservation({
          id: sandboxId,
          client,
          retry,
          denied,
          entries,
          syncedAt,
          stale: true,
          loading: false,
          recovered: false,
        });
        delay = Math.max(5000, error instanceof ApiError ? (error.retryAfterMs ?? 0) : 0);
        retryAt = Date.now() + delay;
      } finally {
        reading = false;
        if (!abort.signal.aborted && !finished) timer = setTimeout(() => void poll(), delay);
      }
    };
    const visible = () => void poll();
    document.addEventListener('visibilitychange', visible);
    void poll();
    return () => {
      abort.abort();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', visible);
    };
  }, [client, sandboxId, settled, parked, retry]);
  const current =
    observation?.id === sandboxId && observation.client === client && observation.retry === retry
      ? observation
      : undefined;
  const pending = current === undefined || current.loading || current.stale;
  const message = current?.stale
    ? 'Activity updates interrupted. Reconnecting.'
    : current === undefined || current.loading
      ? 'Syncing recorded activity.'
      : current.recovered
        ? 'Activity updates restored.'
        : 'Recorded activity is up to date.';
  return (
    <>
      <LiveActivity
        entries={current?.entries ?? []}
        agentNames={agentNames}
        syncedAt={current?.syncedAt}
        status={<SandboxReadStatus message={message} visuallyHidden={!pending} />}
      />
      {browseHistory ? (
        <SandboxActivityHistory
          key={sandboxId}
          client={client}
          sandboxId={sandboxId}
          agentNames={agentNames}
          accessDenied={current?.denied === true}
          onAccessDenied={historyDenied}
        />
      ) : null}
    </>
  );
}
