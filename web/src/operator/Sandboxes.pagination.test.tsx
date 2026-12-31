import { act, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type {
  UsageInitialView,
  UsageMetricPage,
  UsageMetricQuery,
  UsageMetricReport,
} from '@cma/client';
import {
  renderHookWithQueryClient as renderHook,
  renderWithQueryClient as render,
} from '../test/query';
import { useUsageSandboxPagination } from '../data/usage/sandboxPagination';
import { useUsageSandboxPage } from '../data/usage/members';
import { MetricTable } from '../usage/metrics/MetricTable';
import { metricRow, reportFixture } from '../usage/metrics/testFixtures';
import { formatUsageDateTime } from '../usage/metrics/UsageOverviewHeader';
import { Sandboxes } from './Sandboxes';
import { operatorClient } from './testFixtures';

vi.mock('../usage/metrics/AllocationChart', () => ({ AllocationChart: () => null }));

afterEach(() => {
  vi.useRealTimers();
  window.history.replaceState(null, '', '/');
});

const from = '2026-09-01T00:00:00.000Z';
const to = '2026-09-02T00:00:00.000Z';
const sort = 'allocated_memory_gib_hours';

function reportFor(query: UsageMetricQuery, reportId = 'report-one'): UsageMetricReport {
  const report = reportFixture(true, reportId);
  return {
    ...report,
    query: {
      from: query.from ?? report.query.from,
      to: query.to ?? report.query.to,
      step_seconds: query.step_seconds ?? report.query.step_seconds,
      filters: { ...report.query.filters, ...query.filters },
    },
  };
}

function page(reportId: string, total: number, number = 1): UsageMetricPage {
  const offset = (number - 1) * 2;
  return {
    report_id: reportId,
    as_of: reportFixture(true).as_of,
    items: Array.from({ length: Math.min(2, Math.max(0, total - offset)) }, (_, index) => ({
      ...metricRow,
      sandbox_id: `sandbox-${offset + index + 1}`,
      name: `${reportId} Sandbox ${offset + index + 1}`,
    })),
    next: offset + 2 < total ? `${reportId}:page-${number + 1}` : null,
    total_count: total,
  };
}

async function flush() {
  await act(async () => vi.advanceTimersByTimeAsync(0));
}

let inventoryRegion: HTMLElement | undefined;
function inventory() {
  if (!inventoryRegion?.isConnected) {
    inventoryRegion = screen.getByRole('region', { name: 'Usage inventory' });
  }
  return within(inventoryRegion);
}

async function nextPage(number: number) {
  fireEvent.click(screen.getByText('Next usage page', { selector: 'button' }));
  await flush();
  expect(inventory().getByText(new RegExp(`50 per page · page ${number}$`))).toBeVisible();
  expect(
    inventory().getByText(`report-one Sandbox ${(number - 1) * 2 + 1}`, { selector: 'button' }),
  ).toBeVisible();
}

async function setup(
  configure?: (api: ReturnType<typeof operatorClient>['adminUsageMetrics']) => void,
) {
  vi.useFakeTimers();
  window.history.replaceState(
    null,
    '',
    `/operations?owner=owner-1&range=custom&from=${from}&to=${to}&sort=${sort}&order=asc`,
  );
  const client = operatorClient();
  const api = client.adminUsageMetrics;
  api.options.mockResolvedValue({
    items: [
      { value: 'owner-1', label: 'Alex Chen' },
      { value: 'owner-2', label: 'Morgan Park' },
    ],
    next: null,
  });
  api.create.mockImplementation(async (query: UsageMetricQuery) => reportFor(query));
  api.sandboxes.mockImplementation(async (reportId: string, options: { cursor?: string }) => {
    const number = options.cursor ? Number(options.cursor.split(':page-')[1]) : 1;
    if (options.cursor) expect(options.cursor).toBe(`${reportId}:page-${number}`);
    return page(reportId, 6, number);
  });
  configure?.(api);
  render(<Sandboxes client={client} canControl />);
  await flush();
  expect(inventory().getByText('report-one Sandbox 1', { selector: 'button' })).toBeVisible();
  await nextPage(2);
  return api;
}

it.each([
  { total: 4, selected: 2, expected: 2 },
  { total: 2, selected: 2, expected: 1 },
  { total: 0, selected: 2, expected: 1 },
  { total: 4, selected: 3, expected: 2 },
])(
  'retains or clamps page $selected to $expected after automatic refresh with $total rows (#5736)',
  async ({ total, selected, expected }) => {
    const api = await setup();
    if (selected === 3) await nextPage(3);
    const query = api.create.mock.calls[0]![0] as UsageMetricQuery;
    const refreshed = {
      ...reportFor(query, 'report-two'),
      as_of: Number(reportFixture(true).as_of) + 120,
    };
    let finishRefresh!: (report: UsageMetricReport) => void;
    api.create.mockImplementationOnce(
      () => new Promise<UsageMetricReport>((resolve) => (finishRefresh = resolve)),
    );
    api.sandboxes.mockImplementation(async (reportId: string, options: { cursor?: string }) => {
      const number = options.cursor ? Number(options.cursor.split(':page-')[1]) : 1;
      if (options.cursor) expect(options.cursor).toBe(`${reportId}:page-${number}`);
      return page(reportId, reportId === 'report-two' ? total : 6, number);
    });

    await act(async () => vi.advanceTimersByTimeAsync(60_001));
    expect(api.create).toHaveBeenCalledTimes(2);
    expect(api.create.mock.calls[1]![0]).toEqual(query);
    expect(screen.getByText(/refreshing…/)).toBeVisible();
    expect(inventory().getByText(new RegExp(`50 per page · page ${selected}$`))).toBeVisible();
    expect(
      inventory().getByText(`report-one Sandbox ${(selected - 1) * 2 + 1}`, { selector: 'button' }),
    ).toBeVisible();

    await act(async () => finishRefresh(refreshed));
    await flush();
    expect(inventory().getByText(new RegExp(`50 per page · page ${expected}$`))).toBeVisible();
    expect(screen.getByText(`As of ${formatUsageDateTime(refreshed.as_of)} SGT`)).toBeVisible();
    expect(screen.queryByText(/refreshing…/)).not.toBeInTheDocument();
    expect(
      inventory().queryByText(/report-one Sandbox/, { selector: 'button' }),
    ).not.toBeInTheDocument();
    if (total > 0) {
      expect(
        inventory().getByText(`report-two Sandbox ${(expected - 1) * 2 + 1}`, {
          selector: 'button',
        }),
      ).toBeVisible();
    } else {
      expect(inventory().getByText('No Sandboxes match this selection.')).toBeVisible();
    }
    expect(screen.getByText('Next usage page', { selector: 'button' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    if (expected > 1) {
      expect(api.sandboxes).toHaveBeenCalledWith(
        'report-two',
        expect.objectContaining({ cursor: 'report-two:page-2', sort, order: 'asc', limit: 50 }),
      );
      fireEvent.click(screen.getByText('Previous usage page', { selector: 'button' }));
      await flush();
      expect(inventory().getByText('report-two Sandbox 1', { selector: 'button' })).toBeVisible();
    } else {
      expect(screen.getByText('Previous usage page', { selector: 'button' })).toHaveAttribute(
        'aria-disabled',
        'true',
      );
    }
  },
);

it('restores page two from the refreshed initial payload without displaying its first page (#5736)', async () => {
  function initial(reportId: string): UsageInitialView {
    const report = reportFor(
      { from: Date.parse(from) / 1000, to: Date.parse(to) / 1000, filters: { owner: 'owner-1' } },
      reportId,
    );
    return {
      view: {
        schema_version: 1,
        window: 'custom',
        requested_range: { from: report.query.from, to: report.query.to },
        report,
        generated_at: report.as_of,
        stale: false,
        refresh: { state: 'idle', report_id: null, retry_after_seconds: 0 },
      },
      initial: {
        projection: { first_page: { limit: 50, sort, order: 'asc' }, total_metrics: [] },
        rows: page(reportId, 4),
        charts: [],
      },
    };
  }
  const latestInitial = vi.fn().mockResolvedValue(initial('report-one'));
  const api = await setup((api) => {
    Object.assign(api, { latestInitial, createInitial: vi.fn(), initialReport: vi.fn() });
  });
  expect(api.create).not.toHaveBeenCalled();
  fireEvent.click(inventory().getByRole('button', { name: 'Details for report-one Sandbox 3' }));
  const popover = () =>
    within(screen.getByRole('dialog', { name: 'Sandbox details for report-one Sandbox 3' }));
  expect(
    popover().getByRole('button', { name: 'Runtime details for report-one Sandbox 3' }),
  ).not.toHaveAttribute('aria-disabled', 'true');
  let finishRefresh!: (view: UsageInitialView) => void;
  latestInitial.mockImplementationOnce(
    () => new Promise<UsageInitialView>((resolve) => (finishRefresh = resolve)),
  );
  let finishPage!: (value: UsageMetricPage) => void;
  api.sandboxes.mockImplementationOnce(
    () => new Promise<UsageMetricPage>((resolve) => (finishPage = resolve)),
  );
  await act(async () => vi.advanceTimersByTimeAsync(60_001));
  expect(latestInitial).toHaveBeenCalledTimes(2);
  expect(inventory().getByText('report-one Sandbox 3', { selector: 'button' })).toBeVisible();
  await act(async () => finishRefresh(initial('report-two')));
  await flush();
  expect(inventory().getByText(/50 per page · page 2$/)).toBeVisible();
  expect(inventory().getByText('Refreshing records')).toBeInTheDocument();
  expect(inventory().getByRole('button', { name: 'report-one Sandbox 3' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  expect(
    popover().getByRole('button', { name: 'Runtime details for report-one Sandbox 3' }),
  ).toHaveAttribute('aria-disabled', 'true');
  expect(
    inventory().queryByText('report-two Sandbox 1', { selector: 'button' }),
  ).not.toBeInTheDocument();
  expect(api.sandboxes).toHaveBeenLastCalledWith(
    'report-two',
    expect.objectContaining({ cursor: 'report-two:page-2', sort, order: 'asc' }),
  );
  await act(async () => finishPage(page('report-two', 4, 2)));
  await flush();
  expect(
    screen.queryByRole('dialog', { name: 'Sandbox details for report-one Sandbox 3' }),
  ).toBeNull();
  expect(inventory().getByText('report-two Sandbox 3', { selector: 'button' })).toBeVisible();
  expect(inventory().getByText(/50 per page · page 2$/)).toBeVisible();
  expect(screen.getByText('Next usage page', { selector: 'button' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
});

it.each(['owner', 'period', 'filter', 'sort', 'order'])(
  'resets page two when the operator changes %s (#5736)',
  async (change) => {
    const api = await setup();
    if (change === 'owner') {
      fireEvent.click(screen.getByLabelText('User: Alex Chen', { selector: 'button' }));
      await flush();
      fireEvent.click(screen.getByRole('menuitemradio', { name: 'Morgan Park' }));
    } else if (change === 'period') {
      fireEvent.change(screen.getByLabelText('Usage range to'), {
        target: { value: '2026-09-03T08:00' },
      });
      await act(async () => vi.advanceTimersByTimeAsync(349));
      expect(inventory().getByText(/50 per page · page 2$/)).toBeVisible();
      await act(async () => vi.advanceTimersByTimeAsync(1));
    } else if (change === 'filter') {
      fireEvent.click(screen.getByLabelText('Usage Sandbox status', { selector: 'button' }));
      fireEvent.click(screen.getByRole('option', { name: 'Paused' }));
    } else if (change === 'sort') {
      fireEvent.click(screen.getByLabelText('Sort usage inventory', { selector: 'button' }));
      fireEvent.click(screen.getByRole('option', { name: 'Allocated CPU' }));
    } else {
      fireEvent.click(screen.getByLabelText('Sort descending', { selector: 'button' }));
    }
    await flush();
    expect(inventory().getByText(/50 per page · page 1$/)).toBeVisible();
    expect(inventory().getByText('report-one Sandbox 1', { selector: 'button' })).toBeVisible();
    expect(api.sandboxes).toHaveBeenLastCalledWith(
      'report-one',
      expect.objectContaining({ cursor: undefined }),
    );
    expect(screen.getByText('Previous usage page', { selector: 'button' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
  },
);

it('fetches the current report when its initial page belongs to another report', async () => {
  vi.useFakeTimers();
  const api = operatorClient().adminUsageMetrics;
  const current = page('report-two', 2);
  api.sandboxes.mockResolvedValue(current);
  const { result } = renderHook(() => {
    const pagination = useUsageSandboxPagination(
      api,
      'report-two',
      { sort, order: 'asc' },
      page('report-one', 2),
    );
    const records = useUsageSandboxPage(
      api,
      'report-two',
      { sort, order: 'asc', cursor: pagination.cursor },
      !pagination.useInitialPage,
    );
    return pagination.resolvePage(records);
  });
  expect(result.current.data).toBeUndefined();
  await flush();
  expect(api.sandboxes).toHaveBeenCalledWith(
    'report-two',
    expect.objectContaining({ cursor: undefined, sort, order: 'asc' }),
  );
  expect(result.current.data).toEqual(current);
});

it('uses a fresh report initial page after reopening the same inventory', async () => {
  vi.useFakeTimers();
  const api = operatorClient().adminUsageMetrics;
  api.sandboxes.mockImplementation(async (reportId: string) => page(reportId, 2));
  const props = {
    api,
    reportId: 'report-one',
    initialPage: page('report-one', 2),
    sort,
    order: 'asc' as const,
    admin: true,
    active: true,
    measured: false,
    allocationMetric: 'cpu' as const,
    onAllocationMetricChange: vi.fn(),
    onSort: vi.fn(),
    onDetail: vi.fn(),
    onFailure: vi.fn(),
  } satisfies Parameters<typeof MetricTable>[0];
  const view = render(<MetricTable {...props} />);
  await flush();
  expect(api.sandboxes).not.toHaveBeenCalled();
  view.rerender(<MetricTable {...props} active={false} />);
  view.rerender(<MetricTable {...props} />);
  await flush();
  expect(api.sandboxes).toHaveBeenCalledTimes(1);

  const fresh = { ...props, reportId: 'report-two', initialPage: page('report-two', 2) };
  view.rerender(<MetricTable {...fresh} />);
  await flush();
  expect(inventory().getByText('report-two Sandbox 1', { selector: 'button' })).toBeVisible();
  expect(api.sandboxes).toHaveBeenCalledTimes(1);
  view.rerender(<MetricTable {...fresh} active={false} />);
  view.rerender(<MetricTable {...fresh} />);
  await flush();
  expect(api.sandboxes).toHaveBeenCalledTimes(2);
  expect(api.sandboxes).toHaveBeenLastCalledWith(
    'report-two',
    expect.objectContaining({ cursor: undefined, sort, order: 'asc' }),
  );
});
