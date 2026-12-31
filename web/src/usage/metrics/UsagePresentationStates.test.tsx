import { act, fireEvent, screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type UsageMetricRow } from '@cma/client';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection } from '../../data/usage/model';
import { asOf, metricRow, metricsClient, reportFixture } from './testFixtures';

afterEach(() => vi.useRealTimers());

it('retries an unavailable report without a zero chart, then renders its allocated comparison', async () => {
  vi.useFakeTimers();
  const api = metricsClient();
  api.create.mockRejectedValueOnce(new ApiError(503, 'Fixture unavailable'));
  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn() }}
      admin={false}
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );
  await act(async () => {});
  expect(screen.getByText('Retrying usage automatically…')).toBeInTheDocument();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.queryByRole('img')).not.toBeInTheDocument();
  await act(async () => vi.advanceTimersByTimeAsync(1200));
  fireEvent.click(screen.getByRole('tab', { name: 'Resource usage' }));
  expect(screen.getByRole('region', { name: 'Allocation comparison chart' })).toBeInTheDocument();
  expect(api.series).not.toHaveBeenCalled();
});

it('preserves key server sorts in the compact table and hides all measured sort choices', async () => {
  const actor = userEvent.setup();
  const onSelection = vi.fn();
  render(
    <MetricsDashboard
      api={metricsClient(true)}
      history={{ events: vi.fn() }}
      admin
      selection={defaultSelection}
      onSelection={onSelection}
    />,
  );
  await actor.click(
    await screen.findByRole('button', { name: 'Sort by CPU (core-hours) ascending' }),
  );
  expect(onSelection).toHaveBeenLastCalledWith(
    expect.objectContaining({ sort: 'allocated_cpu_core_hours', order: 'asc' }),
  );
  await actor.click(screen.getByRole('button', { name: 'Sort usage inventory' }));
  expect(screen.queryByRole('option', { name: /Measured/ })).not.toBeInTheDocument();
  await actor.click(screen.getByRole('option', { name: 'Status' }));
  expect(onSelection).toHaveBeenLastCalledWith(expect.objectContaining({ sort: 'status' }));
});

it('keeps pending allocation unknown and disables refresh with bounded readable progress', async () => {
  const api = metricsClient();
  api.create.mockReturnValue(new Promise(() => {}));
  const view = render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn() }}
      admin={false}
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );
  expect(screen.getByRole('status')).toHaveTextContent('Loading usage report');
  const refresh = screen.getByRole('button', { name: 'Refresh usage' });
  expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await act(async () => {});
  fireEvent.click(refresh);
  fireEvent.click(refresh);
  expect(api.create).toHaveBeenCalledTimes(1);
  expect(
    screen.queryByRole('region', { name: 'Allocated resource-hours' }),
  ).not.toBeInTheDocument();
  expect(screen.queryByRole('img')).not.toBeInTheDocument();
  expect(view.container.querySelector('.usage-loading')).not.toBeInTheDocument();
  expect(screen.getByText(/Automatic checks pause after two minutes/)).toBeInTheDocument();
});

