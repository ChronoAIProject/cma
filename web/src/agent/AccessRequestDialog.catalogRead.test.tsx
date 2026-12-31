import { render, screen, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { connectionClient } from '../connections/client';
import { AgentAccessRequests } from './AgentAccessRequests';
import { accessRequests } from './accessRequests';

const catalog = vi.hoisted(() => ({
  listServices: vi.fn(),
  listRequestableServices: vi.fn(),
}));
vi.mock('../api/context', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../api/context')>()),
  useProfileViewsClient: () => ({ authoring: catalog }),
}));

const storage = { id: 'storage', catalogId: 'catalog-storage', name: 'Storage' };

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(accessRequests, 'list').mockResolvedValue([
    {
      id: 'review-one',
      agent_id: 'agent-one',
      status: 'pending',
      services: ['storage'],
      reason: 'Save the report',
    },
  ]);
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-12-31T00:00:00Z',
    services: [],
  });
});

it('reads the plain service list once while the request stays open', async () => {
  // Each read takes a turn of the clock, as a real answer does.
  const answer =
    <Value,>(value: Value) =>
    () =>
      new Promise<Value>((resolve) => setTimeout(() => resolve(value), 5));
  catalog.listRequestableServices.mockReset().mockImplementation(answer({ kind: 'unsupported' }));
  catalog.listServices.mockReset().mockImplementation(answer([storage]));
  render(
    <main>
      <h1 tabIndex={-1}>Report</h1>
      <AgentAccessRequests agentId="agent-one" owner="owner" granted={[]} enabled />
    </main>,
  );

  // Mounting the picker is what used to start the next read. Leave time for many.
  expect(await screen.findByText('Add services')).toBeVisible();
  const settled = performance.now();
  await waitFor(() => expect(performance.now() - settled).toBeGreaterThan(250));

  expect(catalog.listRequestableServices).toHaveBeenCalledTimes(1);
  expect(catalog.listServices).toHaveBeenCalledTimes(1);
  expect(screen.getByText('Add services')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Approve' })).toBeEnabled();
});
