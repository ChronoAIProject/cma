import type { WarmPoolView } from '@cma/client';
import { Timestamp } from './records';
import { warmPoolIdentity } from './warmPoolLabels';
import { WarmPoolDetails } from './WarmPoolDetails';
import styles from './WarmPools.module.css';

const RETIREMENT_STATUS = {
  pending: 'Pending',
  drained: 'Drained',
} as const satisfies Record<NonNullable<WarmPoolView['retirement_status']>, string>;

export function isDrainedHistoricalPool(pool: WarmPoolView): boolean {
  if (!pool.observed) return false;
  if (
    pool.target_replicas !== 0 ||
    pool.ready_replicas !== 0 ||
    pool.provider_target_replicas !== 0
  ) {
    return false;
  }
  const pending = Math.max(0, pool.target_replicas - pool.ready_replicas);
  if (pending !== 0) return false;
  const settledStatus =
    (pool.status === 'disabled' || pool.retirement_status === 'drained') &&
    pool.status !== 'pending' &&
    pool.status !== 'unavailable' &&
    pool.retirement_status !== 'pending';
  if (!settledStatus) return false;
  return pool.error === null && pool.reconciliation_failure === undefined;
}

export function hasWarmPoolDiagnostics(pool: WarmPoolView): boolean {
  return (
    Boolean(pool.resource_name) ||
    pool.retirement_status !== undefined ||
    pool.reconciliation_failure !== undefined
  );
}

function EpochTimestamp({ ms }: { readonly ms: number }) {
  if (!Number.isFinite(ms)) return <span>Unknown</span>;
  const date = new Date(ms);
  if (Number.isNaN(date.valueOf())) return <span>Unknown</span>;
  return <Timestamp value={date.toISOString()} />;
}

export function WarmPoolDiagnostics({
  pool,
  poolLabel,
}: {
  readonly pool: WarmPoolView;
  readonly poolLabel?: string | undefined;
}) {
  if (!hasWarmPoolDiagnostics(pool)) return null;
  const failure = pool.reconciliation_failure;
  const resolvedLabel = poolLabel ?? warmPoolIdentity(pool);
  return (
    <>
      {failure ? (
        <p>
          Reconciliation failed. Next retry <EpochTimestamp ms={failure.retry_after_ms} />.
        </p>
      ) : null}
      <WarmPoolDetails label="Pool diagnostics" context={resolvedLabel}>
        <dl className={styles.diagnostics}>
          {pool.resource_name ? (
            <>
              <dt>Provider pool</dt>
              <dd>
                <code>{pool.resource_name}</code>
              </dd>
            </>
          ) : null}
          {pool.retirement_status !== undefined ? (
            <>
              <dt>Retirement</dt>
              <dd>{RETIREMENT_STATUS[pool.retirement_status]}</dd>
            </>
          ) : null}
          {failure !== undefined ? (
            <>
              <dt>Failure phase</dt>
              <dd>
                <code>{failure.phase}</code>
              </dd>
              <dt>Failure reason</dt>
              <dd>
                <code>{failure.reason}</code>
              </dd>
              {failure.subreason ? (
                <>
                  <dt>Subreason</dt>
                  <dd>
                    <code>{failure.subreason}</code>
                  </dd>
                </>
              ) : null}
              <dt>Observed</dt>
              <dd>
                <EpochTimestamp ms={failure.observed_at_ms} />
              </dd>
              <dt>Next retry</dt>
              <dd>
                <EpochTimestamp ms={failure.retry_after_ms} />
              </dd>
            </>
          ) : null}
        </dl>
      </WarmPoolDetails>
    </>
  );
}
