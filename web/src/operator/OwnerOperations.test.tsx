import { ApiError, type ActivityRequest, type OwnerSandboxQuota } from '@cma/client';
import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { QueryIdentity } from '../data/queryIdentity';
import { renderWithQueryClient as render } from '../test/query';
import { OwnerOperations } from './OwnerOperations';
import { operatorClient } from './testFixtures';

const quota: OwnerSandboxQuota = {
  owner_id: 'sample-owner',
  revision: 3,
  default_limit: 10,
  override_limit: 8,
  effective_limit: 5,
};
const row: ActivityRequest = {
  id: 'sample-record',
  actor: quota.owner_id,
  method: 'GET',
  route: '/api/v1/agents/{id}/history',
  at: '2026-04-07T06:00:00Z',
  recorded_at: '2026-04-07T06:01:00Z',
  action: 'read',
  outcome: { status: 'succeeded' },
  http_status: 200,
  duration_ms: 0,
};

function setup() {
  const client = operatorClient();
  client.admin.readOwnerSandboxQuota.mockResolvedValue(quota);
  client.admin.listOwnerRequests.mockResolvedValue({ items: [row], next: null });
  return {
    client,
    owner: quota.owner_id,
    ownerLabel: 'Alex',
    capabilities: ['read_activity_log', 'configure_platform'] as const,
  };
}

const button = (name: string) => screen.getByRole('button', { name });

it('loads only authorized data and drops open edits when permissions are revoked', async () => {
  const props = setup();
  const { admin } = props.client;
  const view = render(<OwnerOperations {...props} capabilities={[]} />);
  expect(admin.readOwnerSandboxQuota).not.toHaveBeenCalled();
  expect(admin.listOwnerRequests).not.toHaveBeenCalled();
  view.rerender(<OwnerOperations {...props} capabilities={['configure_platform']} />);
  expect(screen.getByRole('heading', { level: 3, name: 'Sandbox quota' })).toBeVisible();
  await userEvent.click(await screen.findByRole('button', { name: 'Set sandbox quota' }));
  expect(screen.getByRole('dialog')).toHaveTextContent('Alex');
  expect(admin.listOwnerRequests).not.toHaveBeenCalled();
  view.rerender(<OwnerOperations {...props} capabilities={['read_activity_log']} />);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Set sandbox quota' })).toBeNull();
  expect(screen.queryByRole('heading', { name: 'Sandbox quota' })).toBeNull();
  expect(await screen.findByText(row.route)).toBeVisible();
  view.rerender(
    <QueryIdentity value={{ epoch: 1, ready: false, canRead: () => false }}>
      <OwnerOperations {...props} />
    </QueryIdentity>,
  );
  expect(screen.queryByRole('table')).toBeNull();
  expect(admin.readOwnerSandboxQuota).toHaveBeenCalledOnce();
  expect(admin.listOwnerRequests).toHaveBeenCalledOnce();
});

it('keeps cursors per user, uses recorded time and distinguishes missing observations from zero', async () => {
  const props = setup();
  const { listOwnerRequests } = props.client.admin;
  listOwnerRequests
    .mockResolvedValueOnce({
      items: [row],
      next: 'older',
      coverage: {
        status: 'partial',
        scope: 'request_audit',
        retention_days: 9,
        policy_retained_from: row.at,
        effective_retention_verified: false,
        gaps: ['retention_boundary'],
      },
    })
    .mockResolvedValueOnce({
      items: [
        {
          ...row,
          method: 'private-method',
          route: '/api/v1/agents?private-data',
          duration_ms: undefined,
          outcome: { status: 'failed', code: 'outcome_unconfirmed' },
        },
      ],
      next: null,
    });
  render(<OwnerOperations {...props} />);
  expect(await screen.findByText('0 ms')).toBeVisible();
  expect(screen.getByText(/Partial coverage/)).toHaveTextContent('9 days');
  expect(screen.getByText(/14:01:00/)).toBeVisible();
  await userEvent.click(button('Next API requests'));
  expect(await screen.findAllByText('Unknown')).toHaveLength(4);
  expect(screen.queryByText(/private-/)).toBeNull();
  expect(listOwnerRequests).toHaveBeenLastCalledWith(
    props.owner,
    expect.objectContaining({ cursor: 'older', limit: 10 }),
  );
  await userEvent.click(button('Previous API requests'));
  expect(await screen.findByText(row.route)).toBeVisible();
  expect(listOwnerRequests).toHaveBeenLastCalledWith(
    props.owner,
    expect.objectContaining({ cursor: undefined }),
  );
});

