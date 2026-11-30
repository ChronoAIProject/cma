import { useEffect, useRef, useState } from 'react';
import type { UsageReceipt, UsageReceiptView } from '@cma/client';
import { Button } from '../../ui/Button';
import { downloadSavedDocument } from '../../documents/savedExport';

type Interval = UsageReceipt['metrics'][number]['intervals'][number];
const statusLabel: Record<Interval['measurement_status'], string> = {
  measured: 'Measured',
  estimated: 'Estimated',
  pending: 'Pending',
  unmapped: 'Unmapped',
  not_running: 'Not running',
  not_allocated: 'Not allocated',
};
const reasonLabel: Record<NonNullable<Interval['reason']>, string> = {
  missing_allocation: 'Allocation evidence missing',
  no_observation: 'Observation missing',
  no_usable_pvc_sample: 'Usable disk sample missing',
  attribution_unresolved: 'Attribution unresolved',
  counter_reset: 'Counter reset',
  precision: 'Insufficient precision',
  sampling_gap: 'Sampling gap',
  multiple_physical_series: 'Multiple sample series',
};
const derivationLabel: Record<NonNullable<Interval['derivation']>, string> = {
  counter_delta: 'Counter change',
  proportional_counter_delta: 'Proportional counter change, capped at allocation',
  left_hold: 'Last observation carried forward',
  neighboring_rates: 'Neighboring measurements, capped at allocation',
};
const metricLabels: Record<string, string> = {
  'cma.sandbox.cpu.runtime_core_seconds': 'CPU time',
  'cma.sandbox.ram.working_set_gib_seconds': 'Memory working set',
  'cma.sandbox.disk.pvc_used_gib_seconds': 'Disk usage',
};
const unitLabels: Record<UsageReceipt['metrics'][number]['unit'], string> = {
  core_seconds: 'core-seconds',
  byte_milliseconds: 'byte-milliseconds',
};
const time = (ms: number) => new Date(ms).toISOString();
const quantity = (value: Interval['measured_quantity']) =>
  value === null
    ? '—'
    : value.denominator === '1'
      ? value.numerator
      : `${value.numerator}/${value.denominator}`;

export function UsageReceiptDetail({
  receipt,
  onPrevious,
  readExact,
}: {
  readonly receipt: UsageReceipt;
  readonly onPrevious: () => void;
  readonly readExact: (signal: AbortSignal) => Promise<UsageReceiptView | undefined> | undefined;
}) {
  const request = useRef<AbortController | null>(null);
  const [exportState, setExportState] = useState<'idle' | 'loading' | 'unavailable'>('idle');
  useEffect(() => () => request.current?.abort(), []);
  async function download() {
    if (request.current) return;
    const controller = new AbortController();
    request.current = controller;
    setExportState('loading');
    try {
      const confirmed = await readExact(controller.signal);
      if (controller.signal.aborted) return;
      if (!confirmed?.receipt) {
        setExportState('unavailable');
        return;
      }
      downloadSavedDocument({
        blob: new Blob([JSON.stringify(confirmed, null, 2)], { type: 'application/json' }),
        filename: `cma-usage-receipt-${receipt.from_ms}-r${receipt.revision}.json`,
      });
      setExportState('idle');
    } catch {
      if (!controller.signal.aborted) setExportState('unavailable');
    } finally {
      request.current = null;
    }
  }

  return (
    <>
      <p>Shared Sandbox usage</p>
      <p>
        {time(receipt.from_ms)} to {time(receipt.to_ms)} (end exclusive)
      </p>
      <p>Evidence cutoff {time(receipt.source_cutoff_ms)}</p>
      <p>
        Revision {receipt.revision}
        {receipt.correction_of && ' · Corrected'}
      </p>
      <p>Provider settlement status unavailable</p>
      {receipt.correction_of && (
        <Button size="sm" onClick={onPrevious}>
          View previous revision
        </Button>
      )}
      <Button size="sm" disabled={exportState === 'loading'} onClick={() => void download()}>
        {exportState === 'loading' ? 'Preparing usage receipt…' : 'Download usage receipt JSON'}
      </Button>
      {exportState === 'unavailable' && (
        <p role="alert">This receipt could not be downloaded. Retry or reopen the period.</p>
      )}
      {receipt.metrics.map((metric) => (
        <details key={metric.metric_code}>
          <summary>
            {metricLabels[metric.metric_code] ?? metric.metric_code} ({unitLabels[metric.unit]})
          </summary>
          <p>
            Measured {metric.coverage.measured_ms} ms · Estimated {metric.coverage.estimated_ms} ms
            · Pending {metric.coverage.pending_ms} ms · Expected {metric.coverage.expected_ms} ms
          </p>
          <p>
            {metric.complete_quantity
              ? `Complete quantity ${quantity(metric.complete_quantity)}`
              : `Known subtotal ${quantity(metric.known_subtotal)} · Complete quantity unavailable`}
          </p>
          <ul>
            {metric.intervals.map((row) => (
              <li key={row.from_ms}>
                <p>
                  {time(row.from_ms)} to {time(row.to_ms)}
                </p>
                <p>
                  {statusLabel[row.measurement_status]}{' '}
                  {row.measurement_status === 'measured' || row.measurement_status === 'estimated'
                    ? quantity(row.measured_quantity ?? row.estimated_quantity)
                    : '· Quantity unavailable'}
                  {row.allocation_cap && ` · Allocation cap ${quantity(row.allocation_cap)}`}
                </p>
                {row.derivation && <p>{derivationLabel[row.derivation]}</p>}
                {row.reason && <p>{reasonLabel[row.reason]}</p>}
              </li>
            ))}
          </ul>
        </details>
      ))}
    </>
  );
}
