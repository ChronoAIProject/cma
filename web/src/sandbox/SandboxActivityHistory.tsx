import pageStyles from './SandboxPage.module.css';
import { useEffect, useState } from 'react';
import type { CmaWebClient } from '../api/client';
import { useResourceQuery } from '../data/resourceQuery';
import { Button } from '../ui/Button';
import { activityEntry } from './activity';
import { readSandboxEventPage, sandboxHistoryAccessDenied } from './eventHistory';
import { LiveActivity } from './LiveActivity';
import { SandboxReadStatus } from './SandboxReadStatus';

export function SandboxActivityHistory({
  client,
  sandboxId,
  agentNames,
  accessDenied,
  onAccessDenied,
}: {
  readonly client: CmaWebClient;
  readonly sandboxId: string;
  readonly agentNames?: ReadonlyMap<string, string>;
  readonly accessDenied: boolean;
  readonly onAccessDenied: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [cursors, setCursors] = useState<readonly number[]>([0]);
  const cursor = cursors.at(-1) ?? 0;
  const { state, reload } = useResourceQuery(client, {
    key: ['sandbox-activity-history', sandboxId, cursor],
    observerOwned: true,
    read:
      open && !accessDenied
        ? async (signal) => ({
            value: await readSandboxEventPage(client, sandboxId, cursor, signal),
          })
        : undefined,
  });
  const denied = state.status === 'error' && sandboxHistoryAccessDenied(state.httpStatus);
  useEffect(() => {
    if (denied) onAccessDenied();
  }, [denied, onAccessDenied]);

  const page = state.status === 'ready' ? state.value : undefined;
  const next = page && page.next > cursor ? page.next : undefined;
  const message =
    accessDenied || denied
      ? 'Activity history is unavailable.'
      : state.status === 'error'
        ? 'Activity history could not be loaded.'
        : page === undefined
          ? 'Loading activity history.'
          : page.events.length === 0
            ? cursor === 0
              ? 'No activity recorded yet.'
              : 'End of activity history.'
            : `Activity history page ${cursors.length}.`;

  return (
    <details
      className={pageStyles['sandbox-runtime-details']}
      onToggle={(event) => setOpen(event.currentTarget.open)}
    >
      <summary>Browse full activity history</summary>
      {open ? (
        <>
          <SandboxReadStatus message={message} />
          {page?.events.length ? (
            <LiveActivity
              key={cursor}
              entries={page.events.flatMap((event) => activityEntry(event, 'sandbox') ?? [])}
              agentNames={agentNames}
              history
            />
          ) : null}
          <div className={pageStyles.historyPagination}>
            <Button
              variant="outline"
              size="sm"
              aria-disabled={cursors.length === 1 || undefined}
              onClick={() => {
                if (cursors.length > 1) setCursors(cursors.slice(0, -1));
              }}
            >
              Earlier page
            </Button>
            <Button
              variant="outline"
              size="sm"
              aria-disabled={next === undefined || undefined}
              onClick={() => {
                if (next !== undefined) setCursors([...cursors, next]);
              }}
            >
              Later page
            </Button>
            {state.status === 'error' && !denied ? (
              <Button variant="outline" size="sm" onClick={reload}>
                Retry history
              </Button>
            ) : null}
          </div>
        </>
      ) : null}
    </details>
  );
}
