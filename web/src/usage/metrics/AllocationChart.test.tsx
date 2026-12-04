import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { UsageMetricPage } from '@cma/client';
import { renderWithQueryClient as render } from '../../test/query';
import { AllocationChart } from './AllocationChart';
import { asOf, metricRow, metricsClient } from './testFixtures';

it.each([false, true])(
  'keeps chart data open across a report refresh and still toggles cleanly (admin=%s)',
  async (admin) => {
    const actor = userEvent.setup();
    const page: UsageMetricPage = {
      report_id: 'report-one',
      as_of: asOf,
      items: [
        {
          ...metricRow,
          allocated_period: {
            ...metricRow.allocated_period,
            complete: false,
            unknown_seconds: 0,
            projected_tail_seconds: 0,
          },
        },
      ],
      total_count: 1,
      next: null,
    };
    const props = {
      admin,
      api: metricsClient(admin),
      reportId: page.report_id,
      active: true,
      metric: 'cpu' as const,
      onMetricChange: vi.fn(),
      onFailure: vi.fn(),
    };
    const view = render(<AllocationChart {...props} page={page} />);
    const summary = () => screen.getByText('View allocation chart data', { exact: true });
    const disclosure = () => summary().closest('details');
    const table = () => screen.getByRole('table', { name: 'Allocation chart data' });

    expect(disclosure()).not.toHaveAttribute('open');
    await actor.click(summary());
    await waitFor(() => expect(table()).toBeVisible());
    expect(disclosure()).toHaveAttribute('open');
    expect(within(table()).getByText('Coverage unverified', { exact: true })).toBeVisible();

    view.rerender(<AllocationChart {...props} reportId="report-refreshed" page={undefined} />);
    expect(view.container.querySelector('.usage-chart-data')).not.toBeInTheDocument();
    view.rerender(
      <AllocationChart
        {...props}
        reportId="report-refreshed"
        page={{
          ...page,
          report_id: 'report-refreshed',
          items: page.items.map((row) => ({ ...row, name: 'Refreshed Sandbox' })),
        }}
      />,
    );

    expect(disclosure()).toHaveAttribute('open');
    await waitFor(() => expect(table()).toBeVisible());
    expect(within(table()).getByText('Refreshed Sandbox')).toBeVisible();
    for (let cycle = 0; cycle < 2; cycle += 1) {
      await actor.click(summary());
      await waitFor(() => {
        expect(disclosure()).not.toHaveAttribute('open');
        expect(screen.queryByRole('table', { hidden: true })).not.toBeInTheDocument();
      });
      await actor.click(summary());
      await waitFor(() => expect(table()).toBeVisible());
      expect(disclosure()).toHaveAttribute('open');
    }
  },
);
