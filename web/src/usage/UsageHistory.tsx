import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useRef, useState } from 'react';
import type { Cma } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Table, TableCell } from '../ui/Table';
import { stateWord } from '../vocabulary/states';
import { useUsageHistory } from '../data/usage/reads';
import { uptime, usageTime } from './format';

export function UsageHistory({
  client,
  id,
  onClose,
}: {
  readonly client: Pick<Cma['usage'], 'events'>;
  readonly id: string;
  readonly onClose: () => void;
}) {
  const [request, setRequest] = useState<{ cursor?: string }>({});
  const { cursor } = request;
  const query = useUsageHistory(client, id, cursor);
  const close = useRef<HTMLButtonElement>(null);
  const failed = query.isError && !query.isFetching;
  const page = !failed && !query.isFetching ? query.data : undefined;
  // The ledger identifies a transaction by Sandbox and revision. Distinct
  // checkpoints can have identical times and resource quantities.
  const transactions = new Map(page?.items.map((event) => [event.transaction_id, event]));
  const next = page?.next;
  function retry() {
    focusTarget(close.current);
    void query.refetch();
  }
  return (
    <section className="usage-history" aria-label="Sandbox usage history">
      <div className="usage-section-heading">
        <div>
          <h3>Lifecycle history</h3>
          <p className="usage-history-sandbox">{id}</p>
        </div>
        <Button ref={close} variant="outline" size="sm" onClick={onClose}>
          Close history
        </Button>
      </div>
      {failed ? (
        <Alert
          tone="error"
          title="History unavailable"
          actions={
            <Button variant="outline" size="sm" onClick={retry}>
              Retry history
            </Button>
          }
        />
      ) : page?.items.length === 0 ? (
        <AsyncStatus as="p" live="polite">
          No usage intervals recorded.
        </AsyncStatus>
      ) : (
        <Table
          label="Usage intervals"
          loading={!page}
          columns={[
            { header: 'Event' },
            { header: 'Revision' },
            { header: 'Time (SGT)' },
            { header: 'Interval uptime' },
            { header: 'Interval CPU (millicores)' },
            { header: 'Interval RAM (MiB)' },
            { header: 'Interval disk (GiB)' },
          ]}
        >
          {[...transactions.values()].map((event) => (
            <tr key={event.transaction_id}>
              <TableCell>{stateWord(event.kind)}</TableCell>
              <TableCell>{event.revision}</TableCell>
              <TableCell>{usageTime(event.ended_at)}</TableCell>
              <TableCell>{uptime(event.quantity.uptime_seconds)}</TableCell>
              <TableCell>{event.allocation.cpu_millis}</TableCell>
              <TableCell>{event.allocation.memory_mib}</TableCell>
              <TableCell>{event.allocation.disk_gib}</TableCell>
            </tr>
          ))}
        </Table>
      )}
      {cursor || next ? (
        <div className="usage-metric-actions">
          {cursor ? (
            <Button variant="outline" size="sm" onClick={() => setRequest({})}>
              First history page
            </Button>
          ) : null}
          {next ? (
            <Button variant="outline" size="sm" onClick={() => setRequest({ cursor: next })}>
              Next history page
            </Button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
