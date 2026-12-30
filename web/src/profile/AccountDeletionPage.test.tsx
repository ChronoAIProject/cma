import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { ApiError, type AccountDeletionReceipt } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { unavailableClient } from '../api/client';
import { CmaClientProvider } from '../api/context';
import { AuthContextProvider, useAuth } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthProvider, AuthState } from '../auth/types';
import { AccountDeletionPage } from './AccountDeletionPage';

const owner: AuthState = {
  status: 'authenticated',
  user: { id: 'synthetic-owner', handle: 'Owner', capabilities: [], visitor: false },
};
const receipt: AccountDeletionReceipt = {
  id: 'acd_0123456789abcdef0123456789abcdef',
  status: 'running',
  step: 'retire_sandboxes',
  requested_at: '2026-11-14T00:00:00Z',
  deadline_at: '2026-11-21T00:00:00Z',
  completed_at: null,
  steps: [{ step: 'inventory', counts: { sandboxes: 1 }, completed_at: '2026-11-14T00:03:00Z' }],
};

function RecheckIdentity() {
  const { retry } = useAuth();
  return <button onClick={retry}>Recheck test identity</button>;
}

function setup(initial: AuthState = owner) {
  let identity = initial;
  const provider: AuthProvider = {
    current: vi.fn(async () => identity),
    signIn: vi.fn(async () => {}),
    signOut: vi.fn(async () => {}),
  };
  const status = vi.fn().mockResolvedValue(receipt);
  const onBack = vi.fn();
  render(
    <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
      <CmaClientProvider client={{ ...unavailableClient, accountDeletion: { status } }}>
        <RecheckIdentity />
        <AccountDeletionPage onBack={onBack} />
      </CmaClientProvider>
    </AuthContextProvider>,
  );
  return {
    status,
    onBack,
    resolveAs: (next: AuthState) => {
      identity = next;
      fireEvent.click(screen.getByRole('button', { name: 'Recheck test identity' }));
    },
  };
}

it('explains the scope and renders only the request progress reported by the server', async () => {
  const { status, onBack } = setup();
  expect(screen.getByRole('heading', { name: 'Account deletion' })).toHaveFocus();
  const scope = screen.getByRole('region', { name: 'What account deletion covers' });
  const scopeList = within(scope).getByRole('list');
  expect(within(scopeList).getAllByRole('listitem')).toHaveLength(3);
  expect(within(scope).getByText(/stored Workspace files/)).toBeVisible();
  expect(within(scope).getByText(/separate retention periods/)).toBeVisible();
  const stages = await screen.findByRole('region', { name: 'Cleanup steps' });
  const rows = within(stages).getAllByRole('listitem');
  expect(rows[0]).toHaveTextContent('Identify account dataDone');
  expect(rows[1]).toHaveTextContent('Retire SandboxesIn progress');
  expect(rows.at(-1)).toHaveTextContent('Check for remaining dataWaiting');
  expect(screen.queryByText(receipt.id)).not.toBeInTheDocument();
  expect(screen.getByText('Recorded deadline').nextElementSibling?.firstChild).toHaveAttribute(
    'datetime',
    '2026-11-21T00:00:00.000Z',
  );
  status.mockResolvedValueOnce({ ...receipt, status: 'blocked' });
  fireEvent.click(screen.getByRole('button', { name: 'Refresh status' }));
  expect(await screen.findByText('Cleanup is blocked')).toBeVisible();
  expect(screen.getByText('Retire Sandboxes').parentElement).toHaveTextContent('Needs attention');
  fireEvent.click(screen.getByRole('button', { name: 'Back to CMA' }));
  expect(onBack).toHaveBeenCalledTimes(1);
});

it.each([
  [404, 'account_deletion_not_found', /no account deletion request on record/],
  [404, undefined, /could not be loaded/],
  [503, 'store_failed', /could not be loaded/],
  [401, undefined, /verified account owner session/],
  [403, 'account_deletion_requires_owner_session', /verified account owner session/],
])('explains the %s %s receipt read result', async (code, problem, message) => {
  const { status } = setup();
  status.mockRejectedValueOnce(new ApiError(code, 'synthetic detail', problem));
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByText('synthetic detail')).not.toBeInTheDocument();
  expect(screen.queryByRole('region', { name: 'Cleanup steps' })).not.toBeInTheDocument();
});

it('aborts the previous owner’s read and drops a late response after switching accounts', async () => {
  const { status, resolveAs } = setup();
  await screen.findByText('Cleanup in progress');
  let settle!: (value: AccountDeletionReceipt) => void;
  status.mockReturnValueOnce(new Promise((resolve) => (settle = resolve)));
  fireEvent.click(screen.getByRole('button', { name: 'Refresh status' }));
  await waitFor(() => expect(settle).toBeDefined());
  const { signal } = status.mock.lastCall![0] as { signal: AbortSignal };
  status.mockRejectedValueOnce(new ApiError(404, 'Missing', 'account_deletion_not_found'));
  resolveAs({ ...owner, user: { ...owner.user, id: 'other-synthetic-owner' } });
  expect(await screen.findByText(/no account deletion request on record/)).toBeVisible();
  expect(signal.aborted).toBe(true);
  await act(() => settle({ ...receipt, status: 'completed' }));
  expect(screen.queryByText('Cleanup reported complete')).not.toBeInTheDocument();
});

it('explains signed-out access without reading a receipt', async () => {
  const { status } = setup({ status: 'anonymous' });
  expect(await screen.findByRole('button', { name: 'Sign in' })).toBeVisible();
  expect(status).not.toHaveBeenCalled();
});
