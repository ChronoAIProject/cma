import { useOperatorReadActions } from '../data/operator/reads';
import { useId, useRef, useState } from 'react';
import type { PlatformSpend, SpendClosure } from '@cma/client';
import { AsyncStatus } from '../ui/AsyncStatus';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import type { OperatorClient } from '../api/operator';
import { operatorFailure, type OperatorFailure } from '../data/operator/failure';
import { FailureNotice, Timestamp } from './records';
import { SpendField } from './SpendField';

const closureLabels: Readonly<Record<SpendClosure['reason'], string>> = {
  spend_warning: 'Spend warning',
  spend_stop: 'Spend stop',
  metering_unavailable: 'Metering unavailable',
};

const observationFailures: Readonly<Record<string, string>> = {
  invalid_request:
    'The observation was refused. Check its time and units; a different observation for the same time may already exist.',
  model_budget_writes_unavailable:
    'Recording cloud observations is not available yet. Your entry has been retained.',
  platform_spend_unavailable:
    'Platform spend is temporarily unavailable. Your entry has been retained; check the status before recording again.',
};

const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;

function validObservationTime(value: string): boolean {
  if (!RFC3339.test(value) || Number.isNaN(Date.parse(value))) return false;
  // Detect calendar and hour rollover in the supplied time, before applying its offset.
  const localTime = value.slice(0, 19);
  return new Date(`${localTime}Z`).toISOString().slice(0, 19) === localTime;
}

function observationErrors(observedThrough: string, units: string) {
  const errors: { observedThrough?: string; units?: string } = {};
  if (!validObservationTime(observedThrough))
    errors.observedThrough =
      'Enter an RFC 3339 time with a time zone, such as 2026-11-30T00:00:00Z.';
  if (!/^(0|[1-9]\d*)$/.test(units) || !Number.isSafeInteger(Number(units)))
    errors.units = 'Enter a whole number of accounting units.';
  return errors;
}

