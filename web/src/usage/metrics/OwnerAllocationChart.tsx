import './OwnerAllocationChart.css';
import { UsageChart } from './UsageChart';
import { useEffect, useId, useRef, useState } from 'react';
import { Picker } from '../../ui/Picker';
import { Button } from '../../ui/Button';
import { OwnerAllocationTable } from './OwnerAllocationTable';
import { OwnerAllocationName, ownerAllocationText } from './OwnerAllocationName';
import { MetricsNotice } from './MetricsNotice';
import { displayQuantity, type Metric } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { sandboxCount } from './sandboxCount';
import { invalidatesUsageReport, type MetricsFailure } from '../../data/usage/failure';
import { useOwnerAllocations } from '../../data/usage/reads';
import { allocationCoverage } from './allocationCoverage';
import { AllocationCoverageNote } from './AllocationCoverageStatus';

const ROW = 48;
const HEIGHT = ROW * 8;
const BUFFER = 2;
type Count = '5' | '10' | '50' | 'all';
const choices = ['5', '10', '50', 'all'].map((value) => ({
  value: value as Count,
  label: value === 'all' ? 'All' : `Top ${value}`,
}));

export function OwnerAllocationChart({
  api,
  reportId,
  metric,
  active,
  onFailure,
}: {
  readonly api: MetricsClient;
  readonly reportId: string;
  readonly metric: Metric;
  readonly active: boolean;
  readonly onFailure: (failure: MetricsFailure) => void;
}) {
  const data = useOwnerAllocations(api, reportId, metric, active);
  const [count, setCount] = useState<Count>('10');
  const [position, setPosition] = useState({ metric, offset: 0 });
  const offset = position.metric === metric ? position.offset : 0;
  const scroll = useRef<HTMLDivElement>(null);
  const description = useId();
  useEffect(() => {
    if (scroll.current) scroll.current.scrollTop = 0;
  }, [metric]);
  const size = Math.min(data.items.length, count === 'all' ? Infinity : Number(count));
  const start = Math.max(0, Math.min(Math.floor(offset / ROW) - BUFFER, Math.max(0, size - 1)));
  const end = Math.min(size, start + HEIGHT / ROW + BUFFER * 2);
  const rows = data.items.slice(start, end).map((row, index) => ({
    ...row,
    position: start + index + 1,
    value: Number(row.allocated_hours),
  }));
  const max = Math.max(1, Number(data.items[0]?.allocated_hours ?? 0));
  const ticks = [0, max / 4, max / 2, (max * 3) / 4, max];
  const unit = metric === 'cpu' ? 'core-hours' : 'GiB-hours';
  const coverage = { complete: data.items.slice(0, size).every((item) => item.complete) };
  useEffect(() => {
    if (data.error && invalidatesUsageReport(data.error)) onFailure(data.error);
  }, [data.error, onFailure]);
  const reset = () => {
    if (scroll.current) scroll.current.scrollTop = 0;
    setPosition({ metric, offset: 0 });
  };
  return (
    <div className="usage-owner-allocation">
      <div className="usage-metric-actions">
        <Picker
          label="Owners shown"
          value={count}
          options={choices}
          onChange={(value) => {
            setCount(value);
            reset();
          }}
        />
        <p id={description} aria-live="polite">
          {data.total === undefined
            ? data.error
              ? 'Owner allocations are unavailable.'
              : 'Loading owner allocations…'
            : data.total === 0
              ? 'No owners match this selection.'
              : count === 'all'
                ? `${data.items.length.toLocaleString()} of ${data.total.toLocaleString()} owners loaded.${data.next ? ' Scroll or load more to see the rest.' : ' All owners loaded.'}`
                : `${size} of ${data.total.toLocaleString()} owners · largest allocation first`}
        </p>
      </div>
      <MetricsNotice failure={data.error} onRetry={data.retry} />
      {size > 0 && (
        <div className="usage-owner-allocation__frame">
          <div
            className="usage-owner-allocation__scroll"
            ref={scroll}
            tabIndex={0}
            role="region"
            aria-label="Scrollable owner allocations"
            aria-describedby={description}
            style={{ height: Math.min(HEIGHT, size * ROW) }}
            onScroll={(event) => {
              const view = event.currentTarget;
              setPosition({ metric, offset: view.scrollTop });
              if (
                count === 'all' &&
                data.next &&
                !data.error &&
                view.scrollTop + view.clientHeight >= view.scrollHeight - ROW * 2
              )
                data.loadMore();
            }}
          >
            <div style={{ height: size * ROW, position: 'relative' }}>
              <div
                className="usage-owner-allocation__window"
                style={{ top: start * ROW, height: rows.length * ROW }}
              >
                <UsageChart className="usage-owner-allocation__bars">
                  {({ Bar, BarChart, CartesianGrid, Tooltip, XAxis, YAxis }) => (
                    <BarChart
                      data={rows}
                      layout="vertical"
                      margin={{ left: 136, right: 24, top: 0, bottom: 0 }}
                      accessibilityLayer={false}
                    >
                      <CartesianGrid
                        horizontal={false}
                        stroke="var(--dsw-alias-border-l2)"
                        strokeDasharray="3 3"
                      />
                      <XAxis type="number" domain={[0, max]} ticks={ticks} hide />
                      <YAxis type="category" dataKey="position" hide />
                      <Tooltip
                        labelFormatter={(position) => {
                          const row = rows.find((row) => row.position === Number(position));
                          return row ? ownerAllocationText(row) : 'Owner';
                        }}
                        formatter={(value) => [displayQuantity(Number(value)), unit]}
                        cursor={{ fill: 'var(--dsw-alias-interactive-bg-hover)' }}
                        contentStyle={{
                          background: 'var(--dsw-alias-bg-layer-2)',
                          color: 'var(--dsw-alias-label-primary)',
                          borderColor: 'var(--dsw-alias-border-l2)',
                          borderRadius: 8,
                        }}
                      />
                      <Bar
                        dataKey="value"
                        fill="var(--dsw-alias-brand-primary)"
                        barSize={16}
                        radius={[0, 4, 4, 0]}
                        isAnimationActive={false}
                      />
                    </BarChart>
                  )}
                </UsageChart>
                <ol
                  className="usage-owner-allocation__labels"
                  aria-label="Owner allocation values"
                  start={start + 1}
                >
                  {rows.map((row) => (
                    <li
                      key={row.subject}
                      aria-posinset={row.position}
                      aria-setsize={count === 'all' ? data.total : size}
                      style={{ height: ROW }}
                    >
                      <OwnerAllocationName label={row.label} disambiguator={row.disambiguator} />
                      <span className="usage-owner-allocation__sr">
                        {displayQuantity(row.allocated_hours)} {unit};{' '}
                        {sandboxCount(row.sandbox_count)};{' '}
                        {allocationCoverage(row, 'sandboxes').label}
                      </span>
                    </li>
                  ))}
                </ol>
              </div>
            </div>
          </div>
          <UsageChart className="usage-owner-allocation__axis">
            {({ Bar, BarChart, XAxis, YAxis }) => (
              <BarChart
                data={[{ value: max }]}
                layout="vertical"
                margin={{ left: 136, right: 24, top: 0, bottom: 0 }}
                accessibilityLayer={false}
              >
                <XAxis
                  type="number"
                  domain={[0, max]}
                  ticks={ticks}
                  tick={{ fill: 'var(--dsw-alias-label-secondary)', fontSize: 12 }}
                  tickLine={false}
                  axisLine={false}
                  tickFormatter={(value: number) =>
                    Intl.NumberFormat('en-SG', { notation: 'compact' }).format(value)
                  }
                />
                <YAxis type="category" hide />
                <Bar dataKey="value" fill="transparent" isAnimationActive={false} />
              </BarChart>
            )}
          </UsageChart>
        </div>
      )}
      {count === 'all' && data.next && (
        <div className="usage-metric-actions">
          <Button
            variant="outline"
            size="sm"
            disabled={data.pending || !!data.error || !active}
            onClick={data.loadMore}
          >
            {data.pending ? 'Loading more owners…' : 'Load more owners'}
          </Button>
        </div>
      )}
      {size > 0 && (
        <OwnerAllocationTable
          key={`${metric}:${count}`}
          items={data.items}
          size={size}
          unit={unit}
        />
      )}
      {size > 0 && <AllocationCoverageNote scope="Selected owners" value={coverage} />}
    </div>
  );
}
