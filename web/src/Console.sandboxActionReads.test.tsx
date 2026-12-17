import { ApiError } from '@cma/client';
import { deferred } from './data/testing/deferred.test-support';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { ToastRegion } from './ui/ToastRegion';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import './test/connectedAccounts';

const siblingName = 'Spare environment';

it('refreshes the action target without rereading the other open Sandbox on acceptance and completion', async () => {
  const accept = deferred<number>();
  const terminal = deferred<ReturnType<typeof sandboxFixture>>();
  const pauseSandbox = vi.fn(() => accept.promise);
  const readSandbox = vi.fn(async (id: string) => {
    if (id === 'first' && pauseSandbox.mock.calls.length) return terminal.promise;
    return { ...sandboxFixture(), id, name: id === 'second' ? siblingName : id, owner: 'owner' };
  });
  const client = agentClient({
    readSandbox,
    pauseSandbox,
    listSandboxes: async () => ({ items: [] }),
  });
  const page = (id: string) => (
    <CmaClientProvider client={client}>
      <Console
        user={{ id: 'owner', handle: 'Owner', visitor: false, capabilities: ['use_own_sandboxes'] }}
        route={{ kind: 'sandbox', sandboxId: id }}
        onNavigate={vi.fn()}
        onSignOut={vi.fn()}
      />
      <ToastRegion />
    </CmaClientProvider>
  );
  const view = render(page('first'));
  const pause = await screen.findByRole('button', { name: 'Pause' });
  await waitFor(() => expect(pause).toBeEnabled());
  fireEvent.click(pause);
  expect(pauseSandbox).toHaveBeenCalledOnce();
  view.rerender(page('second'));
  await screen.findByRole('heading', { name: siblingName });
  const calls = (id: string) => readSandbox.mock.calls.filter(([target]) => target === id).length;
  const before = calls('second');
  const atSubmit = calls('first');
  await act(async () => accept.resolve(sandboxFixture('pausing').revision));
  await waitFor(() => expect(calls('first')).toBe(atSubmit + 1));
  await act(async () =>
    terminal.resolve({ ...sandboxFixture('paused'), id: 'first', owner: 'owner' }),
  );
  const notices = within(await screen.findByRole('list', { name: 'Current notifications' }));
  expect(await notices.findByText('Sandbox paused.', { exact: true })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
  expect(calls('second') - before).toBe(0);
});

it.each([
  ['open', 401, undefined],
  ['open', 403, undefined],
  ['open', 404, undefined],
  ['open', 403, 90_000],
  ['other', 401, undefined],
  ['other', 403, undefined],
  ['other', 404, undefined],
  ['other', 403, 90_000],
] as const)(
  'keeps a sibling Sandbox refusal (%s detail, HTTP %s, Retry-After %s) through Pause',
  async (scope, status, retryAfter) => {
    const accept = deferred<number>();
    const terminal = deferred<ReturnType<typeof sandboxFixture>>();
    const pauseSandbox = vi.fn(() => accept.promise);
    const detail = (id: string, paused = false) => ({
      ...sandboxFixture(paused ? 'paused' : 'active'),
      id,
      name: id === 'second' ? siblingName : id,
      owner: 'owner',
      workspaces: [],
      workspaceCount: 0,
      worktreeCount: 0,
      agentCount: 0,
    });
    let refused = true;
    const readSandbox = vi.fn(async (id: string) => {
      if (id === 'blocked' && refused)
        throw new ApiError(status, 'Synthetic refusal', undefined, undefined, retryAfter);
      if (id === 'first' && pauseSandbox.mock.calls.length) return terminal.promise;
      return detail(id);
    });
    const listSandboxes = vi.fn(async () => ({
      items: ['first', 'second', 'blocked'].map((id) => detail(id)),
    }));
    const client = agentClient({ readSandbox, pauseSandbox, listSandboxes });
    const page = (id: string) => (
      <CmaClientProvider client={client}>
        <Console
          user={{
            id: 'owner',
            handle: 'Owner',
            visitor: false,
            capabilities: ['use_own_sandboxes'],
          }}
          route={{ kind: 'sandbox', sandboxId: id }}
          onNavigate={vi.fn()}
          onSignOut={vi.fn()}
        />
        <ToastRegion />
      </CmaClientProvider>
    );
    const reads = (id: string) => readSandbox.mock.calls.filter(([target]) => target === id).length;
    const view = render(page('first'));
    const pause = await screen.findByRole('button', { name: 'Pause' });
    await waitFor(() => expect(pause).toBeEnabled());
    await screen.findByText('Some Environments could not be loaded. Try again.');
    expect(reads('blocked')).toBe(1);

    fireEvent.click(pause);
    expect(pauseSandbox).toHaveBeenCalledOnce();
    if (scope === 'other') {
      view.rerender(page('second'));
      await screen.findByRole('heading', { name: siblingName });
    }
    const targetReads = reads('first');
    const listReads = listSandboxes.mock.calls.length;

    await act(async () => accept.resolve(sandboxFixture('pausing').revision));
    await waitFor(() => {
      expect(listSandboxes).toHaveBeenCalledTimes(listReads + 1);
      expect(reads('first')).toBe(targetReads + 1);
    });
    expect.soft(reads('blocked')).toBe(1);

    await act(async () => terminal.resolve(detail('first', true)));
    const notices = within(await screen.findByRole('list', { name: 'Current notifications' }));
    expect(await notices.findByText('Sandbox paused.', { exact: true })).toBeVisible();
    if (scope === 'open')
      expect(await screen.findByRole('button', { name: 'Resume' })).toBeVisible();
    else expect(screen.getByRole('button', { name: 'Pause' })).toBeEnabled();
    await waitFor(() => {
      expect(listSandboxes).toHaveBeenCalledTimes(listReads + 2);
      expect(reads('first')).toBe(targetReads + 2);
    });
    expect.soft(reads('blocked')).toBe(1);

    refused = false;
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(listSandboxes).toHaveBeenCalledTimes(listReads + 3));
    if (retryAfter === undefined) {
      await waitFor(() =>
        expect(screen.queryByText('Some Environments could not be loaded. Try again.')).toBeNull(),
      );
      expect(reads('blocked')).toBe(2);
    } else {
      expect(reads('blocked')).toBe(1);
      expect(screen.getByText('Some Environments could not be loaded. Try again.')).toBeVisible();
    }
  },
);
