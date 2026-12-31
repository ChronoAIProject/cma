import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection } from '../../data/usage/model';
import { asOf, metricRow, metricsClient, reportFixture } from './testFixtures';

afterEach(() => vi.useRealTimers());

// Recharts geometry is checked in the local browser fixture; these tests prove API orchestration.
vi.mock('./MetricChart', () => ({
  MetricChart: ({ series }: { series?: { metric: string; report_id: string } }) =>
    series ? (
      <section aria-label={`${series.metric} chart`} data-report={series.report_id} />
    ) : null,
}));
function renderDashboard(api = metricsClient(true), admin = true) {
  const onSelection = vi.fn();
  const history = { events: vi.fn().mockResolvedValue({ items: [], next: null }) };
  const view = render(
    <MetricsDashboard
      api={api}
      measured
      history={history}
      admin={admin}
      selection={defaultSelection}
      onSelection={onSelection}
    />,
  );
  return { ...view, api, onSelection, history };
}

for (const admin of [false, true]) {
  it.each([
    [0, '0 Sandboxes'],
    [1, '1 Sandbox'],
    ['1', '1 Sandbox'],
    [2, '2 Sandboxes'],
    [51, '51 Sandboxes'],
    ['9007199254740993', '9,007,199,254,740,993 Sandboxes'],
  ] as const)(
    `uses the exact count %s in overview and pagination (admin=${admin})`,
    async (count, label) => {
      const api = metricsClient(admin);
      const report = reportFixture(admin);
      api.create.mockResolvedValue({
        ...report,
        summary: { ...report.summary!, sandbox_count: count, running_count: 0 },
      });
      api.sandboxes.mockResolvedValue({
        report_id: report.report_id,
        as_of: asOf,
        items: count === 0 ? [] : [metricRow],
        next: null,
        total_count: count,
      });
      renderDashboard(api, admin);
      if (admin) expect(await screen.findByText(`${label} · 0 running`)).toBeVisible();
      else {
        await screen.findByRole('tab', { name: 'Sandboxes' });
        const summary = screen.getByLabelText('Current allocation for this selection');
        expect(within(summary).getByText('Total').nextElementSibling?.textContent).toBe(
          label.split(' ')[0],
        );
        expect(within(summary).getByText('Running').nextElementSibling?.textContent).toBe('0');
      }
      expect(await screen.findByText(`${label} · 50 per page · page 1`)).toBeVisible();
      expect(screen.getByRole(admin ? 'heading' : 'tab', { name: 'Sandboxes' })).toBeVisible();
      if (!admin) fireEvent.click(screen.getByRole('tab', { name: 'Resource usage' }));
      if (count === 0 && !admin)
        expect(
          screen.queryByRole('region', { name: 'Allocation comparison chart' }),
        ).not.toBeInTheDocument();
      else
        expect(screen.getByText(`${count === 0 ? 0 : 1} of ${label} on this page.`)).toBeVisible();
      expect(api.create).toHaveBeenCalledTimes(1);
      expect(api.sandboxes).toHaveBeenCalledExactlyOnceWith(
        report.report_id,
        expect.objectContaining({ limit: 50, cursor: undefined }),
      );
    },
  );
}

