import styles from './LiveActivity.module.css';
import { useEffect, useMemo, useRef, type ReactNode } from 'react';
import type { ActivityEntry } from './activity';
import { activityDisplayEntries } from './activity';

const localDateTime = new Intl.DateTimeFormat(undefined, {
  year: 'numeric',
  month: 'short',
  day: 'numeric',
  hour: 'numeric',
  minute: '2-digit',
  second: '2-digit',
  timeZoneName: 'short',
});

export function LiveActivity({
  entries,
  agentNames,
  syncedAt,
  stale = false,
  loading = false,
  status,
  history = false,
}: {
  readonly entries: readonly ActivityEntry[];
  readonly agentNames?: ReadonlyMap<string, string>;
  readonly syncedAt?: string;
  readonly stale?: boolean;
  readonly loading?: boolean;
  readonly status?: ReactNode;
  readonly history?: boolean;
}) {
  const scroll = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const displayed = useMemo(
    () => activityDisplayEntries(entries, history ? entries.length : undefined),
    [entries, history],
  );
  const last = displayed.at(-1)?.id;
  const hasEntries = displayed.length > 0;
  useEffect(() => {
    const node = scroll.current;
    if (history || node === null || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      if (following.current) node.scrollTop = node.scrollHeight;
    });
    observer.observe(node);
    if (node.firstElementChild !== null) observer.observe(node.firstElementChild);
    return () => observer.disconnect();
  }, [hasEntries, history]);
  useEffect(() => {
    if (!history && following.current && scroll.current !== null)
      scroll.current.scrollTop = scroll.current.scrollHeight;
  }, [last, history]);
  const heading = history ? 'Activity history' : 'Live activity';
  return (
    <section className={styles['live-activity']} aria-label={heading}>
      <div className={styles['live-activity__heading']}>
        <strong>{heading}</strong>
        {syncedAt === undefined ? null : (
          <span>
            Last synced: <time dateTime={syncedAt}>{localDateTime.format(new Date(syncedAt))}</time>
          </span>
        )}
      </div>
      {status ??
        (stale ? (
          <p>Activity updates interrupted. Reconnecting.</p>
        ) : loading ? (
          <p>Syncing recorded activity.</p>
        ) : null)}
      <div
        className={styles['live-activity__scroll']}
        ref={scroll}
        role="region"
        aria-label={history ? 'History events' : 'Recorded activity'}
        aria-live="off"
        tabIndex={0}
        onScroll={(event) => {
          const node = event.currentTarget;
          following.current = node.scrollHeight - node.scrollTop - node.clientHeight <= 24;
        }}
      >
        {displayed.length === 0 ? (
          <p>No activity recorded yet.</p>
        ) : (
          <ol>
            {displayed.map((entry) => {
              const { agentId, message } = entry;
              const name = agentId === undefined ? undefined : agentNames?.get(agentId);
              const subject = name ? `${name} (${agentId})` : `Agent ${agentId}`;
              return (
                <li key={entry.id}>
                  <time dateTime={entry.at}>{localDateTime.format(new Date(entry.at))}</time>
                  <span>{agentId === undefined ? message : `${subject}: ${message}`}</span>
                </li>
              );
            })}
          </ol>
        )}
      </div>
    </section>
  );
}
