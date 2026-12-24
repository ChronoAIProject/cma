import { useId, useRef } from 'react';
import { ApiError } from '@cma/client';
import { useDomainQuery } from '../data/readScope';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Table, TableCell } from '../ui/Table';
import type { OperatorClient } from '../api/operator';

const freshness = {
  environment: 'Environment',
  fresh: 'Fresh',
  stale: 'Stale',
  cold_fallback: 'Cold fallback',
};

export function RuntimeSwitches({ client }: { readonly client: OperatorClient }) {
  const query = useDomainQuery(
    'operator',
    client,
    ['runtime-switches'],
    (signal) => client.admin.readRuntimeSwitches({ signal }),
    { retry: false, gcTime: 0 },
  );
  const data = query.error === null ? query.data : undefined;
  const error = query.error;
  const unavailable = error instanceof ApiError && error.status === 404;
  const denied = error instanceof ApiError && [401, 403].includes(error.status);
  const failed = error !== null && !unavailable && !denied;
  const statusId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  const rootRef = useRef<HTMLElement>(null);
  const { itemRef } = useFocusRecovery({ rootRef, keys: ['refresh'], fallbackRef: heading });
  return (
    <section
      ref={rootRef}
      tabIndex={-1}
      className="operator-settings"
      aria-label="Agent Manager runtime switches"
    >
      <h2 ref={heading} tabIndex={-1}>
        Agent Manager runtime switches
      </h2>
      {data ? (
        <>
          <p className="operator-notice">
            Read-only. Source: {data.source === 'environment' ? 'Environment' : 'Platform'}.
            Freshness: {freshness[data.freshness]}.
          </p>
          <Table
            label="Runtime switch values"
            columns={[{ header: 'Switch' }, { header: 'Effective value' }]}
            empty="No Agent Manager runtime switches were reported."
          >
            {data.registry
              .filter((item) => item.service === 'agent_manager')
              .map((item) => {
                const value = data.values[item.key];
                return (
                  <tr key={item.key}>
                    <th scope="row">
                      {item.description} <code>{item.key}</code>
                    </th>
                    <TableCell>
                      {value === undefined ? 'Unknown' : value ? 'Enabled' : 'Disabled'}
                    </TableCell>
                  </tr>
                );
              })}
          </Table>
        </>
      ) : (
        <AsyncStatus as="p" id={statusId} live="polite" className="operator-notice">
          {unavailable
            ? 'Runtime switches are unavailable on this server.'
            : denied
              ? 'Permission to read runtime switches was denied.'
              : failed && !query.isFetching
                ? 'Could not read runtime switches.'
                : 'Reading runtime switches…'}
        </AsyncStatus>
      )}
      {failed ? (
        <div className="operator-actions">
          <Button
            variant="outline"
            ref={itemRef('refresh')}
            aria-describedby={statusId}
            aria-disabled={query.isFetching || undefined}
            onClick={() => {
              if (!query.isFetching) void query.refetch();
            }}
          >
            Refresh switches
          </Button>
        </div>
      ) : null}
    </section>
  );
}
