import { useEffect, useId, useState } from 'react';
import { ApiError, type BindingHold, type BindingHoldOverview } from '@cma/client';
import { useBindingObservations } from '../data/operator/reads';
import { ActionButton } from '../ui/actions/ActionButton';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import type { OperatorClient } from '../api/operator';
import { IconRefreshOutline16 } from '../ui/icons';
import styles from './BindingHolds.module.css';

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
  const incomplete =
    data && (data.unavailable_reporters > 0 || data.truncated || !data.registered_reporters);
  const statusAnnouncement = showVisibleBusy
    ? explicit
      ? 'Refreshing binding observations…'
      : 'Reading binding observations…'
    : !explicit
      ? ''
      : error
        ? 'Binding observations refresh failed.'
        : data
          ? `Binding observations updated: ${data.observed_sandboxes} held (${reporterCount(data)}, read at ${formatObservationTime(data.observed_at)}).${incomplete ? ' Incomplete observation.' : ''}`
          : '';
  return (
    <section className={styles.panel} aria-label="Deferred runtime bindings">
      <header className={styles.header}>
        <div>
          <h3>
            {data
              ? `${data.observed_sandboxes} ${data.observed_sandboxes === 1 ? 'Sandbox' : 'Sandboxes'} with deferred bindings`
              : 'Deferred runtime bindings'}
          </h3>
          {incomplete && <p className={styles.meta}>Incomplete observation</p>}
        </div>
        <ActionButton
          action={refreshAction}
          aria-label="Refresh binding observations"
          icon={<IconRefreshOutline16 />}
          placement={styles.refreshPlacement}
          variant="outline"
        >
          Refresh
        </ActionButton>
      </header>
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
          {data.observed_sandboxes === 0 ? (
            <p>No held bindings were observed in the returned samples.</p>
          ) : (
            <ul className={styles.groups}>
              {groupHolds(data).map((group) => (
                <li key={group.id}>
                  <h4>Sandbox {group.id}</h4>
                  <ul className={styles.observations}>
                    {group.observations.map(({ reporter, observedAt, hold }) => (
                      <li key={reporter}>
                        <dl className={styles.facts}>
                          <div>
                            <dt>Owner</dt>
                            <dd>{hold.owner_name ?? 'Name unavailable'}</dd>
                          </div>
                          <div>
                            <dt>Hold reason</dt>
                            <dd>{reasons[hold.reason]}</dd>
                          </div>
                          <div>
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
                          </div>
                        </dl>
                        <div className={styles.meta}>
                          <p>
                            Reporter {reporter} · Captured <ObservationTime value={observedAt} />
                          </p>
                          <p>
                            First held <ObservationTime value={hold.first_held_at} /> ·{' '}
                            {hold.attempts} {hold.attempts === 1 ? 'attempt' : 'attempts'} in this
                            process
                          </p>
                          <p>
                            Last adapter error class ·{' '}
                            <span>
                              {hold.adapter_error_class === 'unavailable'
                                ? 'Unavailable'
                                : 'Not recorded'}
                            </span>
                          </p>
                        </div>
                      </li>
                    ))}
                  </ul>
                </li>
              ))}
            </ul>
          )}
          <footer className={styles.meta}>
            <p>
              Read at <ObservationTime value={data.observed_at} /> · {reporterCount(data)}
              {data.registered_reporters > 0 ? ' responded.' : '.'}
            </p>
            {data.unavailable_reporters > 0 && (
              <p>
                {data.unavailable_reporters === 1
                  ? '1 reporter was unavailable.'
                  : `${data.unavailable_reporters} reporters were unavailable.`}
              </p>
            )}
            {data.truncated && (
              <p>The result reached a reporting limit or omitted unavailable records.</p>
            )}
            <p>
              This count includes only Sandboxes with deferred bindings. Registered reporters may
              omit starting or unreachable processes. Refreshing does not retry a binding.
            </p>
          </footer>
        </>
      )}
    </section>
  );
}

function reporterCount(data: BindingHoldOverview) {
  if (data.registered_reporters === 0) return 'No reporters registered';
  if (data.registered_reporters === 1) return data.reports.length ? '1 reporter' : 'No reporters';
  return `${data.reports.length} of ${data.registered_reporters} reporters`;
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
