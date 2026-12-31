import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { ApiError, type UsageMetricQuery } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { QueryIdentity, type QueryAuthority } from '../data/queryIdentity';
import { renderWithQueryClient as render } from '../test/query';
import { UsageDialog } from './UsageDialog';
import { metricsClient, reportFixture } from './metrics/testFixtures';

vi.mock('./metrics/MetricChart', () => ({ MetricChart: () => <p>Measured chart</p> }));
const subject = vi.hoisted(() => ({ current: undefined as string | undefined }));
vi.mock('../auth/identity', async (original) => ({
  ...(await original<typeof import('../auth/identity')>()),
  useAuthenticatedSubject: () => subject.current,
}));
afterEach(() => {
  subject.current = undefined;
  window.history.replaceState(null, '', '/');
});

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
  const authority: QueryAuthority = { epoch: 1, ready: true, canRead: () => true };
  const draw = (current = props, identity = authority) => (
    <QueryIdentity value={identity}>
      <UsageDialog {...current} />
    </QueryIdentity>
  );
  const view = render(draw());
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
  return { client, props, view, refresh, report: snapshot(query), toggle, draw, authority };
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

it('leaves focus in the search field when the user moves away during Agent revalidation', async () => {
  const { refresh, report } = await setup();
  const search = screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
  search.focus();
  await act(async () => refresh.resolve(report));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Refresh usage' })).toBeEnabled());
  expect(search).toHaveFocus();
});

it.each([
  'owner',
  'authenticated subject',
  'owner cache key',
  'authority epoch',
  'authority not ready',
  'session invalidation',
  'metrics API',
  'Agent API',
  'report filters',
] as const)('withholds the retained Agent choices when the %s changes', async (boundary) => {
  const { client, props, view, refresh, toggle, draw, authority } = await setup();
  const pending = deferred<ReturnType<typeof snapshot>>();
  const nextMetrics = metricsClient();
  nextMetrics.create.mockReturnValue(pending.promise);
  const agents = { read: vi.fn(), list: vi.fn() };
  const nextProps = {
    ...props,
    client: {
      ...client,
      usageMetrics: boundary === 'metrics API' ? nextMetrics : client.usageMetrics,
      agents: boundary === 'Agent API' ? agents : client.agents,
    },
    principal: {
      principal: boundary === 'owner' ? 'owner-2' : props.principal.principal,
      cacheKey:
        boundary === 'owner' || boundary === 'owner cache key'
          ? 'next-owner-scope'
          : props.principal.cacheKey,
    },
  };
  const nextAuthority = {
    ...authority,
    epoch: boundary === 'authority epoch' ? authority.epoch + 1 : authority.epoch,
    ready: boundary !== 'authority not ready',
    sessionSignal: boundary === 'session invalidation' ? AbortSignal.abort() : undefined,
    canRead: () => boundary !== 'authority not ready' && boundary !== 'session invalidation',
  };
  client.usageMetrics.create.mockReturnValue(pending.promise);
  await act(async () => {
    if (boundary === 'authenticated subject') subject.current = 'owner-2';
    if (boundary === 'report filters') {
      window.history.replaceState(null, '', '/usage?sandbox=sbx-1&search=changed');
      window.dispatchEvent(new Event('cma:usage-query'));
    }
    view.rerender(draw(nextProps, nextAuthority));
  });
  expect(toggle).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Usage Agent' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /^Agent:/ })).not.toBeInTheDocument();
  expect(client.agents.list).toHaveBeenCalledOnce();
  expect(agents.list).not.toHaveBeenCalled();
  await act(async () => refresh.reject(new ApiError(403, 'Not owned')));
});

it('withholds a different Agent page until the report revalidation settles', async () => {
  const { client, refresh, report, toggle } = await setup(false);
  fireEvent.click(toggle);
  await screen.findByText('Refreshing usage report…');
  expect(client.agents.list).not.toHaveBeenCalled();
  expect(screen.queryByRole('button', { name: 'Usage Agent' })).not.toBeInTheDocument();
  await act(async () => refresh.resolve(report));
  await screen.findByRole('button', { name: 'Usage Agent' });
  expect(client.agents.list).toHaveBeenCalledOnce();
});

it.each([
  'denied',
  'wrong Sandbox',
  'wrong report filters',
  'empty report',
  'owner change',
] as const)('withdraws Agent choices on %s during refresh', async (reason) => {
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
    } else if (reason === 'wrong report filters')
      refresh.resolve({
        ...report,
        query: { ...report.query, filters: { ...report.query.filters, search: 'different' } },
      });
    else if (reason === 'wrong Sandbox')
      refresh.resolve({
        ...report,
        query: { ...report.query, filters: { ...report.query.filters, sandbox_id: 'sbx-2' } },
      });
    else refresh.resolve({ ...report, summary: { ...report.summary!, sandbox_count: 0 } });
  });
  if (reason === 'wrong report filters')
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /^Agent:/ })).not.toBeInTheDocument(),
    );
  else await screen.findByRole('button', { name: 'Sandbox: Selected Sandbox unavailable' });
  expect(screen.queryByRole('button', { name: /^Agent:/ })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Usage Agent' })).not.toBeInTheDocument();
  expect(screen.queryByText('Research Agent')).not.toBeInTheDocument();
  expect(client.agents.list).toHaveBeenCalledOnce();
  expect(client.agents.read).not.toHaveBeenCalled();
});
