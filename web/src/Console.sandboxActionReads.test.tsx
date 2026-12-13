import { deferred } from './data/testing/deferred.test-support';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from './api/context';
import { Console } from './Console';
import { ToastRegion } from './ui/ToastRegion';
import { agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';
import './test/connectedAccounts';

it('refreshes the action target without rereading the other open Sandbox on acceptance and completion', async () => {
  const accept = deferred<number>();
  const terminal = deferred<ReturnType<typeof sandboxFixture>>();
  const pauseSandbox = vi.fn(() => accept.promise);
  const readSandbox = vi.fn(async (id: string) => {
    if (id === 'first' && pauseSandbox.mock.calls.length) return terminal.promise;
    return { ...sandboxFixture(), id, name: id, owner: 'owner' };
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
  await screen.findByRole('heading', { name: 'second' });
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
