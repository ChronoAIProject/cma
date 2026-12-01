import { useEffect, useId, useState } from 'react';
import type { AccountQuota, Cma } from '@cma/client';
import './AccountLimits.css';

type LoadState = { kind: 'ready'; quota: AccountQuota } | { kind: 'unavailable' };

export function AccountLimits({
  api,
  active,
}: {
  api: Pick<Cma['accountQuotas'], 'read'>;
  active: boolean;
}) {
  const panel = useId();
  const [expanded, setExpanded] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<LoadState>();
  useEffect(() => {
    if (!active || !expanded) return;
    const controller = new AbortController();
    void api.read({ signal: controller.signal }).then(
      (quota) => {
        if (!controller.signal.aborted) setResult({ kind: 'ready', quota });
      },
      () => {
        if (!controller.signal.aborted) setResult({ kind: 'unavailable' });
      },
    );
    return () => controller.abort();
  }, [active, api, attempt, expanded]);

  return (
    <div className="account-limits">
      <div className="account-limits__bar">
        <p className="usage-section-description">Usage only, not a bill</p>
        <button
          type="button"
          className="account-limits__toggle"
          aria-expanded={expanded}
          aria-controls={panel}
          onClick={() => {
            setResult(undefined);
            setExpanded(!expanded);
          }}
        >
          Account limits
        </button>
      </div>
      <section id={panel} aria-label="Account limits" hidden={!expanded}>
        {result?.kind === 'ready' ? (
          <Limits quota={result.quota} />
        ) : result?.kind === 'unavailable' ? (
          <>
            <p role="status">Account limits are temporarily unavailable.</p>
            <button
              type="button"
              onClick={() => {
                setResult(undefined);
                setAttempt(attempt + 1);
              }}
            >
              Retry
            </button>
          </>
        ) : (
          <p role="status">Loading account limits…</p>
        )}
      </section>
    </div>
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
      <div>
        <dt>Model credits</dt>
        <dd>Check your credits in NyxID.</dd>
      </div>
    </dl>
  );
}
