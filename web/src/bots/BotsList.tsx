import { useState } from 'react';
import { PageHeader } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { AppRoute } from '../routing/routes';
import { ResourceLink } from '../resources/ResourceLink';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Badge } from '../ui/Badge';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { Table, TableCell } from '../ui/Table';
import { readProblem, stateLabels, stateTones } from './model';
import { botList } from '../data/bots/reads';
import { useRead } from '../data/read/useRead';

const COLUMNS = [
  { header: 'Name' },
  { header: 'State' },
  { header: 'Provider level' },
  { header: 'Last test' },
  { header: 'Updated' },
];

export function BotsList({ onNavigate }: { readonly onNavigate: (route: AppRoute) => void }) {
  const [cursors, setCursors] = useState<readonly (string | undefined)[]>([undefined]);
  const cursor = cursors.at(-1);
  const consumers = useRead(botList, { after: cursor });
  const page = consumers.state === 'ready' ? consumers.value : undefined;
  const error = readProblem(consumers);
  const notice = error === undefined ? null : <Alert tone="error">{error}</Alert>;
  useDocumentTitle('Consumers');
  return (
    <section aria-labelledby="bots-title">
      <div className="bots__header">
        <PageHeader
          breadcrumb={[{ label: 'Event Gateway' }, { label: 'Consumers' }]}
          title="Consumers"
          headingId="bots-title"
          description="Choose an Event Gateway connection and configure the Agent that handles its messages."
          actions={
            <>
              <Button
                variant="outline"
                icon={<IconRefreshOutline16 />}
                aria-label="Refresh consumers"
                onClick={() => void consumers.refresh()}
              >
                Refresh
              </Button>
              <Button variant="primary" onClick={() => onNavigate({ kind: 'bot_new' })}>
                New consumer
              </Button>
            </>
          }
        />
      </div>
      <div className="bots__body">
        {page === undefined ? notice : null}
        <Table
          label="Your consumers"
          placement="bots__table"
          columns={COLUMNS}
          loading={consumers.state === 'loading'}
          loadingLabel="Loading consumers"
          empty={
            page === undefined
              ? undefined
              : cursors.length === 1
                ? 'No consumers yet'
                : 'No consumers on this page.'
          }
        >
          {page?.items.map((bot) => (
            <tr key={bot.bot_id}>
              <TableCell>
                <ResourceLink route={{ kind: 'bot', botId: bot.bot_id }} onNavigate={onNavigate}>
                  {bot.name}
                </ResourceLink>
              </TableCell>
              <TableCell>
                <Badge tone={stateTones[bot.state]}>{stateLabels[bot.state]}</Badge>
              </TableCell>
              <TableCell>{bot.channel?.level ?? 'Not reported'}</TableCell>
              <TableCell>
                {bot.last_test === null
                  ? 'Not tested'
                  : `Accepted after ${String(bot.last_test.accepted_after_ms)} ms`}
              </TableCell>
              <TableCell>
                <time dateTime={bot.updated_at}>{new Date(bot.updated_at).toLocaleString()}</time>
              </TableCell>
            </tr>
          ))}
        </Table>
        {consumers.state !== 'ready' ? null : (
          <nav className="bots__actions" aria-label="Consumer pages">
            <Button
              variant="outline"
              size="sm"
              aria-label="Previous page"
              disabled={cursors.length === 1}
              onClick={() => setCursors((values) => values.slice(0, -1))}
            >
              Previous
            </Button>
            <span>Page {cursors.length}</span>
            <Button
              variant="outline"
              size="sm"
              aria-label="Next page"
              disabled={
                !consumers.fresh ||
                consumers.value.next_after === null ||
                cursors.includes(consumers.value.next_after)
              }
              onClick={() =>
                setCursors((values) => [...values, consumers.value.next_after ?? undefined])
              }
            >
              Next
            </Button>
            {consumers.value.next_after === null ? null : (
              <AsyncStatus as="span" live="polite" className="bots__refresh-status">
                {!consumers.fresh && !consumers.refreshRequested && error === undefined
                  ? 'The list must be checked again before you can open the next page.'
                  : null}
              </AsyncStatus>
            )}
          </nav>
        )}
        {page === undefined ? null : notice}
      </div>
    </section>
  );
}
