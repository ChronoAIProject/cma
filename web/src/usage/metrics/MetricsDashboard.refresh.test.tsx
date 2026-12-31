import { act, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  ApiError,
  type UsageMetricPage,
  type UsageMetricReport,
  type UsageMetricSeries,
} from '@cma/client';
import { renderWithQueryClient as render } from '../../test/query';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection, type Metric } from '../../data/usage/model';
import { metricRow, metricsClient, reportFixture, seriesFixture } from './testFixtures';
import { QueryIdentity } from '../../data/queryIdentity';
import { formatUsageDateTime } from './UsageOverviewHeader';

const selection = {
  ...defaultSelection,
  range: 'custom' as const,
  from: '2026-11-25T00:00:00+08:00',
  to: '2026-12-01T00:00:00+08:00',
};
const from = Date.parse(selection.from) / 1000;
const to = Date.parse(selection.to) / 1000;

function chart(metric: Metric, reportId: string, lineId = 'total'): UsageMetricSeries {
  const series = seriesFixture(metric, reportId);
  const line = series.lines[0]!;
  return {
    ...series,
    lines: [
      {
        ...line,
        id: lineId,
        points: Array.from({ length: 144 }, (_, index) => ({
          ...line.points[0]!,
          from: from + index * 3600,
          to: from + (index + 1) * 3600,
          mean: reportId === 'refreshed-report' ? 2 * 2 ** 30 : 2 ** 30,
        })),
      },
    ],
  };
}

afterEach(() => vi.useRealTimers());

it.each(['dashboard', 'Sandbox detail'] as const)(
  'keeps the fixed historical Home PVC disk page and focus during the 60s %s refresh (#5323)',
  async (surface) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-12-04T00:00:00Z'));
    const api = metricsClient();
    const first: UsageMetricReport = {
      ...reportFixture(),
      query: { ...reportFixture().query, from, to, step_seconds: 3600 },
      effective_range: { from, to },
      as_of: Date.now() / 1000,
    };
    const refreshed = { ...first, report_id: 'refreshed-report', as_of: Number(first.as_of) + 60 };
    let finishReport!: (report: UsageMetricReport) => void;
    api.create.mockResolvedValueOnce(first).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishReport = resolve;
        }),
    );
    const finishCharts: (() => void)[] = [];
    api.series.mockImplementation(
      (id: string, { metric, series_id }: { metric: Metric; series_id?: string }) =>
        id === first.report_id
          ? Promise.resolve(chart(metric, id, series_id))
          : new Promise((resolve) =>
              finishCharts.push(() => resolve(chart(metric, id, series_id))),
            ),
    );
    const mounted = render(
      <MetricsDashboard
        api={api}
        history={{ events: vi.fn() }}
        admin={false}
        selection={selection}
        onSelection={vi.fn()}
        measured
      />,
    );
    await act(async () => {});
    if (surface === 'dashboard')
      fireEvent.click(screen.getByRole('tab', { name: 'Resource usage' }));
    fireEvent.click(
      screen.getByRole('button', {
        name: surface === 'dashboard' ? 'Home PVC disk' : 'Research Sandbox',
      }),
    );
    await act(async () => {});
    const region = within(
      screen.getByRole('region', {
        name: surface === 'dashboard' ? 'Measured resource charts' : 'Sandbox usage details',
      }),
    );
    fireEvent.click(region.getByText('View Home PVC disk chart data'));
    await act(async () => vi.advanceTimersByTimeAsync(1));
    const table = region.getByRole('table', { name: 'Home PVC disk chart data' });
    const details = table.closest('details')!;
    const next = region.getByRole('button', { name: 'Next chart data' });
    fireEvent.click(next);
    next.focus();
    expect(region.getByText('Chart data page 2')).toBeVisible();

    await act(async () => vi.advanceTimersByTimeAsync(60_000));
    expect(api.create).toHaveBeenCalledTimes(2);
    expect(api.create.mock.calls[1]![0]).toEqual(api.create.mock.calls[0]![0]);
    expect(api.create.mock.calls[1]![0]).toMatchObject({ from, to });
    expect(next).toHaveFocus();
    await act(async () => finishReport(refreshed));
    expect(screen.getByText(`As of ${formatUsageDateTime(refreshed.as_of)} SGT`)).toBeVisible();
    expect(finishCharts.length).toBeGreaterThan(0);

    const expectRetained = () => {
      expect(region.getByRole('table', { name: 'Home PVC disk chart data' })).toBe(table);
      expect(details).toHaveAttribute('open');
      expect(region.getByText('Chart data page 2')).toBeVisible();
      expect(region.getByRole('button', { name: 'Previous chart data' })).toBeEnabled();
      expect(next).toHaveFocus();
      expect(region.queryByText('Loading measured charts…')).not.toBeInTheDocument();
    };
    expectRetained();
    await act(async () => finishCharts.forEach((finish) => finish()));
    await act(async () => vi.advanceTimersByTimeAsync(1));
    expectRetained();
    expect(within(table).getAllByRole('cell', { name: '2 GiB' })).toHaveLength(50);
    mounted.unmount();
  },
);