/** Read-only platform spend state plus explicit cloud observation entry. */
export function SpendStatus({
  client,
  disabled,
}: {
  readonly client: OperatorClient;
  readonly disabled: boolean;
}) {
  const reads = useOperatorReadActions(client);
  const [spend, setSpend] = useState<PlatformSpend>();
  const [failure, setFailure] = useState<OperatorFailure>();
  const [observedThrough, setObservedThrough] = useState('');
  const [units, setUnits] = useState('');
  const [errors, setErrors] = useState<ReturnType<typeof observationErrors>>({});
  const [recorded, setRecorded] = useState(false);
  const pending = useRef(false);
  const disabledReason = useId();
  const run = async (
    operation: () => Promise<PlatformSpend>,
    record: boolean,
  ): Promise<ActionOutcome> => {
    // Both controls share one request slot, including events within a render tick.
    if (pending.current)
      return { kind: 'rejected', message: 'A spend request is already running.' };
    pending.current = true;
    setFailure(undefined);
    setRecorded(false);
    try {
      setSpend(await operation());
      if (record) {
        setRecorded(true);
        setObservedThrough('');
        setUnits('');
      }
      return {
        kind: 'succeeded',
        message: record ? 'Cloud observation recorded.' : 'Platform spend checked.',
      };
    } catch (error) {
      const result = operatorFailure(error);
      const message = record ? observationFailures[result.code ?? ''] : undefined;
      setFailure(message === undefined ? result : { ...result, message });
      return { kind: 'rejected', message: message ?? result.message };
    } finally {
      pending.current = false;
    }
  };
  const updateObservedThrough = (next: string) => {
    setObservedThrough(next);
    if (errors.observedThrough !== undefined)
      setErrors((previous) => ({
        ...previous,
        observedThrough: observationErrors(next, units).observedThrough,
      }));
  };
  const updateUnits = (next: string) => {
    setUnits(next);
    if (errors.units !== undefined)
      setErrors((previous) => ({
        ...previous,
        units: observationErrors(observedThrough, next).units,
      }));
  };
  const submit = async (): Promise<ActionOutcome> => {
    setRecorded(false);
    const next = observationErrors(observedThrough, units);
    setErrors(next);
    if (next.observedThrough !== undefined || next.units !== undefined)
      return { kind: 'rejected', message: 'Correct the cloud observation fields.' };
    // An uncertain write is never retried automatically; the operator checks status first.
    return run(
      () =>
        client.admin.recordSpendObservation({
          source: 'cloud',
          observed_through: observedThrough,
          units: Number(units),
        }),
      true,
    );
  };
  const checkAction = useAsyncAction({
    execute: () => run(reads.spend, false),
    availability: { allowed: true },
    pendingLabel: 'Checking platform spend…',
    unknownMessage: 'The platform spend check did not complete.',
    reportUnexpectedError: () => console.warn('Unexpected platform spend check failure.'),
  });
  const recordAction = useAsyncAction({
    execute: submit,
    availability: disabled ? { allowed: false, reasonId: disabledReason } : { allowed: true },
    pendingLabel: 'Recording cloud observation…',
    unknownMessage: 'The cloud observation could not be confirmed.',
    reportUnexpectedError: () => console.warn('Unexpected cloud observation failure.'),
  });
  const busy = checkAction.busy || recordAction.busy;
  const statusNode = busy ? (
    <p>{recordAction.busy ? recordAction.pendingLabel : checkAction.pendingLabel}</p>
  ) : spend === undefined ? null : !spend.metering_enabled ? (
    <p>
      Platform spend metering is not enabled. Configure{' '}
      <a href="#setting-platform_period">Platform Period</a> and{' '}
      <a href="#setting-cloud_metering">Cloud Metering</a> to enable it.
    </p>
  ) : (
    <p>
      {(spend.ledger?.closures ?? []).length === 0
        ? 'Platform spend is open. New spend commitments are admitted.'
        : 'Platform spend is closed to new commitments.'}
    </p>
  );
  return (
    <div>
      <h4>Platform spend status</h4>
      <div className="operator-actions">
        <ActionButton
          variant="outline"
          size="sm"
          action={{ ...checkAction, canRun: checkAction.canRun && !recordAction.busy }}
        >
          Check platform spend
        </ActionButton>
      </div>
      <AsyncStatus
        className={statusNode === null ? 'sr-only' : undefined}
        live="polite"
        aria-atomic="true"
      >
        {statusNode}
      </AsyncStatus>
      {spend?.metering_enabled === true ? <SpendDetails spend={spend} /> : null}
      {spend?.metering_enabled === true ? (
        <div>
          <h4>Record cloud observation</h4>
          <p className="operator-notice">
            Record the cloud cost observed through a time in this period. Observations are
            immutable; a conflicting observation for the same time is refused.
          </p>
          <div className="operator-settings-grid">
            <SpendField
              label="Observed through (RFC 3339)"
              value={observedThrough}
              disabled={disabled || busy}
              error={errors.observedThrough}
              onChange={updateObservedThrough}
            />
            <SpendField
              label="Cloud units"
              value={units}
              numeric
              disabled={disabled || busy}
              error={errors.units}
              onChange={updateUnits}
            />
          </div>
          <div className="operator-actions">
            <ActionButton
              variant="outline"
              size="sm"
              action={{ ...recordAction, canRun: recordAction.canRun && !checkAction.busy }}
            >
              Record cloud observation
            </ActionButton>
            {disabled && (
              <span id={disabledReason} hidden>
                Cloud observation entry is unavailable.
              </span>
            )}
          </div>
          {recorded ? (
            <AsyncStatus as="p" live="polite">
              Cloud observation recorded.
            </AsyncStatus>
          ) : null}
        </div>
      ) : null}
      <FailureNotice failure={failure} />
    </div>
  );
}

function SpendDetails({ spend }: { readonly spend: PlatformSpend }) {
  const ledger = spend.ledger;
  const closures = ledger?.closures ?? [];
  return (
    <div className="operator-detail">
      {closures.length === 0 ? null : (
        <ul>
          {closures.map((closure) => (
            <li key={`${closure.reason}:${closure.since}`}>
              {closureLabels[closure.reason]} since <Timestamp value={closure.since} />
            </li>
          ))}
        </ul>
      )}
      <dl>
        {spend.levels === undefined ? null : (
          <>
            <dt>Warning level</dt>
            <dd>{spend.levels.warning}</dd>
            <dt>Stop level</dt>
            <dd>{spend.levels.stop}</dd>
            <dt>Disposable level</dt>
            <dd>{spend.levels.disposable}</dd>
          </>
        )}
        {spend.committed === undefined ? null : (
          <>
            <dt>Committed</dt>
            <dd>{spend.committed}</dd>
          </>
        )}
        {ledger === undefined ? null : (
          <>
            <dt>Period</dt>
            <dd>
              <Timestamp value={ledger.period_start} /> – <Timestamp value={ledger.period_end} />
            </dd>
            <dt>Latest cloud observation</dt>
            <dd>
              {ledger.cloud === undefined ? (
                'None recorded in this period'
              ) : (
                <>
                  {ledger.cloud.units} units through{' '}
                  <Timestamp value={ledger.cloud.observed_through} />
                  , recorded <Timestamp value={ledger.cloud.recorded_at} />
                </>
              )}
            </dd>
          </>
        )}
      </dl>
    </div>
  );
}
