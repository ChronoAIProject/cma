import { ApiError, createClient, TimeoutError, TransportError } from '@cma/client';
import { act, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderWithQueryClient } from '../test/query';
import { AgentInventory, defaultInventoryView } from './AgentInventory';
import { AgentInventoryRefreshProvider } from './AgentInventoryRefresh';

const row = {
  agent_id: 'agt_2',
  title: 'Recovered investigation',
  status: 'ready' as const,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-02T00:00:00Z',
  creation_origin: 'manual' as const,
  channel_usage: { active: false, has_history: false, first_used_at: null, last_used_at: null },
};

afterEach(() => vi.useRealTimers());
const tick = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

async function show(failure?: Error) {
  const queries: URLSearchParams[] = [];
  const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method && init.method !== 'GET') throw new Error('Unexpected inventory write');
    const url = new URL(String(input));
    if (url.pathname.includes('/resource-access/'))
      return Response.json({
        owner: { kind: 'person', is_current_person: true },
        capabilities: ['view_details'],
        revalidate_at: null,
        policy_revision: 1,
      });
    if (url.pathname.endsWith('/organizations')) return Response.json({ items: [] });
    if (!url.pathname.endsWith('/agents/provenance'))
      throw new Error('Unexpected inventory endpoint');
    const query = url.searchParams;
    queries.push(query);
    if (query.has('organization')) return Response.json({ items: [] });
    if (failure instanceof ApiError)
      return Response.json(
        { code: 'unavailable', detail: 'Fixture read unavailable' },
        { status: failure.status },
      );
    if (failure) throw failure;
    return Response.json(
      query.has('cursor')
        ? { items: [row] }
        : { items: [{ ...row, agent_id: 'agt_1', title: 'First page' }], next: 'agt_1' },
    );
  });
  const client = createClient({ baseUrl: 'https://fixture.invalid', fetch });
  renderWithQueryClient(
    <AgentInventoryRefreshProvider>
      <div role="region" aria-label="Personal inventory">
        <AgentInventory
          client={client}
          initialView={{ ...defaultInventoryView, status: 'ready' }}
          onNavigate={vi.fn()}
        />
      </div>
      <div role="region" aria-label="Organization inventory">
        <AgentInventory client={client} organization="org_fixture" onNavigate={vi.fn()} />
      </div>
    </AgentInventoryRefreshProvider>,
  );
  await act(async () => {});
  const personal = within(screen.getByRole('region', { name: 'Personal inventory' }));
  const personalRequests = () => queries.filter((query) => !query.has('organization'));
  return {
    queries,
    fetch,
    personal,
    personalRequests,
    failWith(error?: Error) {
      failure = error;
    },
  };
}

it('shows only the list alert after explicit Refresh fails', async () => {
  vi.useFakeTimers();
  const { personal, personalRequests, failWith } = await show();
  expect(personal.getByRole('link', { name: 'First page' })).toBeVisible();
  failWith(new ApiError(503, 'Fixture read unavailable'));
  fireEvent.click(personal.getByRole('button', { name: 'Refresh' }));
  await tick(0);
  expect(personalRequests()).toHaveLength(2);
  expect(personal.getByRole('alert')).toBeVisible();
  expect(personal.queryByText('Agent access could not be checked. Try again later.')).toBeNull();
  expect(personal.queryByText('Agent inventory refreshed.')).toBeNull();
});

it.each([
  ['HTTP 503', new ApiError(503, 'Unavailable')],
  ['transport error', new TransportError('Disconnected')],
  ['timeout', new TimeoutError(15_000)],
] as const)('restores the same filtered page after a long %s outage', async (_name, failure) => {
  vi.useFakeTimers();
  const { queries, fetch, personal, personalRequests, failWith } = await show();
  expect(personal.getByRole('link', { name: 'First page' })).toBeVisible();
  await act(async () => fireEvent.click(personal.getByRole('button', { name: 'Next' })));
  expect(personal.getByRole('link', { name: row.title })).toBeVisible();
  const pageRequest = personalRequests().at(-1)!;
  expect(pageRequest.get('cursor')).toBe('agt_1');
  expect(pageRequest.get('status')).toBe('ready');
  expect(personalRequests()).toHaveLength(2);

  failWith(failure);
  await act(async () => fireEvent.click(personal.getByRole('button', { name: 'Refresh' })));
  expect(personal.getByRole('alert')).toBeVisible();
  expect(personal.queryByRole('link', { name: row.title })).toBeNull();
  await tick(149_999);
  expect(personalRequests()).toHaveLength(7);
  expect(personal.getByRole('alert')).toBeVisible();
  failWith(undefined);
  await tick(1);
  expect(personal.getByRole('link', { name: row.title })).toBeVisible();
  expect(personalRequests()).toHaveLength(8);
  for (const query of personalRequests().slice(1))
    expect(query.toString()).toBe(pageRequest.toString());
  expect(queries.filter((query) => query.has('organization'))).toHaveLength(1);
  await tick(60_000);
  expect(personalRequests()).toHaveLength(8);
  expect(fetch.mock.calls.every(([, init]) => !init?.method || init.method === 'GET')).toBe(true);
});

it('recovers an initially unavailable inventory without a click', async () => {
  vi.useFakeTimers();
  const { personal, personalRequests, failWith } = await show(new ApiError(503, 'Unavailable'));
  expect(personal.getByRole('alert')).toBeVisible();
  expect(personalRequests()).toHaveLength(1);
  failWith(undefined);
  await tick(30_000);
  expect(personal.getByRole('link', { name: 'First page' })).toBeVisible();
  expect(personalRequests()).toHaveLength(2);
});

it.each([401, 403, 404, 410])(
  'withdraws the inventory on HTTP %s without polling',
  async (status) => {
    vi.useFakeTimers();
    const { personal, personalRequests, failWith } = await show();
    expect(personal.getByRole('link', { name: 'First page' })).toBeVisible();
    failWith(new ApiError(status, 'Unavailable'));
    await act(async () => fireEvent.click(personal.getByRole('button', { name: 'Refresh' })));
    expect(personal.getByRole('alert')).toBeVisible();
    expect(personal.queryByRole('link', { name: 'First page' })).toBeNull();
    await tick(150_000);
    expect(personalRequests()).toHaveLength(2);
  },
);
