import { useLayoutEffect, useId, useRef, useState, type RefObject } from 'react';
import type { AccountQuota } from '@cma/client';
import { useAccountQuota, type QuotaReader } from '../data/usage';
import { Button } from '../ui/Button';
import './AccountLimits.css';

export function AccountLimits({ api, active }: { api: QuotaReader; active: boolean }) {
  const panel = useId();
  const disclosure = useRef<HTMLButtonElement>(null);
  const [expanded, setExpanded] = useState(false);

  return (
    <div className="account-limits">
      <div className="account-limits__bar">
        <p className="usage-section-description">Usage only, not a bill</p>
        <button
          type="button"
          ref={disclosure}
          className="account-limits__toggle"
          aria-expanded={expanded}
          aria-controls={panel}
          onClick={() => setExpanded(!expanded)}
        >
          Account limits
        </button>
      </div>
      <section id={panel} aria-label="Account limits" hidden={!expanded}>
        {active && expanded && <AccountLimitsRead api={api} disclosure={disclosure} />}
      </section>
    </div>
  );
}

function AccountLimitsRead({
  api,
  disclosure,
}: {
  api: QuotaReader;
  disclosure: RefObject<HTMLButtonElement | null>;
}) {
  const retry = useRef<HTMLButtonElement>(null);
  const [attempt, setAttempt] = useState(0);
  const query = useAccountQuota(api);
  const pending = query.isPending || query.isFetching;
  const retrying = pending && attempt > 0;
  const quota = !pending && !query.isError ? query.data : undefined;
  const ready = quota !== undefined;
  const restoreFocus = useRef(false);
  let status = '';
  if (ready) {
    if (attempt > 0) status = 'Account limits updated.';
  } else if (pending) {
    status = retrying ? 'Retrying account limits…' : 'Loading account limits…';
  } else {
    status = 'Account limits are temporarily unavailable.';
  }
  useLayoutEffect(() => {
    if (ready && restoreFocus.current && document.activeElement === document.body) {
      disclosure.current?.focus({ preventScroll: true });
    }
    if (!pending) restoreFocus.current = false;
  }, [disclosure, pending, ready]);

  return (
    <>
      <p role="status" aria-atomic="true" className={ready ? 'sr-only' : undefined}>
        {status}
      </p>
      {ready && <Limits quota={quota} />}
      {(retrying || query.isError) && (
        <Button
          ref={retry}
          size="sm"
          aria-disabled={pending}
          onClick={() => {
            if (!pending) {
              restoreFocus.current = document.activeElement === retry.current;
              setAttempt(attempt + 1);
              void query.refetch();
            }
          }}
        >
          Retry
        </Button>
      )}
    </>
  );
}

function Limits({ quota }: { quota: AccountQuota }) {
  const { sandboxes, daily_model_budget: budget, request_rates: rates } = quota;
  const reset = budget.status === 'active' ? new Date(budget.reset_at) : null;
  return (
    <dl className="account-limits__facts">
      <div>
        <dt>Sandbox slots</dt>
        <dd>
          {sandboxes
            ? `${sandboxes.used.toLocaleString()} of ${sandboxes.limit.toLocaleString()} used`
            : 'Temporarily unavailable'}
        </dd>
        {sandboxes?.available === 0 && (
          <dd>Review your Sandboxes to free a slot before creating another.</dd>
        )}
      </div>
      <div>
        <dt>Daily model budget</dt>
        {budget.status === 'active' && (
          <>
            {budget.available_units === null ? (
              <dd>{budget.limit_units.toLocaleString()} units per day. Availability pending.</dd>
            ) : (
              <dd>
                {budget.available_units.toLocaleString()} of {budget.limit_units.toLocaleString()}{' '}
                units available
              </dd>
            )}
            {reset && Number.isFinite(reset.getTime()) && (
              <dd>
                {budget.available_units === 0 ? 'Try again after ' : 'Resets '}
                <time dateTime={budget.reset_at}>{reset.toLocaleString()}</time>
              </dd>
            )}
          </>
        )}
        {budget.status === 'inactive' && <dd>No daily model budget is configured.</dd>}
        {budget.status === 'unavailable' && <dd>Temporarily unavailable</dd>}
      </div>
      <div>
        <dt>Request rates</dt>
        <dd>General requests: {rates.default_per_minute.toLocaleString()} per minute</dd>
        <dd>Creation requests: {rates.create_per_minute.toLocaleString()} per minute</dd>
        <dd>
          {rates.response_input_tier ? 'Agent and Responses inputs' : 'Agent input'}:{' '}
          {rates.input_per_minute.toLocaleString()} per minute
        </dd>
        <dd>If a request is rate limited, retry after the wait shown in the response.</dd>
      </div>
    </dl>
  );
}
