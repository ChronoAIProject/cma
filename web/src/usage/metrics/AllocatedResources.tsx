import type { UsageMetricRow } from '@cma/client';
import { AllocationHistory } from './AllocationHistory';
import { displayQuantity, metricValue } from '../../data/usage/model';

/** Period totals lead; current capacity is a separate, explicitly labelled snapshot. */
export function AllocatedResources({
  compact = false,
  capacity,
  period,
}: {
  readonly compact?: boolean;
  readonly capacity: UsageMetricRow['allocation'];
  readonly period: UsageMetricRow['allocated_period'];
}) {
  return (
    <section className="usage-allocation-period" aria-label="Allocated resource-hours">
      {!compact && (
        <div>
          <h3>Allocated resource-hours</h3>
          <p className="usage-section-description">
            Capacity reserved over the report period. Resource-hours describe allocation; billing is
            separate.
          </p>
        </div>
      )}
      <div className="usage-metric-cards" role="region" aria-label="Allocated capacity now">
        {(
          [
            ['CPU', 'cpu', 'core-hours', period.cpu_core_hours, capacity.cpu_cores],
            ['Memory', 'memory', 'GiB-hours', period.memory_gib_hours, capacity.memory_bytes],
            ['Disk', 'disk', 'GiB-hours', period.disk_gib_hours, capacity.disk_bytes],
          ] as const
        ).map(([label, metric, unit, total, current]) => (
          <dl className="usage-metric-card usage-resource-card" key={metric}>
            <dt>
              {label} <span>({unit})</span>
            </dt>
            <dd>{displayQuantity(total)}</dd>
            <div className="usage-resource-now">
              <dt>Allocated now</dt>
              <dd>
                <span>{metricValue(current, metric)}</span>
              </dd>
            </div>
          </dl>
        ))}
      </div>
      <AllocationHistory value={period} scope="sandboxes" overlay={compact} />
    </section>
  );
}
