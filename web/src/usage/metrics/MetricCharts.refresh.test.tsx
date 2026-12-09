import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { renderWithQueryClient as render } from '../../test/query';
import { report as parseReport } from '../../api-client/usage-metrics/schema';
import { MetricCharts } from './MetricCharts';
import { metricsClient, reportFixture, seriesFixture } from './testFixtures';

it('retains an initial bundled chart when a replacement report uses member reads', async () => {
  const api = metricsClient();
  const report = parseReport(reportFixture());
  const series = seriesFixture('disk');
  const line = series.lines[0]!;
  const first = {
    ...series,
    lines: [
      {
        ...line,
        points: Array.from({ length: 105 }, (_, index) => ({
          ...line.points[0]!,
          from: index * 60,
          to: (index + 1) * 60,
        })),
      },
    ],
  };
  const refreshed = { ...first, report_id: 'replacement-report', source: 'Refreshed measurements' };
  let finish!: (value: typeof refreshed) => void;
  api.series.mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  const props = {
    api,
    report,
    group: 'total' as const,
    metric: 'disk' as const,
    active: true,
    onFailure: vi.fn(),
  };
  const { rerender } = render(<MetricCharts {...props} initialCharts={[first]} />);
  fireEvent.click(screen.getByText('View Home PVC disk chart data'));
  const next = await screen.findByRole('button', { name: 'Next chart data' });
  fireEvent.click(next);
  next.focus();
  const table = screen.getByRole('table', { name: 'Home PVC disk chart data' });
  expect(api.series).not.toHaveBeenCalled();

  const replacement = parseReport({
    ...report,
    report_id: refreshed.report_id,
    as_of: Number(report.as_of) + 60,
    query: {
      filters: Object.fromEntries(Object.entries(report.query.filters).reverse()),
      step_seconds: report.query.step_seconds,
      to: report.query.to,
      from: report.query.from,
    },
  });
  expect(JSON.stringify(replacement.query)).toBe(JSON.stringify(report.query));
  rerender(<MetricCharts {...props} report={replacement} />);
  await waitFor(() => expect(api.series).toHaveBeenCalledTimes(1));
  expect(screen.getByRole('table', { name: 'Home PVC disk chart data' })).toBe(table);
  expect(screen.getByText('Chart data page 2')).toBeVisible();
  expect(next).toHaveFocus();
  await act(async () => finish(refreshed));
  expect(screen.getByText(/Source: Refreshed measurements/)).toBeVisible();
  expect(screen.getByRole('table', { name: 'Home PVC disk chart data' })).toBe(table);
  expect(screen.getByText('Chart data page 2')).toBeVisible();
  expect(next).toHaveFocus();

  rerender(
    <MetricCharts
      {...props}
      report={{ ...report, report_id: 'another-report' }}
      initialCharts={[{ ...refreshed, report_id: 'another-report' }]}
    />,
  );
  expect(screen.getByRole('table', { name: 'Home PVC disk chart data' })).toBe(table);
  expect(screen.getByText('Chart data page 2')).toBeVisible();
  expect(next).toHaveFocus();
});

it.each(['range', 'filter', 'owner', 'group', 'metric'] as const)(
  'clears chart data and pagination when the %s changes',
  async (change) => {
    const api = metricsClient();
    const report = reportFixture();
    const props = {
      api,
      report,
      group: 'total' as const,
      metric: 'disk' as const,
      active: true,
      onFailure: vi.fn(),
    };
    const { rerender } = render(<MetricCharts {...props} />);
    fireEvent.click(await screen.findByText('View Home PVC disk chart data'));
    const table = await screen.findByRole('table', { name: 'Home PVC disk chart data' });
    let finish!: () => void;
    api.series.mockImplementation(
      (id, { metric }) =>
        new Promise((resolve) => {
          finish = () => resolve(seriesFixture(metric, id));
        }),
    );
    const nextReport = {
      ...report,
      report_id: 'different-report',
      query: {
        ...report.query,
        from: change === 'range' ? Number(report.query.from) - 3600 : report.query.from,
        filters: { ...report.query.filters, search: change === 'filter' ? 'different' : '' },
      },
      scope: {
        ...report.scope,
        principal: change === 'owner' ? 'different-owner' : report.scope.principal,
      },
    };
    rerender(
      <MetricCharts
        {...props}
        report={nextReport}
        group={change === 'group' ? 'sandbox' : 'total'}
        metric={change === 'metric' ? 'cpu' : 'disk'}
      />,
    );
    await waitFor(() => expect(api.series).toHaveBeenCalledTimes(2));
    expect(table).not.toBeInTheDocument();
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
    await act(async () => finish());
    const region = screen.getByRole('region', { name: 'Measured resource charts' });
    expect(within(region).queryByRole('table')).not.toBeInTheDocument();
    fireEvent.click(within(region).getByText(/View .* chart data/));
    expect(await screen.findByText('Chart data page 1')).toBeVisible();
  },
);