it('cancels delayed reads and ignores responses after a rapid owner switch', async () => {
  const props = setup();
  const { admin } = props.client;
  let finish!: (value: OwnerSandboxQuota) => void;
  admin.readOwnerSandboxQuota
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    )
    .mockResolvedValueOnce({ ...quota, owner_id: 'next', effective_limit: 1 });
  admin.listOwnerRequests
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce({ items: [], next: null });
  const view = render(<OwnerOperations {...props} />);
  view.rerender(<OwnerOperations {...props} owner="next" />);
  expect(admin.readOwnerSandboxQuota.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  expect(admin.listOwnerRequests.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  expect(await screen.findByText('1 effective')).toBeVisible();
  await act(async () => finish(quota));
  expect(screen.queryByText('5 effective')).toBeNull();
  expect(screen.queryByText(row.route)).toBeNull();
});

it('validates the entered limit, requires confirmation, then restores the default using the new revision', async () => {
  const props = setup();
  const { changeOwnerSandboxQuota } = props.client.admin;
  changeOwnerSandboxQuota
    .mockResolvedValueOnce({ ...quota, revision: 4, effective_limit: 0, override_limit: 0 })
    .mockResolvedValueOnce({ ...quota, revision: 5, effective_limit: 10, override_limit: null });
  render(<OwnerOperations {...props} />);
  await userEvent.click(await screen.findByRole('button', { name: 'Set sandbox quota' }));
  const field = screen.getByRole('textbox', { name: 'New Sandbox limit' });
  await userEvent.clear(field);
  await userEvent.type(field, '65536');
  await userEvent.click(button('Review change'));
  expect(field).toHaveFocus();
  expect(field).toHaveAttribute('aria-invalid', 'true');
  await userEvent.clear(field);
  await userEvent.type(field, '0');
  await userEvent.click(button('Review change'));
  expect(screen.getByRole('dialog')).toHaveTextContent('This prevents new Sandboxes');
  expect(changeOwnerSandboxQuota).not.toHaveBeenCalled();
  await userEvent.click(button('Confirm change'));
  expect(await screen.findByText('0 effective')).toBeVisible();
  await userEvent.click(button('Reset default'));
  expect(within(screen.getByRole('dialog')).getByText(/platform default/)).toBeVisible();
  expect(changeOwnerSandboxQuota).toHaveBeenCalledOnce();
  await userEvent.click(button('Confirm change'));
  expect(await screen.findByText('10 effective')).toBeVisible();
  expect(screen.queryByText('Reset default')).toBeNull();
  expect(changeOwnerSandboxQuota.mock.calls.map(([body]) => body)).toEqual([
    { owner_id: props.owner, expected_revision: 3, limit: 0 },
    { owner_id: props.owner, expected_revision: 4, limit: null },
  ]);
});

it.each([409, 503])('checks the current limit without retrying a %i change', async (status) => {
  const props = setup();
  const { admin } = props.client;
  admin.changeOwnerSandboxQuota.mockRejectedValueOnce(new ApiError(status, 'private-detail'));
  render(<OwnerOperations {...props} />);
  await userEvent.click(await screen.findByText('Reset default'));
  await userEvent.click(button('Confirm change'));
  await userEvent.click(
    await within(screen.getByRole('dialog')).findByRole('button', { name: 'Check current limit' }),
  );
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(admin.readOwnerSandboxQuota).toHaveBeenCalledTimes(2);
  expect(admin.changeOwnerSandboxQuota).toHaveBeenCalledOnce();
  expect(screen.queryByText(/private-detail/)).toBeNull();
});

it('keeps the read-only recovery step after an uncertain result is dismissed', async () => {
  const props = setup();
  props.client.admin.changeOwnerSandboxQuota.mockRejectedValueOnce(new Error('Unknown'));
  render(<OwnerOperations {...props} />);
  await userEvent.click(await screen.findByText('Reset default'));
  await userEvent.click(button('Confirm change'));
  await userEvent.click(button('Cancel'));
  expect(screen.queryByRole('button', { name: 'Set sandbox quota' })).toBeNull();
  await userEvent.click(button('Check current limit'));
  expect(await screen.findByRole('button', { name: 'Set sandbox quota' })).toBeVisible();
  expect(props.client.admin.changeOwnerSandboxQuota).toHaveBeenCalledOnce();
});
