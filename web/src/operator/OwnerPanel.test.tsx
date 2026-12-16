import { ApiError, type UsageFilterOptions } from '@cma/client';
import { act, screen, waitFor, within } from '@testing-library/react';
import { expect, it } from 'vitest';
import { QueryIdentity } from '../data/queryIdentity';
import { renderWithQueryClient as render } from '../test/query';
import { OwnerPanel } from './OwnerPanel';
import { operatorClient } from './testFixtures';

const first = { value: 'first-subject', label: 'Sasha Gray' };
const next = { value: 'next-subject', label: 'Sam Rivera' };
const capabilities = ['read_all_sandboxes', 'read_activity_log', 'configure_platform'] as const;
const details = () => screen.queryByRole('region', { name: 'User details' });

it('requires directory access and loads only the permitted parts of a user account', async () => {
  const client = operatorClient();
  const { admin, adminUsageMetrics } = client;
  const props = { client, owner: first.value };
  adminUsageMetrics.options.mockResolvedValue({ items: [first], next: null });
  admin.listOwnerRequests.mockResolvedValue({ items: [], next: null });
  admin.readOwnerSandboxQuota.mockResolvedValue({
    owner_id: first.value,
    revision: 1,
    default_limit: 10,
    override_limit: null,
    effective_limit: 10,
  });
  const view = render(<OwnerPanel {...props} capabilities={['read_all_sandboxes']} />);
  view.rerender(
    <OwnerPanel {...props} capabilities={['configure_platform', 'read_activity_log']} />,
  );
  expect(details()).toBeNull();
  expect(adminUsageMetrics.options).not.toHaveBeenCalled();
  view.rerender(
    <OwnerPanel {...props} capabilities={['read_all_sandboxes', 'read_activity_log']} />,
  );
  await screen.findByText('No requests recorded on this page.');
  expect(admin.readOwnerSandboxQuota).not.toHaveBeenCalled();
  expect(admin.listOwnerRequests).toHaveBeenCalledOnce();
  view.rerender(
    <OwnerPanel {...props} capabilities={['read_all_sandboxes', 'configure_platform']} />,
  );
  await screen.findByText('10 effective');
  expect(screen.queryByRole('table', { name: 'API requests' })).toBeNull();
  expect(admin.listOwnerRequests).toHaveBeenCalledOnce();
  view.rerender(
    <QueryIdentity value={{ epoch: 1, ready: false, canRead: () => false }}>
      <OwnerPanel {...props} capabilities={capabilities} />
    </QueryIdentity>,
  );
  expect(details()).toBeNull();
  expect(screen.queryByText(first.label)).toBeNull();
});

it('ignores a late directory response when selecting another user', async () => {
  const client = operatorClient();
  const { admin, adminUsageMetrics } = client;
  let resolve!: (page: UsageFilterOptions) => void;
  adminUsageMetrics.options
    .mockImplementationOnce(
      () =>
        new Promise((finish) => {
          resolve = finish;
        }),
    )
    .mockResolvedValueOnce({ items: [next], next: null });
  admin.listOwnerRequests.mockResolvedValue({ items: [], next: null });
  admin.readOwnerSandboxQuota.mockResolvedValue({
    owner_id: next.value,
    revision: 1,
    default_limit: 10,
    override_limit: 2,
    effective_limit: 2,
  });
  const props = { client, capabilities };
  const view = render(<OwnerPanel {...props} owner={first.value} />);
  await waitFor(() =>
    expect(adminUsageMetrics.options).toHaveBeenCalledWith(
      expect.objectContaining({ kind: 'owner', selected: first.value, limit: 1 }),
    ),
  );
  view.rerender(<OwnerPanel {...props} owner={next.value} />);
  expect(adminUsageMetrics.options.mock.calls[0]![0].signal.aborted).toBe(true);
  await screen.findByText('2 effective');
  await act(async () => resolve({ items: [first], next: null }));
  expect(within(details()!).getByRole('heading', { name: next.label })).toBeVisible();
  expect(screen.queryByText(first.label)).toBeNull();
  expect(admin.listOwnerRequests).toHaveBeenCalledExactlyOnceWith(next.value, expect.anything());
  expect(admin.readOwnerSandboxQuota).toHaveBeenCalledExactlyOnceWith(
    next.value,
    expect.anything(),
  );
});

it.each(['missing', 'unsafe', 'denied'])(
  'does not load or expose a %s account',
  async (outcome) => {
    const client = operatorClient();
    const { admin, adminUsageMetrics } = client;
    if (outcome === 'denied') {
      adminUsageMetrics.options.mockRejectedValue(new ApiError(403, 'private detail'));
    } else {
      const item = outcome === 'missing' ? next : { ...first, label: `User (${first.value})` };
      adminUsageMetrics.options.mockResolvedValue({ items: [item], next: null });
    }
    render(<OwnerPanel client={client} owner={first.value} capabilities={capabilities} />);
    await screen.findByText('User unavailable. Select another user.');
    expect(details()).toBeNull();
    expect(document.body.textContent).not.toMatch(/first-subject|private detail|Sam Rivera/);
    expect(admin.listOwnerRequests).not.toHaveBeenCalled();
    expect(admin.readOwnerSandboxQuota).not.toHaveBeenCalled();
  },
);
