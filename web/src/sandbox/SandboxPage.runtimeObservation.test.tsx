import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../api/client';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { SandboxPage } from './SandboxPage';

vi.mock('../connections/ConnectionWizard', () => ({ ConnectionWizard: () => null }));
// The page keeps its tab in the address.
beforeEach(() => window.history.replaceState(null, '', '/sandboxes/sbx_1'));
afterEach(() => vi.useRealTimers());

const update = {
  currentVersion: 'registry.example/runtime:old',
  latestVersion: 'registry.example/runtime:new',
  updateAvailable: true,
  state: 'available' as const,
  canUpdate: true,
  preservesHome: true,
};

const permissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};

function page(client: CmaWebClient, epoch = 1) {
  return (
    <QueryAuthorityEpoch value={epoch}>
      <SandboxPage
        client={client}
        sandboxId="sbx_1"
        viewerId="owner"
        revision={0}
        permissions={permissions}
        busy={false}
        onAction={vi.fn()}
        onNavigate={vi.fn()}
      />
    </QueryAuthorityEpoch>
  );
}

const changed = { ...update, latestVersion: 'registry.example/runtime:newer' };
const sandbox = { ...sandboxFixture(), owner: 'owner', runtimeUpdate: update };
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const select = (name: string) => fireEvent.click(screen.getByRole('tab', { name }));

it('reads while a POST is pending, then retries the original request after timeout', async () => {
  vi.useFakeTimers();
  const readSandbox = vi.fn(async () => sandbox);
  const updateSandboxRuntime = vi.fn<NonNullable<CmaWebClient['updateSandboxRuntime']>>(
    () => new Promise(() => {}),
  );
  const client = agentClient({ readSandbox, updateSandboxRuntime });
  render(page(client));
  await act(async () => {});
  select('Machine');
  fireEvent.click(screen.getByRole('button', { name: 'Update runtime' }));
  expect(screen.getByText('Requesting runtime update')).toBeVisible();

  readSandbox.mockResolvedValue({ ...sandbox, runtimeUpdate: changed });
  await advance(2000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(screen.getByText(changed.latestVersion, { exact: true })).toBeInTheDocument();

  await advance(13_000);
  expect(updateSandboxRuntime).toHaveBeenCalledOnce();
  expect(updateSandboxRuntime.mock.calls[0]?.[2]?.signal?.aborted).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Retry update request' }));

  const [first, retry] = updateSandboxRuntime.mock.calls;
  expect(first?.slice(0, 2)).toEqual(['sbx_1', update.latestVersion]);
  expect(retry?.slice(0, 2)).toEqual(first?.slice(0, 2));
  expect(retry?.[2]?.idempotencyKey).toBe(first?.[2]?.idempotencyKey);
});

it('suspends acceleration off Machine and keeps the original deadline across a remount', async () => {
  vi.useFakeTimers();
  const readSandbox = vi.fn(async () => sandbox);
  const updateSandboxRuntime = vi.fn(async () => {
    throw new TypeError('Fixture transport failure');
  });
  const client = agentClient({ readSandbox, updateSandboxRuntime });
  const initial = render(page(client));
  await act(async () => {});
  select('Machine');
  await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Update runtime' })));
  select('Overview');
  await advance(28_500);
  expect(readSandbox).toHaveBeenCalledOnce();

  initial.unmount();
  const remaining = render(page(client));
  await act(async () => {});
  select('Machine');
  expect(screen.getByText('Runtime update unconfirmed')).toBeVisible();
  await advance(5000);
  expect(readSandbox).toHaveBeenCalledTimes(2);
  expect(updateSandboxRuntime).toHaveBeenCalledOnce();

  remaining.rerender(page(client, 2));
  await act(async () => {});
  select('Machine');
  expect(screen.getByText('Runtime update available')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry update request' })).toBeNull();
});
