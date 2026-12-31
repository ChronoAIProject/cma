import { useState, type ReactNode } from 'react';
import type { UsageMetricRow } from '@cma/client';
import { Badge } from '../../ui/Badge';
import { Button } from '../../ui/Button';
import { TableCell } from '../../ui/Table';
import { UsageIdentity } from './UsageIdentity';
import { AllocationCoverageStatus } from './AllocationCoverageStatus';
import { usageRowStatusPresentation } from './lifecyclePresentation';
import { displayQuantity, metricTime, metricValue, type Metric } from '../../data/usage/model';
import { sandboxRowBaseName, sandboxRowIdentity } from './sandboxRowIdentity';

export function UsageInventoryRow({
  row,
  identity,
  disambiguated = false,
  admin,
  measured,
  reportStale = false,
  detailDisabled = false,
  onDetail,
  actions,
}: {
  readonly row: UsageMetricRow;
  readonly identity?: string;
  readonly disambiguated?: boolean;
  readonly admin: boolean;
  readonly measured: boolean;
  readonly reportStale?: boolean;
  readonly detailDisabled?: boolean;
  readonly onDetail: (row: UsageMetricRow, trigger?: HTMLElement | null) => void;
  readonly actions?: (row: UsageMetricRow, identity?: string, disabled?: boolean) => ReactNode;
}) {
  const [metadataOpen, setMetadataOpen] = useState(false);
  const statusPresentation = usageRowStatusPresentation(row, { reportStale });
  const displayName = sandboxRowBaseName(row.name);
  const rowIdentity = identity ?? sandboxRowIdentity(row);
  const detailsLabel = `Details · ${displayQuantity(row.agent_count)} ${row.agent_count === 1 ? 'Agent' : 'Agents'}`;
  return (
    <tr>
      <TableCell>
        <div className="usage-inventory-name">
          <Button
            variant="ghost"
            size="sm"
            placement="usage-inventory-name__button"
            title={displayName}
            aria-label={disambiguated || !row.name.trim() ? rowIdentity : undefined}
            data-usage-sandbox-trigger={row.sandbox_id}
            aria-disabled={detailDisabled || undefined}
            tabIndex={detailDisabled ? -1 : undefined}
            onClick={detailDisabled ? undefined : (event) => onDetail(row, event.currentTarget)}
          >
            {displayName}
          </Button>
          <Badge tone={statusPresentation.tone} wrap>
            {statusPresentation.label}
          </Badge>
        </div>
        <div className="usage-inventory-id">
          <span className="usage-metric-id">Sandbox ID</span>
          <UsageIdentity label="Sandbox ID" value={row.sandbox_id} context={rowIdentity} />
        </div>
        <div className="usage-inventory-secondary">
          {admin && (
            <span className="usage-metric-id" title={row.owner.subject}>
              {row.owner.display_name || 'Owner name unavailable'}
            </span>
          )}
          <details
            className="usage-inventory-meta"
            onToggle={(event) => setMetadataOpen(event.currentTarget.open)}
          >
            <summary aria-label={`${detailsLabel} for ${rowIdentity}`}>{detailsLabel}</summary>
            {metadataOpen && (
              <>
                {admin && (
                  <UsageIdentity label="Owner ID" value={row.owner.subject} context={rowIdentity} />
                )}
                <span className="usage-metric-id">Runtime image</span>
                {row.runtime_version ? (
                  <UsageIdentity
                    label="runtime image"
                    value={row.runtime_version}
                    context={rowIdentity}
                  />
                ) : (
                  <span>Not bound</span>
                )}
                <span className="usage-metric-id">
                  Last activity: {metricTime(row.last_activity_at)}
                </span>
              </>
            )}
          </details>
        </div>
        <AllocationCoverageStatus
          value={row.allocated_period}
          scope="sandbox"
          context={rowIdentity}
        />
        {actions && (
          <div className="usage-metric-actions">{actions(row, rowIdentity, reportStale)}</div>
        )}
      </TableCell>
      {(['cpu', 'memory', 'disk'] as const).map((metric) => (
        <TableCell key={metric} align="end">
          <span className="usage-inventory-mobile-label">
            {metric === 'cpu' ? 'CPU' : metric === 'memory' ? 'Memory' : 'Disk'}
          </span>
          <strong className="usage-inventory-quantity">
            {displayQuantity(
              row.allocated_period[
                metric === 'cpu'
                  ? 'cpu_core_hours'
                  : metric === 'memory'
                    ? 'memory_gib_hours'
                    : 'disk_gib_hours'
              ],
            )}
          </strong>
          <span className="usage-inventory-mobile-unit">
            {metric === 'cpu' ? 'core-hours' : 'GiB-hours'}
          </span>
          <span className="usage-metric-id">
            {metricValue(
              row.allocation[
                metric === 'cpu' ? 'cpu_cores' : metric === 'memory' ? 'memory_bytes' : 'disk_bytes'
              ],
              metric,
            )}{' '}
            now
          </span>
          {measured && <CompactReading row={row} metric={metric} />}
        </TableCell>
      ))}
    </tr>
  );
}

function CompactReading({
  row,
  metric,
}: {
  readonly row: UsageMetricRow;
  readonly metric: Metric;
}) {
  const reading = row.measured[metric];
  const value =
    metric === 'cpu'
      ? row.measured.cpu.mean_cores
      : metric === 'memory'
        ? row.measured.memory.mean_bytes
        : row.measured.disk.latest_bytes;
  return (
    <div className="usage-inventory-measured">
      <span>Measured: {metricValue(value, metric)}</span>
      <span className="usage-metric-id">
        {reading.state.replaceAll('_', ' ')} · coverage{' '}
        {reading.coverage_ratio == null
          ? 'unavailable'
          : `${displayQuantity(Number(reading.coverage_ratio) * 100)}%`}
      </span>
      <span className="usage-metric-id">Observed {metricTime(reading.observed_at)}</span>
      {value === null && reading.last_observed !== null && (
        <span className="usage-metric-id">
          Last observed {metricValue(reading.last_observed, metric)}
        </span>
      )}
    </div>
  );
}
