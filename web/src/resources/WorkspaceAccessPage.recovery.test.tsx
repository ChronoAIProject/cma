import { ApiError, createClient, TimeoutError, TransportError } from '@cma/client';
import { act, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { accessibleWorkspaceDetail } from '../api-client/instances/shared';
import { agentClient } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { renderWithQueryClient } from '../test/query';
import { WIRE_WORKSPACE_DETAIL } from '../test/rest';
import { WorkspaceAccessPage } from './WorkspaceAccessPage';

afterEach(() => vi.useRealTimers());

const ownerAction = 'New agent in this Workspace';

async function show(shared = false) {
  const sdk = createClient({ fetch: async () => Response.json({ items: [] }) });
  vi.spyOn(sdk.resourceAccess, 'effective').mockResolvedValue({
    owner: { kind: 'person', is_current_person: !shared },
    capabilities: ['view_details'],
    revalidate_at: null,
    policy_revision: 1,
  });
  const read = vi.spyOn(sdk.workspaces, 'readAccessible').mockResolvedValue(
    accessibleWorkspaceDetail({
      ...WIRE_WORKSPACE_DETAIL,
      id: 'wsp_1',
      ...(shared ? { access: 'shared' as const } : {}),
      name: 'Shared workspace',
      worktrees: [],
      agents: [],
      worktree_count: 0,
      agent_count: 0,
    }),
  );
  const readWorkspace = vi.fn(async () => workspaceFixture());
  const onAction = vi.fn();
  renderWithQueryClient(
    <WorkspaceAccessPage
      client={agentClient({ resourceViews: sdk, readWorkspace })}
      id="wsp_1"
      revision={0}
      busy={false}
      permissions={{
        createWorkspace: true,
        createAgent: true,
        pauseSandbox: true,
        deleteSandbox: true,
        removeWorkspace: true,
        stopAgent: true,
        deleteAgent: true,
        exportHistory: true,
      }}
      onAction={onAction}
      onNavigate={vi.fn()}
    />,
  );
  await act(async () => {});
  return { read, readWorkspace, onAction };
}

it.each([
  ['owner HTTP 503', false, new ApiError(503, 'Unavailable')],
  ['owner transport error', false, new TransportError('Disconnected')],
  ['owner timeout', false, new TimeoutError(15_000)],
  ['shared HTTP 503', true, new ApiError(503, 'Unavailable')],
] as const)('recovers %s after a failed scheduled detail read', async (_name, shared, failure) => {
  vi.useFakeTimers();
  const { read, readWorkspace, onAction } = await show(shared);
  const expectWorkspace = () => {
    if (shared) {
      expect(screen.getByRole('heading', { name: 'Shared workspace' })).toBeVisible();
      expect(screen.queryByRole('button', { name: ownerAction })).toBeNull();
      expect(readWorkspace).not.toHaveBeenCalled();
    } else expect(screen.getByRole('button', { name: ownerAction })).toBeVisible();
  };
  expectWorkspace();
  expect(read).toHaveBeenCalledOnce();
  read.mockRejectedValueOnce(failure);
  await act(() => vi.advanceTimersByTimeAsync(55_000));
  expect(read).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('heading', { name: 'Workspace unavailable' })).toBeVisible();
  expect(screen.queryByRole('button', { name: ownerAction })).toBeNull();

  await act(() => vi.advanceTimersByTimeAsync(29_999));
  expect(read).toHaveBeenCalledTimes(2);
  await act(() => vi.advanceTimersByTimeAsync(1));
  expect(read).toHaveBeenCalledTimes(3);
  expectWorkspace();
  expect(onAction).not.toHaveBeenCalled();
});

it.each([401, 403, 404, 410])('withdraws the Workspace after HTTP %s', async (status) => {
  vi.useFakeTimers();
  const { read } = await show();
  expect(screen.getByRole('button', { name: ownerAction })).toBeVisible();
  read.mockRejectedValueOnce(new ApiError(status, 'Unavailable'));
  await act(() => vi.advanceTimersByTimeAsync(55_000));
  expect(screen.getByRole('heading', { name: 'Workspace unavailable' })).toBeVisible();
  expect(screen.queryByRole('button', { name: ownerAction })).toBeNull();
  await act(() => vi.advanceTimersByTimeAsync(150_000));
  expect(read).toHaveBeenCalledTimes(2);
});
