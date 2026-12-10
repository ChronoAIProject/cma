import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { ApiError, type UsageMetricQuery } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { renderWithQueryClient as render } from '../test/query';
import { UsageDialog } from './UsageDialog';
import { metricsClient, reportFixture } from './metrics/testFixtures';

vi.mock('./metrics/MetricChart', () => ({ MetricChart: () => <p>Measured chart</p> }));
afterEach(() => window.history.replaceState(null, '', '/'));

function snapshot(query: UsageMetricQuery) {
  const report = reportFixture(false, 'report-refresh');
  return {
    ...report,
    query: { ...report.query, ...query },
    scope: { principal: 'owner-1', admin: false },
  };
}

async function setup(expanded = true) {
  window.history.replaceState(null, '', '/usage?sandbox=sbx-1');
  const usageMetrics = metricsClient();
  usageMetrics.create.mockImplementation(async (query: UsageMetricQuery) => snapshot(query));
  const client = {
    readMeasuredUsage: vi.fn().mockResolvedValue(false),
    usageMetrics,
    usage: { events: vi.fn() },
    agents: {
      read: vi.fn(),
      list: vi.fn().mockResolvedValue({
        items: [{ id: 'agt-1', sandboxId: 'sbx-1', name: 'Research Agent' }],
        next: null,
      }),
    },
  };
  const principal = { principal: 'owner-1', cacheKey: 'owner-1/epoch-1' };
  const props = { client, principal, open: true, onClose: vi.fn() };
  const view = render(<UsageDialog {...props} />);
  const toggle = await screen.findByRole('button', { name: 'Agent: All Agents in this Sandbox' });
  if (expanded) {
    fireEvent.click(toggle);
    await screen.findByRole('button', { name: 'Usage Agent' });
  }
  const refresh = deferred<ReturnType<typeof snapshot>>();
  let query!: UsageMetricQuery;
  usageMetrics.create.mockImplementationOnce((wanted: UsageMetricQuery) => {
    query = wanted;
    return refresh.promise;
  });
  toggle.focus();
  fireEvent.click(screen.getByRole('button', { name: 'Refresh usage' }));
  await waitFor(() => expect(usageMetrics.create).toHaveBeenCalledTimes(2));
  expect(client.agents.list).toHaveBeenCalledTimes(expanded ? 1 : 0);
  return { client, props, view, refresh, report: snapshot(query), toggle };
}

it.each([true, false])(
  'keeps the focused Agent disclosure during a same-report refresh (expanded=%s)',
  async (expanded) => {
    const { client, refresh, report, toggle } = await setup(expanded);
    expect(toggle).toBeVisible();
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute('aria-expanded', String(expanded));
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', String(!expanded));
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', String(expanded));
    await act(async () => refresh.resolve(report));
    expect(screen.getByRole('button', { name: 'Agent: All Agents in this Sandbox' })).toBe(toggle);
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute('aria-expanded', String(expanded));
    if (expanded) await screen.findByRole('button', { name: 'Usage Agent' });
    else expect(client.agents.list).not.toHaveBeenCalled();
  },
);

it.each(['denied', 'wrong Sandbox', 'empty report', 'owner change'] as const)(
  'withdraws Agent choices on %s during refresh',
  async (reason) => {
    const { client, props, view, refresh, report } = await setup();
    await act(async () => {
      if (reason === 'denied') refresh.reject(new ApiError(403, 'Not owned'));
      else if (reason === 'owner change') {
        client.usageMetrics.create.mockRejectedValue(new ApiError(403, 'Not owned'));
        view.rerender(
          <UsageDialog
            {...props}
            principal={{ principal: 'owner-2', cacheKey: 'owner-2/epoch-2' }}
          />,
        );
        refresh.resolve(report);
      } else if (reason === 'wrong Sandbox')
        refresh.resolve({
          ...report,
          query: { ...report.query, filters: { ...report.query.filters, sandbox_id: 'sbx-2' } },
        });
      else refresh.resolve({ ...report, summary: { ...report.summary!, sandbox_count: 0 } });
    });
    await screen.findByRole('button', { name: 'Sandbox: Selected Sandbox unavailable' });
    expect(screen.queryByRole('button', { name: /^Agent:/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Usage Agent' })).not.toBeInTheDocument();
    expect(screen.queryByText('Research Agent')).not.toBeInTheDocument();
    expect(client.agents.list).toHaveBeenCalledOnce();
    expect(client.agents.read).not.toHaveBeenCalled();
  },
);
