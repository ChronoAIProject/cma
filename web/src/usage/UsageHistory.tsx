import { useCallback, useEffect, useRef, useState } from 'react';
import type { Cma, SandboxUsageEvents } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Table, TableCell } from '../ui/Table';
import { stateWord } from '../operator/records';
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
  const load = useCallback(
    (signal: AbortSignal) => client.events(id, { ...request, limit: 50, signal }),
    [client, id, request],
  );
  const [stored, setStored] = useState<
    { load: typeof load } & ({ kind: 'success'; page: SandboxUsageEvents } | { kind: 'error' })
  >();
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const controller = new AbortController();
    void load(controller.signal).then(
      (page) => {
        if (!controller.signal.aborted) setStored({ load, kind: 'success', page });
      },
      () => {
        if (!controller.signal.aborted) setStored({ load, kind: 'error' });
      },
    );
    return () => controller.abort();
  }, [load]);
  const result = stored?.load === load ? stored : undefined;
  const page = result?.kind === 'success' ? result.page : undefined;
  // The ledger identifies a transaction by Sandbox and revision. Distinct
  // checkpoints can have identical times and resource quantities.
  const transactions = new Map(page?.items.map((event) => [event.transaction_id, event]));
  const next = page?.next;
  function retry() {
    close.current?.focus();
    setRequest({ cursor });
  }
  return (
    <section aria-label="Sandbox usage history">
      <h3>Lifecycle history</h3>
      <p className="usage-history-sandbox">{id}</p>
      <Button ref={close} onClick={onClose}>
        Close history
      </Button>
      {result?.kind === 'error' ? (
        <Alert
          tone="error"
          title="History unavailable"
          actions={<Button onClick={retry}>Retry history</Button>}
        />
      ) : page?.items.length === 0 ? (
        <p role="status">No usage intervals recorded.</p>
      ) : (
        <Table
          label="Usage intervals"
          loading={!result}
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
      {cursor ? <Button onClick={() => setRequest({})}>First history page</Button> : null}
      {next ? (
        <Button onClick={() => setRequest({ cursor: next })}>Next history page</Button>
      ) : null}
    </section>
  );
}
