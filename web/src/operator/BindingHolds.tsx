import { useEffect, useId, useState } from 'react';
import { ApiError, type BindingHold, type BindingHoldOverview } from '@cma/client';
import { useBindingObservations } from '../data/operator';
import { ActionButton } from '../ui/actions/ActionButton';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import type { OperatorClient } from './client';
import './BindingHolds.css';

export function BindingHolds({ client }: { readonly client: OperatorClient }) {
  const query = useBindingObservations(client);
  const [waiting, setWaiting] = useState(false);
  const [explicit, setExplicit] = useState(false);
  const statusId = useId();
  const failureId = useId();
  const showVisibleBusy = query.isPending || query.isFetching;
  const failure = showVisibleBusy ? null : query.error;
  const denied = failure instanceof ApiError && [401, 403].includes(failure.status);
  const retryAt =
    failure instanceof ApiError ? query.errorUpdatedAt + (failure.retryAfterMs ?? 0) : 0;
  const data = !showVisibleBusy && failure === null ? query.data : undefined;
  const error =
    failure === null
      ? undefined
      : denied
        ? 'Current permission could not be confirmed. Check your account access to continue.'
        : 'Runtime binding observations are unavailable. Refresh to check again.';
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      const remaining = retryAt - Date.now();
      setWaiting(remaining > 0);
      if (remaining > 0) timer = setTimeout(update, Math.min(remaining, 60_000));
    };
    update();
    return () => clearTimeout(timer);
  }, [retryAt]);
  async function refresh(): Promise<ActionOutcome> {
    if (showVisibleBusy || denied || Date.now() < retryAt)
      return { kind: 'rejected', message: 'Binding observations cannot be refreshed right now.' };
    setExplicit(true);
    const result = await query.refetch({ cancelRefetch: false });
    if (result.isSuccess) return { kind: 'succeeded', message: 'Binding observations updated.' };
    const deniedInResponse =
      result.error instanceof ApiError && [401, 403].includes(result.error.status);
    return {
      kind: 'rejected',
      message: deniedInResponse
        ? 'Current permission could not be confirmed. Check your account access to continue.'
        : 'Runtime binding observations are unavailable. Refresh to check again.',
    };
  }

  const refreshAction = useAsyncAction({
    execute: refresh,
    availability:
      denied || waiting
        ? { allowed: false, reasonId: failureId }
        : showVisibleBusy && !explicit
          ? { allowed: false, reasonId: statusId }
          : { allowed: true },
    pendingLabel: 'Refreshing binding observations…',
    unknownMessage: 'The binding observations refresh did not complete.',
    reportUnexpectedError: () => console.warn('Unexpected binding observations refresh failure.'),
  });
  const statusAnnouncement = showVisibleBusy
    ? explicit
      ? 'Refreshing binding observations…'
      : 'Reading binding observations…'
    : !explicit
      ? ''
      : error
        ? 'Binding observations refresh failed.'
        : data
          ? `Binding observations updated: ${data.observed_sandboxes} held (${data.reports.length} of ${data.registered_reporters} reporters, read at ${formatObservationTime(data.observed_at)}).${data.unavailable_reporters > 0 || data.truncated ? ' Some reporters unavailable.' : ''}`
          : '';
  return (
    <section className="binding-holds" aria-label="Deferred runtime bindings">
      <header className="binding-holds__header">
        <h2>Deferred runtime bindings</h2>
        <div className="operator-actions">
          <ActionButton variant="outline" size="sm" action={refreshAction}>
            Refresh binding observations
          </ActionButton>
        </div>
      </header>
      <p className="operator-notice">
        This diagnostic counts only Sandboxes whose runtime binding has been deferred. Registered
        reporters may omit starting or unreachable processes. Reading this panel does not retry a
        binding.
      </p>
      <AsyncStatus
        as="p"
        id={statusId}
        className={showVisibleBusy ? undefined : 'sr-only'}
        live="polite"
        aria-atomic="true"
      >
        {statusAnnouncement}
      </AsyncStatus>
      {error && (
        <div id={failureId} className="operator-failure" role="alert">
          <p>{error}</p>
          {waiting && <p>Wait for the server’s retry delay before refreshing.</p>}
        </div>
      )}
      {data && (
        <>
          <p>
            <strong>
              {data.observed_sandboxes} {data.observed_sandboxes === 1 ? 'Sandbox' : 'Sandboxes'}{' '}
              with deferred bindings
            </strong>{' '}
            · {data.reports.length} of {data.registered_reporters} sampled reporters answered.
          </p>
          <p className="operator-notice">
            Read at <ObservationTime value={data.observed_at} />. Refresh for a new observation.
          </p>
          {(data.unavailable_reporters > 0 || data.truncated) && (
            <p className="binding-holds__incomplete">
              Incomplete observation. {data.unavailable_reporters} sampled reporters were
              unavailable.
              {data.truncated
                ? ' The result reached a reporting limit or omitted unavailable records.'
                : ''}
            </p>
          )}
          {data.observed_sandboxes === 0 ? (
            <p>No held bindings were observed in the returned samples.</p>
          ) : (
            <ul className="binding-holds__groups">
              {groupHolds(data).map((group) => (
                <li key={group.id}>
                  <h3>Sandbox {group.id}</h3>
                  <ul className="binding-holds__observations">
                    {group.observations.map(({ reporter, observedAt, hold }) => (
                      <li key={reporter}>
                        <h4>Reporter {reporter}</h4>
                        <p className="operator-notice">
                          Captured <ObservationTime value={observedAt} />
                        </p>
                        <dl>
                          <dt>Owner</dt>
                          <dd>{hold.owner_name ?? 'Name unavailable'}</dd>
                          <dt>Hold reason</dt>
                          <dd>{reasons[hold.reason]}</dd>
                          <dt>First held in this process</dt>
                          <dd>
                            <ObservationTime value={hold.first_held_at} />
                          </dd>
                          <dt>Attempts in this process</dt>
                          <dd>{hold.attempts}</dd>
                          <dt>Retry</dt>
                          <dd>
                            {hold.phase === 'retrying' ? (
                              'Retrying at observation time'
                            ) : (
                              <>
                                Eligible no earlier than{' '}
                                <ObservationTime value={hold.retry_not_before!} />
                              </>
                            )}
                          </dd>
                          <dt>Last adapter error class</dt>
                          <dd>
                            {hold.adapter_error_class === 'unavailable'
                              ? 'Unavailable'
                              : 'Not recorded'}
                          </dd>
                        </dl>
                      </li>
                    ))}
                  </ul>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </section>
  );
}

const reasons: Record<BindingHold['reason'], string> = {
  unavailable: 'Unavailable',
  raced: 'Concurrent change',
  cancelled: 'Cancelled attempt',
  deadline: 'Deadline reached',
  corrupt: 'Invalid retained state',
  conflict: 'State conflict',
  refused: 'Refused',
};

function formatObservationTime(value: string): string {
  return new Date(value).toLocaleString();
}

function ObservationTime({ value }: { readonly value: string }) {
  return <time dateTime={value}>{formatObservationTime(value)}</time>;
}

function groupHolds(data: BindingHoldOverview) {
  const groups = new Map<string, { reporter: string; observedAt: string; hold: BindingHold }[]>();
  for (const { reporter, sample } of data.reports) {
    for (const hold of sample.holds) {
      const entries = groups.get(hold.sandbox_id) ?? [];
      entries.push({ reporter, observedAt: sample.observed_at, hold });
      groups.set(hold.sandbox_id, entries);
    }
  }
  return [...groups].map(([id, observations]) => ({ id, observations }));
}
