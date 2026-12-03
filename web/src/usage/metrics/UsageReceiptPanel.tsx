import { focusTarget } from '../../ui/focus';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useLayoutEffect, useRef, useState } from 'react';
import type { UsageReceiptQuery } from '@cma/client';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { MetricsNotice } from './MetricsNotice';
import { localDateTimeInput, utcDateTimeValue } from './CustomRangeFields';
import { type MetricsClient } from './model';
import { useUsageReceipt } from '../../data/usageMembers';
import { UsageReceiptDetail } from './UsageReceiptDetail';

export function UsageReceiptPanel({
  api,
  sandbox,
  atMs,
  active,
}: {
  readonly api: MetricsClient;
  readonly sandbox: string;
  readonly atMs: number;
  readonly active: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState<UsageReceiptQuery>({ atMs });
  const revisionHeading = useRef<HTMLHeadingElement>(null);
  const [time, setTime] = useState(() =>
    localDateTimeInput(new Date(atMs).toISOString(), 'second'),
  );
  const result = useUsageReceipt(api, sandbox, query, open && active);
  const receipt = result.revalidating ? undefined : result.data?.view?.receipt;
  const unavailable = result.data !== undefined && result.data.view === undefined;
  const requestedTime = Date.parse(utcDateTimeValue(time));

  useLayoutEffect(() => {
    // The old revision's action unmounts while its predecessor is being read.
    if (query.revision !== undefined) focusTarget(revisionHeading.current);
  }, [query]);

  return (
    <section aria-label="Usage receipt" className="usage-receipt">
      <Button size="sm" aria-expanded={open} onClick={() => setOpen((value) => !value)}>
        Usage receipt
      </Button>
      {open && active && (
        <>
          {!unavailable && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (Number.isFinite(requestedTime) && requestedTime >= 0) {
                  if (query.atMs === requestedTime && query.revision === undefined) result.retry();
                  else setQuery({ atMs: requestedTime });
                }
              }}
            >
              <label className="usage-filter-field">
                <span>Time within period (local time)</span>
                <Input
                  type="datetime-local"
                  step={1}
                  value={time}
                  onChange={(event) => setTime(event.currentTarget.value)}
                  required
                />
              </label>
              <Button
                type="submit"
                size="sm"
                disabled={!Number.isFinite(requestedTime) || requestedTime < 0}
              >
                Find usage receipt
              </Button>
            </form>
          )}
          {(receipt || query.revision !== undefined) && (
            <h3
              ref={revisionHeading}
              tabIndex={query.revision === undefined ? -1 : 0}
              aria-live="polite"
            >
              {receipt
                ? `Revision ${receipt.revision}${receipt.correction_of ? ' · Corrected' : ''}`
                : 'Previous revision'}
            </h3>
          )}
          {result.loading && (
            <AsyncStatus as="p" live="polite">
              Loading usage receipt…
            </AsyncStatus>
          )}
          <MetricsNotice failure={result.error} onRetry={result.retry} />
          {unavailable && (
            <AsyncStatus as="p" live="polite">
              Usage receipts are unavailable.
            </AsyncStatus>
          )}
          {result.data?.view?.receipt === null && (
            <AsyncStatus as="p" live="polite">
              No measured receipt for this period. Lifecycle history shows allocated usage from
              older records.
            </AsyncStatus>
          )}
          {receipt && (
            <UsageReceiptDetail
              key={receipt.evidence_id}
              api={api}
              sandbox={sandbox}
              receipt={receipt}
              onPrevious={() => {
                if (!receipt.correction_of) return;
                setQuery({
                  atMs: receipt.from_ms,
                  revision: receipt.revision - 1,
                  expectedEvidence: receipt.correction_of,
                });
              }}
            />
          )}
        </>
      )}
    </section>
  );
}