it('renders authoritative, parked, unavailable, and stale lifecycle badges in table and detail', async () => {
  const actor = userEvent.setup();
  const rows: UsageMetricRow[] = [
    {
      ...metricRow,
      sandbox_id: 'sbx-parked',
      name: 'Parked Sandbox',
      status: 'rotating',
      lifecycle: {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: true,
      },
    },
    {
      ...metricRow,
      sandbox_id: 'sbx-updating',
      name: 'Updating Sandbox',
      status: 'rotating',
      lifecycle: {
        availability: 'authoritative',
        status: 'rotating',
        operation_purpose: 'image_rotation',
        parked_runtime_update: false,
      },
    },
    {
      ...metricRow,
      sandbox_id: 'sbx-unavailable',
      name: 'Unavailable Sandbox',
      status: 'rotating',
      lifecycle: { availability: 'unavailable' },
    },
  ];
  const api = metricsClient(true);
  api.sandboxes.mockResolvedValue({
    report_id: 'report-one',
    as_of: asOf,
    items: rows,
    next: null,
    total_count: rows.length,
  });
  api.sandbox.mockImplementation(
    async (_reportId: string, sandboxId: string) =>
      rows.find((item) => item.sandbox_id === sandboxId) ?? metricRow,
  );
  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn().mockResolvedValue({ items: [], next: null }) }}
      admin
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );

  const parkedRow = (await screen.findByRole('button', { name: 'Parked Sandbox' })).closest('tr')!;
  expect(within(parkedRow).getByText('Update needs attention')).toBeVisible();
  expect(within(parkedRow).queryByText('Updating environment')).not.toBeInTheDocument();

  const updatingRow = screen.getByRole('button', { name: 'Updating Sandbox' }).closest('tr')!;
  expect(within(updatingRow).getByText('Updating environment')).toBeVisible();

  const unavailableRow = screen.getByRole('button', { name: 'Unavailable Sandbox' }).closest('tr')!;
  expect(within(unavailableRow).getByText('Status unavailable')).toBeVisible();
  expect(within(unavailableRow).queryByText('Updating environment')).not.toBeInTheDocument();

  await actor.click(screen.getByRole('button', { name: 'Unavailable Sandbox' }));
  const detail = await screen.findByRole('region', { name: 'Sandbox usage details' });
  expect(await within(detail).findByText('Status unavailable')).toBeVisible();
  expect(
    within(detail).getByText(
      'We couldn’t confirm the environment’s status. Refresh to check again.',
    ),
  ).toBeVisible();

  await actor.click(screen.getByRole('button', { name: 'Parked Sandbox' }));
  const parkedDetail = await screen.findByRole('region', { name: 'Sandbox usage details' });
  expect(await within(parkedDetail).findByText('Update needs attention')).toBeVisible();
  expect(within(parkedDetail).queryByText('Updating environment')).not.toBeInTheDocument();
  expect(
    within(parkedDetail).getByText('The update stopped. Review the update before retrying.'),
  ).toBeVisible();
});

it('marks active transitions Last known status while refreshing and commits updated authoritative state', async () => {
  const actor = userEvent.setup();
  const updatingRow: UsageMetricRow = {
    ...metricRow,
    sandbox_id: 'sbx-live',
    name: 'Transitioning Sandbox',
    status: 'rotating',
    lifecycle: {
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: false,
    },
  };
  const recoveredRow: UsageMetricRow = {
    ...updatingRow,
    status: 'active',
    lifecycle: {
      availability: 'authoritative',
      status: 'active',
    },
  };
  let finishRefresh!: (value: ReturnType<typeof reportFixture>) => void;
  const api = metricsClient(false);
  api.create.mockResolvedValueOnce(reportFixture(false, 'report-one')).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
  );
  api.sandboxes.mockImplementation(async (reportId: string) => ({
    report_id: reportId,
    as_of: asOf,
    items: [reportId === 'report-one' ? updatingRow : recoveredRow],
    next: null,
    total_count: 1,
  }));
  api.sandbox.mockImplementation(async (reportId: string) =>
    reportId === 'report-one' ? updatingRow : recoveredRow,
  );
  render(
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn().mockResolvedValue({ items: [], next: null }) }}
      admin={false}
      selection={defaultSelection}
      onSelection={vi.fn()}
    />,
  );

  const row = (await screen.findByRole('button', { name: 'Transitioning Sandbox' })).closest('tr')!;
  expect(within(row).getByText('Updating environment')).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Transitioning Sandbox' }));
  const detail = await screen.findByRole('region', { name: 'Sandbox usage details' });
  expect(await within(detail).findByText('Updating environment')).toBeVisible();

  await actor.click(screen.getByRole('button', { name: 'Refresh usage' }));
  expect(within(row).getByText('Last known status')).toBeVisible();
  expect(within(row).queryByText('Updating environment')).not.toBeInTheDocument();
  expect(within(detail).getByText('Last known status')).toBeVisible();
  expect(
    within(detail).getByText('This is the last confirmed status. Refresh to check again.'),
  ).toBeVisible();

  await act(async () => finishRefresh(reportFixture(false, 'report-two')));
  const nextRow = (await screen.findByRole('button', { name: 'Transitioning Sandbox' })).closest(
    'tr',
  )!;
  expect(await within(nextRow).findByText('Running')).toBeVisible();
  expect(within(nextRow).queryByText('Updating environment')).not.toBeInTheDocument();
});
