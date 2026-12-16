import './AllocationHistory.css';
import { useEffect, useState } from 'react';
import { Button } from '../../ui/Button';
import { IconCloseOutline16 } from '../../ui/icons';
import { Popover } from '../../ui/Popover';
import styles from './AllocationHistory.module.css';
import type { UsageMetricRow } from '@cma/client';
import { Badge } from '../../ui/Badge';
import { allocationCoverage, type AllocationScope } from './allocationCoverage';
import { humanDuration } from './humanDuration';

export function AllocationHistory({
  value,
  scope,
  overlay = false,
}: {
  readonly value: UsageMetricRow['allocated_period'];
  readonly scope: AllocationScope;
  readonly overlay?: boolean;
}) {
  const history = allocationCoverage(value, scope);
  const [method, setMethod] = useState<'closed' | 'opening' | 'open'>('closed');
  useEffect(() => {
    if (method !== 'opening') return;
    // Wait for pending scroll events from revealing the trigger. The nonmodal
    // popover dismisses on ancestor scroll once it is mounted.
    const frame = requestAnimationFrame(() => setMethod('open'));
    return () => cancelAnimationFrame(frame);
  }, [method]);
  if (overlay)
    return (
      <div className={styles.bar}>
        <div className={styles.summary}>
          <Badge tone={history.coverage === 'complete' ? 'neutral' : 'warning'}>
            {history.label}
          </Badge>
          {history.coverage === 'missing' && <span>{history.missingDuration} excluded</span>}
          {history.projected && (
            <span>{humanDuration(value.projected_tail_seconds)} estimated</span>
          )}
        </div>
        <Popover
          open={method === 'open'}
          onClose={() => setMethod('closed')}
          side="top"
          align="end"
          label="How this is calculated"
          cardClassName={styles.method}
          anchor={(props) => (
            <Button
              size="sm"
              {...props}
              onClick={() => setMethod(method === 'closed' ? 'opening' : 'closed')}
            >
              How this is calculated
            </Button>
          )}
        >
          <header>
            <strong>How this is calculated</strong>
            <Button
              size="sm"
              icon={<IconCloseOutline16 />}
              aria-label="Close calculation"
              title="Close"
              onClick={() => setMethod('closed')}
            />
          </header>
          <p>
            Resource-hours equal reserved capacity multiplied by time. Two CPU cores for three hours
            count as six core-hours. A paused Sandbox still reserves its retained disk.
          </p>
          <dl>
            <div>
              <dt>Missing time</dt>
              <dd>{history.coverage === 'unverified' ? 'Unverified' : history.missingDuration}</dd>
            </div>
            <div>
              <dt>Estimated time</dt>
              <dd>{humanDuration(value.projected_tail_seconds)}</dd>
            </div>
          </dl>
          {history.coverage === 'missing' && (
            <p>Missing intervals are excluded. Actual usage during these intervals is unknown.</p>
          )}
          {history.coverage === 'unverified' && <p>{history.description}</p>}
          {history.projected && (
            <p>Estimates use the last known allocation through the end of the period.</p>
          )}
          {scope === 'sandboxes' && (
            <p>Times are summed across Sandboxes and can exceed the selected period.</p>
          )}
        </Popover>
      </div>
    );
  return (
    <details className="usage-allocation-history">
      <summary>
        <Badge tone={history.coverage === 'complete' ? 'neutral' : 'warning'}>
          {history.label}
        </Badge>
        {history.coverage === 'missing' && (
          <span>
            {history.missingDurationLabel}: {history.missingDuration}
          </span>
        )}
        {history.coverage === 'unverified' && <span>{history.description}</span>}
        {history.projection && <span>{history.projection}</span>}
        <span className="usage-history-disclosure">How this is calculated</span>
      </summary>
      <p>
        Resource-hours add up the capacity reserved for each Sandbox over time. One CPU core
        allocated for one hour is one core-hour. Retained disk continues accruing allocated time
        while a Sandbox is paused.
      </p>
      <dl className="usage-history-facts">
        <div>
          <dt>
            {scope === 'sandboxes'
              ? 'Missing intervals across Sandboxes'
              : 'Missing intervals for this Sandbox'}
          </dt>
          <dd>{history.missingDuration}</dd>
        </div>
        <div>
          <dt>Projection from last known state</dt>
          <dd>
            {humanDuration(value.projected_tail_seconds)}
            {history.projected ? ' (estimated)' : ''}
          </dd>
        </div>
      </dl>
      {history.coverage !== 'unverified' && <p>{history.description}</p>}
      {history.projected && (
        <p>
          Projection estimates allocation from the last known state to the end of the period until
          another lifecycle event is recorded. It does not establish missing intervals or verify
          coverage.
        </p>
      )}
      {scope === 'sandboxes' && (
        <p>Durations add up across Sandboxes and can exceed the report period.</p>
      )}
    </details>
  );
}
