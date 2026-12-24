import type { Ref } from 'react';
import { useSandboxOverview } from '../data/operator/sandboxOverview';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { formatUsageDateTime } from '../usage/metrics/UsageOverviewHeader';
import type { OperatorClient } from '../api/operator';
import styles from './SandboxOverview.module.css';

export function SandboxOverview({
  client,
  busy,
  onRefresh,
  refreshButtonRef,
}: {
  readonly client: OperatorClient;
  readonly busy: boolean;
  readonly onRefresh: () => void;
  readonly refreshButtonRef: Ref<HTMLButtonElement>;
}) {
  const overview = useSandboxOverview(client);
  const { data } = overview;
  const refreshing = busy || overview.busy;
  const total =
    data && data.running + data.paused + data.transitioning + data.retiring + data.failed;
  const values = [
    ['Running', data?.running],
    ['Total', total],
    ['Paused', data?.paused],
    ['In transition', data?.transitioning],
    ['Deleting', data?.retiring],
    ['Failed', data?.failed],
  ] as const;
  return (
    <header className={styles.overview} aria-label="All current Sandboxes">
      <div className={styles.heading}>
        <h2 className={styles.title}>Allocation overview</h2>
        <span className={styles.observed}>
          All users
          {data && <> · {formatUsageDateTime(data.observed_at)} SGT</>}
          {overview.failed && ' · Counts unavailable'}
        </span>
        <Button
          ref={refreshButtonRef}
          size="sm"
          variant="outline"
          aria-disabled={refreshing || undefined}
          icon={<IconRefreshOutline16 />}
          onClick={() => {
            if (refreshing) return;
            overview.refresh();
            onRefresh();
          }}
        >
          Refresh usage
        </Button>
      </div>
      <dl className={styles.counts} aria-label="Current Sandbox counts" aria-busy={overview.busy}>
        {values.map(([label, count]) => (
          <div key={label} className={styles.count}>
            <dt>{label}</dt>
            <dd>{count?.toLocaleString('en-SG') ?? '–'}</dd>
          </div>
        ))}
      </dl>
    </header>
  );
}
