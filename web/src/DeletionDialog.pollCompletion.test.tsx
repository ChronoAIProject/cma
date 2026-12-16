import { ToastRegion } from './ui/ToastRegion';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import * as auth from './auth/context';
import { DeletionDialog } from './DeletionDialog';
import { useResourceActions } from './ResourceActions';
import { useDeletionNoticeReconciliation } from './useDeletionNoticeReconciliation';
import { persistDeletion, restoreDeletions } from './deletionRecovery';
import type { DeletionRequest } from './deletion';
import { AGENT_DETAIL, agentClient } from './test/agent';
import { sandboxFixture } from './test/hierarchy';

const request: DeletionRequest = {
  action: { kind: 'delete_agent', agentId: AGENT_DETAIL.id },
  key: 'completed-delete',
  accepted: false,
  deleteSent: true,
  stop: {
    key: 'completed-stop',
    phase: 'accepted',
    sandboxId: AGENT_DETAIL.sandbox.id,
    workspaceId: AGENT_DETAIL.workspace.id,
    worktreeId: AGENT_DETAIL.worktree.id,
  },
};
const terminal = {
  ...AGENT_DETAIL,
  status: 'deleted' as const,
  worktree: { ...AGENT_DETAIL.worktree, status: 'removed' as const },
};
beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
});

function fixture() {
  const readAgent = vi.fn().mockResolvedValue({ ...AGENT_DETAIL, status: 'stopped' });
  const readSandbox = vi.fn().mockResolvedValue({ ...sandboxFixture(), owner: 'owner' });
  const readAgentEvents = vi.fn().mockResolvedValue({ items: [] });
  const deleteAgent = vi.fn();
  const deleteSandbox = vi.fn();
  const stopAgent = vi.fn();
  const source = agentClient({
    readAgent,
    readSandbox,
    readAgentEvents,
    deleteAgent,
    deleteSandbox,
    stopAgent,
  });
  let detailClient = source;
  function Actions() {
    const observed = useDeletionNoticeReconciliation(source, 'owner', 0, true);
    detailClient = observed.client;
    const actions = useResourceActions(
      observed.client,
      () => {},
      undefined,
      'owner',
      undefined,
      true,
      { stopAgent: true, deleteAgent: true },
      observed.settlements,
    );
    return (
      <>
        {actions.overlay}
        {actions.notice}
        <ToastRegion />
        <button disabled={!actions.viewDeletionStatus} onClick={actions.viewDeletionStatus}>
          Reopen request
        </button>
      </>
    );
  }
  return {
    readAgent,
    readSandbox,
    readAgentEvents,
    deleteAgent,
    deleteSandbox,
    stopAgent,
    Actions,
    detailClient: () => detailClient,
  };
}

it.each(['Agent', 'Sandbox'] as const)(
  'shows %s deletion completion when the detail read settles before the dialog polls again',
  async (target) => {
    const f = fixture();
    const sandbox = { ...sandboxFixture(), owner: 'owner', status: 'retiring' as const };
    f.readSandbox.mockResolvedValue(sandbox);
    persistDeletion(
      'owner',
      target === 'Agent'
        ? { ...request, accepted: true }
        : {
            action: { kind: 'delete_sandbox', sandboxId: sandbox.id },
            key: 'completed-sandbox-delete',
            accepted: true,
          },
    );
    render(<f.Actions />);
    fireEvent.click(screen.getByRole('button', { name: 'Reopen request' }));
    const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
    fireEvent.click(
      within(progress).getByRole('button', {
        name: `View deletion status for ${target === 'Sandbox' ? 'Sandbox' : 'Agent'} 1`,
      }),
    );
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(screen.getByRole('dialog')).toHaveAccessibleName(`Deleting ${target}`);
    expect(screen.getByText('Last status read:')).toBeInTheDocument();

    await act(async () => {
      if (target === 'Agent') {
        f.readAgent.mockResolvedValue(terminal);
        await f.detailClient().readAgent(terminal.id);
      } else {
        f.readSandbox.mockResolvedValue({ ...sandbox, status: 'retired' });
        await f.detailClient().readSandbox(sandbox.id);
      }
    });
    expect(restoreDeletions('owner')).toEqual([]);
    expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
    await act(() => vi.advanceTimersByTimeAsync(1500));
    expect(f.deleteAgent).not.toHaveBeenCalled();
    expect(f.deleteSandbox).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog')).toHaveAccessibleName(`${target} deleted`);
    expect(screen.getByText('Cleanup confirmed in this view.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Done' }));
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(restoreDeletions('owner')).toEqual([]);
  },
);