it.each(['selection', 'session'] as const)(
  'discards the rendered inventory when %s changes during replacement',
  async (boundary) => {
    vi.useFakeTimers();
    const api = metricsClient();
    const first = reportFixture();
    const refreshed = { ...first, report_id: 'replacement' };
    const bundled = {
      report_id: first.report_id,
      as_of: first.as_of,
      items: [{ ...metricRow, name: 'Bundled Sandbox' }],
      next: null,
      total_count: 1,
    };
    const initialResponse = {
      view: {
        report: first,
        generated_at: first.as_of,
        stale: false,
        refresh: { state: 'idle' as const, report_id: null, retry_after_seconds: 0 },
      },
      initial: {
        projection: { first_page: { sort: selection.sort, order: selection.order, limit: 50 } },
        rows: bundled,
        charts: [],
      },
    };
    const source = Object.assign(api, {
      createInitial: vi.fn(),
      initialReport: vi.fn(),
      latestInitial: vi
        .fn()
        .mockResolvedValueOnce(initialResponse)
        .mockRejectedValue(new ApiError(501, 'Initial view unavailable', 'report_view_disabled')),
    });
    api.create.mockResolvedValue(refreshed);
    let finish!: (result: UsageMetricPage) => void;
    api.sandboxes
      .mockImplementationOnce(
        () =>
          new Promise<UsageMetricPage>((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValue({ ...bundled, items: [], report_id: refreshed.report_id });
    const controller = new AbortController();
    const dashboard = (nextSelection = selection) => (
      <QueryIdentity
        value={{
          epoch: 1,
          ready: true,
          canRead: () => !controller.signal.aborted,
          sessionSignal: controller.signal,
        }}
      >
        <MetricsDashboard
          api={source}
          history={{ events: vi.fn() }}
          admin={false}
          selection={nextSelection}
          onSelection={vi.fn()}
        />
      </QueryIdentity>
    );
    const view = render(dashboard());
    await act(async () => vi.advanceTimersByTimeAsync(10));
    const prior = screen.getByRole('button', { name: 'Bundled Sandbox' });
    expect(api.sandboxes).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Refresh usage' }));
    await act(async () => vi.advanceTimersByTimeAsync(10));
    expect(finish).toBeTypeOf('function');
    expect(prior).toBeInTheDocument();
    expect(prior).toHaveAttribute('aria-disabled', 'true');
    if (boundary === 'selection') view.rerender(dashboard({ ...selection, search: 'new scope' }));
    else await act(async () => controller.abort());
    expect(prior).not.toBeInTheDocument();
    await act(async () => finish({ ...bundled, report_id: refreshed.report_id }));
    expect(prior).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Bundled Sandbox' })).not.toBeInTheDocument();
  },
);
