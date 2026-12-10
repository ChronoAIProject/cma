import { ApiError } from '@cma/client';
import { useDomainQuery } from '../data/readScope';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Table, TableCell } from '../ui/Table';
import type { OperatorClient } from './client';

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
  return (
    <section className="operator-settings" aria-label="Agent Manager runtime switches">
      <h2>Agent Manager runtime switches</h2>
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
        <AsyncStatus as="p" live="polite" className="operator-notice">
          {error instanceof ApiError && error.status === 404
            ? 'Runtime switches are unavailable on this server.'
            : error instanceof ApiError && [401, 403].includes(error.status)
              ? 'Permission to read runtime switches was denied.'
              : error
                ? 'Could not read runtime switches.'
                : 'Reading runtime switches…'}
        </AsyncStatus>
      )}
    </section>
  );
}