it('uses one report for whole-cohort cards, charts, globally sorted 50-row pages and drilldown', async () => {
  const actor = userEvent.setup();
  const { api } = renderDashboard();
  await screen.findByRole('button', { name: 'Research Sandbox' });
  expect(api.create).toHaveBeenCalledTimes(1);
  expect(api.sandboxes).toHaveBeenCalledTimes(1);
  expect(api.sandboxes).toHaveBeenCalledWith(
    'report-one',
    expect.objectContaining({ limit: 50, sort: 'last_activity_at', order: 'desc' }),
  );
  expect(api.series).toHaveBeenCalledTimes(3);
  for (const [id] of api.series.mock.calls) expect(id).toBe('report-one');
  expect(screen.getByText(/25,001 Sandboxes · 18,000 running/)).toBeInTheDocument();
  expect(api.sandbox).not.toHaveBeenCalled();
  api.sandboxes.mockResolvedValueOnce({
    report_id: 'report-one',
    as_of: asOf,
    items: [{ ...metricRow, sandbox_id: 'sbx-2', name: 'Second page' }],
    next: null,
    total_count: 25001,
  });
  await actor.click(screen.getByRole('button', { name: 'Next usage page' }));
  await screen.findByRole('button', { name: 'Second page' });
  expect(api.sandboxes).toHaveBeenCalledTimes(2);
  expect(api.sandboxes).toHaveBeenLastCalledWith(
    'report-one',
    expect.objectContaining({ cursor: 'page-two', limit: 50 }),
  );
  expect(api.create).toHaveBeenCalledTimes(1);
});
it('keeps unmounted disk unknown and exposes last-observed data separately from allocation', async () => {
  renderDashboard();
  await screen.findByRole('button', { name: 'Research Sandbox' });
  const card = screen.getByRole('region', { name: 'Home PVC disk' });
  expect(within(card).getByText(/Unavailable/)).toBeInTheDocument();
  expect(within(card).getByText(/Last observed: 4 GiB/)).toBeInTheDocument();
  expect(screen.getAllByText(/Missing intervals confirmed/).length).toBeGreaterThan(0);
  expect(screen.queryByText(/charges|credits|price|\$/i)).not.toBeInTheDocument();
});
it('shows a distinct empty selection without pretending a source outage is empty', async () => {
  const api = metricsClient(true);
  const report = reportFixture(true);
  api.create.mockResolvedValue({
    ...report,
    summary: { ...report.summary, sandbox_count: 0, running_count: 0, measured: null },
  });
  api.sandboxes.mockResolvedValue({
    report_id: report.report_id,
    as_of: asOf,
    items: [],
    next: null,
    total_count: 0,
  });
  api.series.mockImplementation(async (id, options) => ({
    report_id: id,
    metric: options.metric,
    unit: 'cores',
    source: 'fixture',
    lines: [],
  }));
  renderDashboard(api);
  await screen.findByText('No Sandboxes match this selection.');
  expect(screen.queryByText('Usage reporting is unavailable')).not.toBeInTheDocument();
});
it.each([410, 429, 503])(
  'shows report failure %s without an empty or zero-usage claim',
  async (status) => {
    const api = metricsClient(true);
    vi.useFakeTimers();
    api.create.mockRejectedValue(
      new ApiError(status, 'Fixture failure', undefined, undefined, 1000),
    );
    renderDashboard(api);
    await act(async () => vi.advanceTimersByTimeAsync(10000));
    expect(screen.getByRole('alert')).toBeInTheDocument();
    expect(screen.queryByText('No Sandboxes match this selection.')).not.toBeInTheDocument();
    expect(api.sandboxes).not.toHaveBeenCalled();
    expect(api.series).not.toHaveBeenCalled();
  },
);
it('explains an unavailable report after a 410 and refreshes with the same selection', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(asOf * 1000);
  const selection = { ...defaultSelection, status: 'active' as const, search: 'Research' };
  const ready = reportFixture(true, 'replacement-report');
  const pending = {
    ...ready,
    report_id: 'unavailable-report',
    status: 'pending',
    report_complete: false,
    summary: null,
  };
  const projection = {
    first_page: { limit: 50, sort: selection.sort, order: selection.order },
    total_metrics: [],
  };
  const api = Object.assign(metricsClient(true), {
    createInitial: vi.fn(),
    latestInitial: vi
      .fn()
      .mockResolvedValueOnce({
        view: {
          report: pending,
          generated_at: null,
          stale: false,
          refresh: { state: 'pending', report_id: pending.report_id, retry_after_seconds: 2 },
        },
      })
      .mockResolvedValue({
        view: {
          report: ready,
          generated_at: ready.as_of,
          stale: false,
          refresh: { state: 'idle', report_id: null, retry_after_seconds: 0 },
        },
        initial: {
          projection,
          rows: {
            report_id: ready.report_id,
            as_of: asOf,
            items: [metricRow],
            next: null,
            total_count: 1,
          },
          charts: [],
        },
      }),
    initialReport: vi.fn().mockRejectedValue(new ApiError(410, 'Expired', 'report_expired')),
  });
  const onSelection = vi.fn();
  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn() }}
      admin
      selection={selection}
      onSelection={onSelection}
    />,
  );
  await act(async () => {});
  await act(async () => vi.advanceTimersByTimeAsync(2200));
  const alert = screen.getByRole('alert');
  expect(alert).toHaveTextContent('Usage report failed or expired');
  expect(alert).toHaveTextContent('Refresh to create a new report. Your selection is preserved.');
  expect(api.initialReport).toHaveBeenCalledOnce();
  expect(api.initialReport).toHaveBeenCalledWith(
    pending.report_id,
    projection,
    expect.objectContaining({ signal: expect.any(AbortSignal) }),
  );
  expect(api.sandboxes).not.toHaveBeenCalled();
  expect(screen.queryByText('No Sandboxes match this selection.')).not.toBeInTheDocument();
  await act(async () => vi.advanceTimersByTimeAsync(180000));
  expect(api.latestInitial).toHaveBeenCalledOnce();
  expect(api.initialReport).toHaveBeenCalledOnce();
  expect(api.createInitial).not.toHaveBeenCalled();
  expect(api.create).not.toHaveBeenCalled();

  const original = api.latestInitial.mock.calls[0]![0];
  fireEvent.click(within(alert).getByRole('button', { name: 'Refresh usage report' }));
  await act(async () => {});
  expect(api.latestInitial).toHaveBeenCalledTimes(2);
  expect(api.latestInitial.mock.calls[1]![0]).toEqual({
    ...original,
    selection: { ...original.selection, refresh: true },
  });
  expect(original.selection).toMatchObject({
    window: selection.range,
    filters: { statuses: ['active'], search: selection.search },
    refresh: false,
  });
  expect(api.initialReport).toHaveBeenCalledOnce();
  expect(onSelection).not.toHaveBeenCalled();
  expect(screen.queryByText('Usage report failed or expired')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Research Sandbox' })).toBeVisible();
  expect(api.create).not.toHaveBeenCalled();
});
it('does not read usage when closed', () => {
  const api = metricsClient(false);
  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn() }}
      admin={false}
      active={false}
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );
  expect(api.create).not.toHaveBeenCalled();
});
it('drops data after authorization is revoked during a page read', async () => {
  const api = metricsClient(true);
  api.sandboxes.mockRejectedValue(new ApiError(403, 'Revoked'));
  renderDashboard(api);
  await waitFor(() =>
    expect(screen.queryByText(/25,001 Sandboxes · 18,000 running/)).not.toBeInTheDocument(),
  );
  await screen.findByRole('alert');
  await waitFor(() =>
    expect(
      screen.queryByRole('table', { name: 'Sandboxes and measured usage' }),
    ).not.toBeInTheDocument(),
  );
});
