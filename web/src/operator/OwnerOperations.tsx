import { useContext, useId, useState } from 'react';
import { ApiError, type ActivityRequest } from '@cma/client';
import type { Capability } from '../auth/types';
import { useOwnerRequests } from '../data/operator/ownerOperations';
import { QueryIdentity } from '../data/queryIdentity';
import { useReadScope } from '../data/readScope';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import {
  IconChevronLeftOutline14,
  IconChevronRightOutline14,
  IconRefreshOutline16,
} from '../ui/icons';
import { Skeleton } from '../ui/Skeleton';
import type { OperatorClient } from '../api/operator';
import { OwnerQuota } from './OwnerQuota';
import styles from './OwnerOperations.module.css';

interface OwnerOperationsProps {
  readonly client: OperatorClient;
  readonly owner: string;
  readonly ownerLabel?: string;
  readonly capabilities: readonly Capability[];
}

export function OwnerOperations({ client, owner, ownerLabel, capabilities }: OwnerOperationsProps) {
  const scope = useReadScope('operator', client);
  const authority = useContext(QueryIdentity);
  const quota = capabilities.includes('configure_platform');
  const activity = capabilities.includes('read_activity_log');
  if (!authority.ready || !owner.trim() || !(quota || activity)) return null;
  // Drafts, page cursors and dialog state belong to exactly one authorized selection.
  return (
    <div key={JSON.stringify([scope, owner])} className={styles.operations}>
      {quota && (
        <OwnerQuota
          client={client}
          owner={owner}
          ownerLabel={ownerLabel?.trim() === owner ? undefined : ownerLabel?.trim()}
          viewer={scope[0]}
          epoch={authority.epoch}
        />
      )}
      {activity && <OwnerRequests client={client} owner={owner} />}
    </div>
  );
}

const timeFormat = new Intl.DateTimeFormat('en-GB', {
  timeZone: 'Asia/Singapore',
  day: '2-digit',
  month: 'short',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
});

const methodPattern = /^(GET|HEAD|POST|PUT|PATCH|DELETE)$/;
const routePattern = /^\/(?:(?:api\/)?v[12]|auth)(?:\/(?:[a-z][a-z0-9_-]*|\{[a-z][a-z0-9_]*\}))*$/;

function RequestRow({ item }: { readonly item: ActivityRequest }) {
  const time = new Date(item.recorded_at ?? item.at);
  const status = item.http_status;
  const known =
    status != null && status >= 100 && status <= 599 && item.outcome.code !== 'outcome_unconfirmed';
  return (
    <tr role="row">
      <td role="cell" className={styles.time}>
        {Number.isFinite(time.getTime()) ? (
          <time dateTime={time.toISOString()}>{timeFormat.format(time)}</time>
        ) : (
          'Unknown'
        )}
      </td>
      <td role="cell" className={styles.method}>
        {methodPattern.test(item.method) ? item.method : 'Unknown'}
      </td>
      <td role="cell" className={styles.route}>
        {routePattern.test(item.route) ? item.route : 'Unknown'}
      </td>
      <td role="cell" className={styles.status}>
        {known ? (
          <Badge tone={status >= 500 ? 'error' : status >= 400 ? 'warning' : 'neutral'}>
            {status}
          </Badge>
        ) : (
          'Unknown'
        )}
      </td>
      <td role="cell" className={styles.latency}>
        {item.duration_ms == null ? 'Unknown' : item.duration_ms.toLocaleString('en-US') + ' ms'}
      </td>
    </tr>
  );
}

function OwnerRequests({ client, owner }: Pick<OwnerOperationsProps, 'client' | 'owner'>) {
  const title = useId();
  const [pages, setPages] = useState<string[]>([]);
  const { data, error, loading, refresh } = useOwnerRequests(client, owner, pages.at(-1));
  const next = data?.next;
  const older =
    !loading && next && !pages.includes(next) ? () => setPages([...pages, next]) : undefined;
  const denied = error instanceof ApiError && [401, 403].includes(error.status);
  const newer =
    !loading && !denied && pages.length ? () => setPages(pages.slice(0, -1)) : undefined;
  const coverage = data?.coverage;
  return (
    <section aria-labelledby={title} className={styles.activity}>
      <header className={styles.header}>
        <h3 id={title}>API activity</h3>
        <div className={styles.actions}>
          <Button
            size="sm"
            icon={<IconRefreshOutline16 />}
            aria-label="Refresh API requests"
            title="Refresh API requests"
            aria-disabled={loading || denied || undefined}
            onClick={loading || denied ? undefined : pages.length ? () => setPages([]) : refresh}
          />
          <Button
            size="sm"
            icon={<IconChevronLeftOutline14 />}
            aria-label="Previous API requests"
            title="Previous API requests"
            aria-disabled={!newer || undefined}
            tabIndex={newer ? undefined : -1}
            onClick={newer}
          />
          <span className={styles.page}>Page {pages.length + 1}</span>
          <Button
            size="sm"
            icon={<IconChevronRightOutline14 />}
            aria-label="Next API requests"
            title="Next API requests"
            aria-disabled={!older || undefined}
            tabIndex={older ? undefined : -1}
            onClick={older}
          />
        </div>
      </header>
      <p className={styles.coverage}>
        {data && (
          <>
            {coverage?.status === 'partial' ? 'Partial coverage.' : 'Coverage unverified.'}
            {coverage && ' Policy retains ' + coverage.retention_days + ' days.'}
            {coverage?.gaps.includes('retention_boundary') && ' Older requests may have expired.'}
          </>
        )}
      </p>
      <table role="table" aria-label="API requests" aria-busy={loading} className={styles.requests}>
        <thead role="rowgroup">
          <tr role="row">
            <th role="columnheader" scope="col">
              Time (SGT)
            </th>
            <th role="columnheader" scope="col">
              Method
            </th>
            <th role="columnheader" scope="col">
              Route
            </th>
            <th role="columnheader" scope="col">
              Status
            </th>
            <th role="columnheader" scope="col" className={styles.latency}>
              Latency
            </th>
          </tr>
        </thead>
        <tbody role="rowgroup">
          {data?.items.length ? (
            data.items.map((item) => <RequestRow key={item.id} item={item} />)
          ) : (
            <tr role="row">
              <td role="cell" colSpan={5} className={styles.note}>
                {loading ? (
                  <AsyncStatus live="polite" aria-label="Loading API requests">
                    <Skeleton width="70%" />
                  </AsyncStatus>
                ) : error ? (
                  <AsyncStatus
                    kind="error"
                    message={
                      denied
                        ? 'Access to API activity is restricted.'
                        : 'API activity is unavailable.'
                    }
                  />
                ) : (
                  <AsyncStatus kind="empty" message="No requests recorded on this page." />
                )}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </section>
  );
}
