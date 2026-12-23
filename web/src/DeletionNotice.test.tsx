import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useState } from 'react';
import { DeletionProgress } from './DeletionProgress';
import { useDeletionToast } from './useDeletionNotice';
import { ToastRegion } from './ui/ToastRegion';
import { invalidateToasts } from './state/toasts';
import type { DeletionRequest } from './deletion';
import { persistDeletion, restoreDeletions } from './deletionRecovery';
import { sandboxFixture } from './test/hierarchy';

afterEach(() => {
  invalidateToasts({});
  localStorage.clear();
});

const sentinel = '02468ace13579bdf02468ace13579bdf';
const rawError = 'SYNTHETIC_RAW_ERROR: upstream deletion failed';
const protocolName = 'Preference-Applied';
const requests: DeletionRequest[] = [
  { action: { kind: 'delete_sandbox', sandboxId: sentinel }, key: 'first', accepted: true },
  { action: { kind: 'delete_agent', agentId: 'task' }, key: 'second', accepted: false },
  { action: { kind: 'remove_workspace', workspaceId: 'workspace' }, key: 'third', accepted: true },
];

it.each([
  ['safe name', 'Research environment', 'Research environment'],
  ['ID only', sentinel, 'Sandbox 1'],
  ['raw error only', rawError, 'Sandbox 1'],
  ['raw error and ID', `${rawError} ${sentinel}`, 'Sandbox 1'],
  ['protocol only', protocolName, 'Sandbox 1'],
])('uses human receipt copy for a %s and retains the exact request', (_, name, label) => {
  const request = requests[0]!;
  const sandbox = { ...sandboxFixture('retiring'), id: sentinel, name };
  const onViewStatus = vi.fn();
  render(
    <DeletionProgress
      requests={[request]}
      navigation={{ status: 'ready', items: [{ sandbox, workspaces: [] }] }}
      onClose={vi.fn()}
      onViewStatus={onViewStatus}
    />,
  );
  const modal = screen.getByRole('dialog', { name: 'Deletion progress' });
  expect(modal.outerHTML).not.toContain(rawError);
  expect(modal.outerHTML).not.toContain(sentinel);
  expect(modal.outerHTML).not.toContain(protocolName);
  expect(within(modal).getByText(label, { exact: true })).toBeVisible();
  fireEvent.click(
    within(modal).getByRole('button', { name: 'View deletion status for Sandbox 1' }),
  );
  expect(onViewStatus).toHaveBeenCalledExactlyOnceWith(request);
});

it('keeps every mixed and unconfirmed request reachable with its original identity', () => {
  const select = vi.fn();
  function Notices({ pending }: { readonly pending: readonly DeletionRequest[] }) {
    const [open, setOpen] = useState(false);
    useDeletionToast({
      viewerId: 'owner',
      authEpoch: 0,
      authorized: true,
      requests: pending,
      retiringSandboxIds: new Set(),
      isStopped: () => false,
      eligible: pending.length > 0,
      disabled: false,
      onOpen: () => setOpen(true),
      onDismiss: vi.fn(),
    });
    return (
      <>
        <ToastRegion />
        {open && pending.length > 0 ? (
          <DeletionProgress
            requests={pending}
            onClose={() => setOpen(false)}
            onViewStatus={(request) => {
              select(request);
              setOpen(false);
            }}
          />
        ) : null}
      </>
    );
  }
  const view = render(<Notices pending={requests} />);
  expect(screen.getByRole('status')).toHaveTextContent('We couldn’t confirm 1 deletion request');
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  for (const [index, request] of requests.entries()) {
    fireEvent.click(screen.getByRole('button', { name: 'Deletion status' }));
    const progress = screen.getByRole('dialog', { name: 'Deletion progress' });
    expect(within(progress).getAllByRole('listitem')).toHaveLength(3);
    const row = within(progress).getAllByRole('listitem')[index]!;
    expect(row).toHaveTextContent(
      request.accepted
        ? 'Your deletion request was accepted. Select View deletion status to check progress.'
        : 'We couldn’t confirm the deletion request. Select View deletion status to check what happened.',
    );
    expect(progress.outerHTML).not.toContain(sentinel);
    expect(
      within(row).getByText(`${['Sandbox', 'Agent', 'Workspace'][index]} ${index + 1}`),
    ).toBeVisible();
    fireEvent.click(within(row).getByRole('button'));
    expect(select).toHaveBeenLastCalledWith(request);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  }
  view.rerender(<Notices pending={requests.slice(1)} />);
  expect(screen.getByRole('status')).toHaveTextContent('We couldn’t confirm 1 deletion request');
  fireEvent.click(screen.getByRole('button', { name: 'Deletion status' }));
  view.rerender(<Notices pending={[]} />);
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(select).toHaveBeenCalledTimes(3);
});

it('keeps status unavailable while another action owns the dialog', () => {
  const openStatus = vi.fn();
  function Notice() {
    useDeletionToast({
      viewerId: 'owner',
      authEpoch: 0,
      authorized: true,
      requests,
      retiringSandboxIds: new Set(),
      isStopped: () => false,
      eligible: true,
      disabled: true,
      onOpen: openStatus,
      onDismiss: vi.fn(),
    });
    return <ToastRegion />;
  }
  render(<Notice />);
  expect(screen.queryByRole('button', { name: 'Deletion status' })).not.toBeInTheDocument();
  expect(openStatus).not.toHaveBeenCalled();
});

it('excludes explicit refusals from the toast and counts other unconfirmed requests', () => {
  const unknown = requests[1]!;
  const refused: DeletionRequest = {
    ...unknown,
    action: { kind: 'delete_agent', agentId: 'rate-limited' },
    key: 'refused',
    retryAfterAt: null,
  };
  function Notice({ requests }: { readonly requests: readonly DeletionRequest[] }) {
    useDeletionToast({
      viewerId: 'owner',
      authEpoch: 0,
      authorized: true,
      requests,
      retiringSandboxIds: new Set(),
      isStopped: () => false,
      eligible: true,
      disabled: false,
      onOpen: vi.fn(),
      onDismiss: vi.fn(),
    });
    return <ToastRegion />;
  }

  const view = render(<Notice requests={[refused]} />);
  expect(screen.queryByRole('list', { name: 'Current notifications' })).not.toBeInTheDocument();
  view.rerender(<Notice requests={[refused, unknown]} />);
  expect(screen.getByRole('status')).toHaveTextContent(/^We couldn’t confirm 1 deletion request$/);
  for (const request of [
    refused,
    unknown,
    {
      ...refused,
      action: { kind: 'delete_agent', agentId: 'timeout-then-refused' },
      key: 'timeout-then-refused',
      uncertainWrite: true,
    },
  ] satisfies DeletionRequest[]) {
    persistDeletion('owner', request);
  }
  view.unmount();
  render(<Notice requests={restoreDeletions('owner')} />);
  expect(screen.getByRole('status')).toHaveTextContent(/^We couldn’t confirm 2 deletion requests$/);
});