it.each(['successful detail', 'parent refusal', 'history refusal'] as const)(
  'does not recreate a settled unknown receipt after polling returns %s',
  async (outcome) => {
    persistDeletion('owner', request);
    const { readAgent, readSandbox, readAgentEvents, deleteAgent, stopAgent, Actions } = fixture();
    const view = render(<Actions />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(screen.getByRole('dialog')).toHaveAccessibleName('Deleting Agent');
    expect(restoreDeletions('owner')).toEqual([request]);

    // A late acknowledgement changes durable responsibility while the already
    // mounted dialog still holds the original uncertain request.
    persistDeletion('owner', { ...request, accepted: true });
    readAgent.mockResolvedValue(terminal);
    const writes = vi.spyOn(localStorage, 'setItem');
    const removals = vi.spyOn(localStorage, 'removeItem');
    if (outcome === 'parent refusal')
      readSandbox.mockRejectedValue(new ApiError(403, 'Parent no longer accessible'));
    if (outcome === 'history refusal')
      readAgentEvents.mockRejectedValue(new ApiError(403, 'Events no longer accessible'));
    await act(() => vi.advanceTimersByTimeAsync(1500));

    // The production observer has accepted terminal Agent/Worktree evidence.
    expect(removals).toHaveBeenCalledWith('cma:stop-delete:v1:owner:completed-delete');
    expect(deleteAgent).not.toHaveBeenCalled();
    expect(stopAgent).not.toHaveBeenCalled();
    expect.soft(writes).not.toHaveBeenCalled();
    expect(restoreDeletions('owner')).toEqual([]);
    expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
    expect(screen.getByText('Reopen request', { selector: 'button' })).toBeDisabled();
    const readCounts = [
      readAgent.mock.calls.length,
      readSandbox.mock.calls.length,
      readAgentEvents.mock.calls.length,
    ];
    await act(() => vi.advanceTimersByTimeAsync(15000));
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect([
      readAgent.mock.calls.length,
      readSandbox.mock.calls.length,
      readAgentEvents.mock.calls.length,
    ]).toEqual(readCounts);
    expect(writes).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Done' }));
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Reopen request' })).toBeDisabled();
    view.unmount();
    render(<Actions />);
    await act(() => vi.advanceTimersByTimeAsync(15000));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Reopen request' })).toBeDisabled();
    expect(restoreDeletions('owner')).toEqual([]);
    expect(writes).not.toHaveBeenCalled();
    expect(deleteAgent).not.toHaveBeenCalled();
    expect(stopAgent).not.toHaveBeenCalled();
  },
);

it.each([403, 404])(
  'retains an unknown request when parent read fails with %s without terminal proof',
  async (status) => {
    persistDeletion('owner', request);
    const f = fixture();
    f.readSandbox.mockRejectedValue(new ApiError(status, 'Parent not accessible'));
    const view = render(<f.Actions />);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(restoreDeletions('owner')).toEqual([
      { ...request, stop: { ...request.stop!, phase: 'blocked' } },
    ]);
    fireEvent.click(screen.getByText('Close', { selector: 'button' }));
    await act(() => vi.advanceTimersByTimeAsync(1000));
    expect(screen.getByRole('button', { name: 'Reopen request' })).toBeEnabled();
    view.unmount();
    render(<f.Actions />);
    await act(() => vi.advanceTimersByTimeAsync(15000));
    expect(screen.getByRole('dialog')).toHaveAccessibleName('Deleting Agent');
    expect(restoreDeletions('owner')).toEqual([
      { ...request, stop: { ...request.stop!, phase: 'blocked' } },
    ]);
    expect(f.deleteAgent).not.toHaveBeenCalled();
    expect(f.stopAgent).not.toHaveBeenCalled();
  },
);

it('stops checking an accepted Sandbox deletion after a 404 and forgets it on Dismiss', async () => {
  const f = fixture();
  const sandbox = sandboxFixture();
  persistDeletion('owner', {
    action: { kind: 'delete_sandbox', sandboxId: sandbox.id },
    key: 'unavailable-sandbox-delete',
    accepted: true,
  });
  f.readSandbox.mockRejectedValue(new ApiError(404, 'Sandbox not found'));
  const view = render(<f.Actions />);
  const openStatus = async () => {
    fireEvent.click(screen.getByRole('button', { name: 'Reopen request' }));
    fireEvent.click(screen.getByRole('button', { name: 'View deletion status for Sandbox 1' }));
    await act(() => vi.advanceTimersByTimeAsync(1000));
    return screen.getByRole('dialog');
  };
  const dialog = await openStatus();
  expect
    .soft(within(dialog).getByRole('status'))
    .toHaveTextContent(
      'Deletion was accepted. This Sandbox is no longer available to this account.',
    );
  expect.soft(within(dialog).queryByRole('alert')).not.toBeInTheDocument();
  expect.soft(dialog).not.toHaveAccessibleName('Sandbox deleted');
  await act(() => vi.advanceTimersByTimeAsync(15000));
  await act(async () => document.dispatchEvent(new Event('visibilitychange')));
  expect.soft(f.readSandbox).toHaveBeenCalledTimes(1);
  fireEvent.click(within(dialog).getByText('Close', { selector: 'button' }));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  const reopened = await openStatus();
  expect(f.readSandbox).toHaveBeenCalledTimes(1);
  fireEvent.click(within(reopened).getByText('Dismiss', { selector: 'button' }));
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(restoreDeletions('owner')).toEqual([]);
  view.unmount();
  render(<f.Actions />);
  expect(screen.getByRole('button', { name: 'Reopen request' })).toBeDisabled();
  expect(f.deleteSandbox).not.toHaveBeenCalled();
});

it('waits for sign-in after a 401 and can then confirm completed deletion', async () => {
  const sandbox = sandboxFixture('retired');
  const initial: DeletionRequest = {
    action: { kind: 'delete_sandbox', sandboxId: sandbox.id },
    key: 'signed-out-sandbox-delete',
    accepted: true,
  };
  const readSandbox = vi.fn().mockRejectedValue(new ApiError(401, 'Not signed in'));
  const signIn = vi.fn(async () => {
    readSandbox.mockResolvedValue(sandbox);
  });
  vi.spyOn(auth, 'useSignIn').mockReturnValue(signIn);
  persistDeletion('owner', initial);
  render(
    <DeletionDialog
      client={agentClient({ readSandbox, readSandboxEvents: async () => [] })}
      viewerId="owner"
      initial={initial}
      restored
      onChanged={vi.fn()}
      onClose={vi.fn()}
    />,
  );
  await act(() => vi.advanceTimersByTimeAsync(15000));
  expect(readSandbox).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).toHaveTextContent(
    'Sign in to continue checking the deletion.',
  );
  expect(restoreDeletions('owner')).toEqual([initial]);
  fireEvent.click(screen.getByRole('button', { name: 'Sign in' }));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(signIn).toHaveBeenCalledOnce();
  expect(screen.getByRole('dialog', { name: 'Sandbox deleted' })).toBeVisible();
  expect(restoreDeletions('owner')).toEqual([]);
});
