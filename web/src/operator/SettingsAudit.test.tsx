import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { PlatformSettings } from './PlatformSettings';
import { operatorClient, stored } from './testFixtures';

const change = {
  actor_reference: 'actor-example',
  actor_name: 'Test administrator',
  at: '2026-02-03T00:00:00Z',
  revision: 3,
};

it('lists all committed settings before editing and shows attribution on the changed card only', async () => {
  const client = operatorClient();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    setting_changes: { agent_log_retention: change },
  });
  render(<PlatformSettings client={client} canReadAudit />);
  const overview = await screen.findByRole('navigation', { name: 'Settings overview' });
  const trigger = within(overview).getByRole('button', { name: 'Settings overview' });
  await userEvent.click(trigger);
  const savedValues = await screen.findByRole('dialog', { name: 'Settings overview' });
  expect(within(savedValues).getAllByRole('link')).toHaveLength(19);
  await userEvent.keyboard('{Escape}');
  const card = screen.getByRole('region', { name: 'Agent log retention' });
  expect(within(card).getByText(/Last changed by Test administrator/)).toBeVisible();
  expect(card.querySelector('time')).toHaveAttribute('datetime', change.at);
  expect(
    within(screen.getByRole('region', { name: 'Visitor Sandboxes' })).getByText(
      'Last change not recorded',
    ),
  ).toBeVisible();
  expect(within(card).queryByRole('spinbutton')).toBeNull();
  await userEvent.click(within(card).getByRole('button', { name: 'Edit Agent log retention' }));
  const input = within(card).getByRole('spinbutton');
  await userEvent.clear(input);
  await userEvent.type(input, '42');
  await userEvent.click(trigger);
  const saved = await screen.findByRole('dialog', { name: 'Settings overview' });
  expect(within(saved).getByText('30 days')).toBeVisible();
  expect(within(card).getByText('30 days')).toBeVisible();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
  expect(client.admin.listActivity).not.toHaveBeenCalled();
});

it('withholds attribution without the activity capability and shows read-only pins', async () => {
  const client = operatorClient();
  client.admin.readSettings.mockResolvedValue({
    ...stored,
    setting_changes: { sandbox_profile: change },
  });
  render(<PlatformSettings client={client} />);
  const card = await screen.findByRole('region', { name: 'Default Sandbox Profile' });
  expect(within(card).getByText('sbp_default · revision 1')).toBeVisible();
  expect(within(card).getByText('Last change requires activity-log permission.')).toBeVisible();
  expect(within(card).queryByRole('button')).toBeNull();
  expect(screen.queryByText(/Test administrator/)).toBeNull();
});

it('uses saved attribution for each edited setting and preserves earlier attribution', async () => {
  const user = userEvent.setup();
  const client = operatorClient();
  const retentionChange = { ...change, revision: 5 };
  const visitorChange = {
    actor_reference: 'actor-second',
    actor_name: 'Second administrator',
    at: '2026-02-04T00:00:00Z',
    revision: 6,
  };
  const retentionSettings = {
    ...stored.settings,
    retention: { ...stored.settings.retention, agent_log_days: 42 },
  };
  const visitorSettings = {
    ...retentionSettings,
    limits: { ...retentionSettings.limits, visitor_max_sandboxes: 2 },
  };
  client.admin.replaceSettings
    .mockResolvedValueOnce({
      settings: retentionSettings,
      revision: 5,
      setting_changes: { agent_log_retention: retentionChange },
    })
    .mockResolvedValueOnce({
      settings: visitorSettings,
      revision: 6,
      setting_changes: { agent_log_retention: retentionChange, visitor_sandboxes: visitorChange },
    });
  render(<PlatformSettings client={client} canReadAudit />);

  const retention = await screen.findByRole('region', { name: 'Agent log retention' });
  const visitor = screen.getByRole('region', { name: 'Visitor Sandboxes' });
  const idle = screen.getByRole('region', { name: 'Idle threshold' });
  const save = screen.getByRole('button', { name: 'Save settings' });

  await user.click(within(retention).getByRole('button', { name: 'Edit Agent log retention' }));
  const days = within(retention).getByRole('spinbutton');
  await user.clear(days);
  await user.type(days, '42');
  await user.click(save);

  expect(await within(retention).findByText('42 days')).toBeVisible();
  expect(within(retention).getByText(/Last changed by Test administrator/)).toBeVisible();
  expect(retention.querySelector('time')).toHaveAttribute('datetime', retentionChange.at);
  expect(within(visitor).getByText('Last change not recorded')).toBeVisible();

  await user.click(within(visitor).getByRole('button', { name: 'Edit Visitor Sandboxes' }));
  const limit = within(visitor).getByRole('spinbutton');
  await user.clear(limit);
  await user.type(limit, '2');
  await user.click(save);

  expect(await within(visitor).findByText(/Last changed by Second administrator/)).toBeVisible();
  expect(visitor.querySelector('time')).toHaveAttribute('datetime', visitorChange.at);
  expect(within(retention).getByText(/Last changed by Test administrator/)).toBeVisible();
  expect(retention.querySelector('time')).toHaveAttribute('datetime', retentionChange.at);
  expect(within(idle).getByText('Last change not recorded')).toBeVisible();
  expect(client.admin.replaceSettings).toHaveBeenNthCalledWith(
    1,
    { expected_revision: stored.revision, settings: retentionSettings },
    { signal: expect.any(AbortSignal) },
  );
  expect(client.admin.replaceSettings).toHaveBeenNthCalledWith(
    2,
    { expected_revision: 5, settings: visitorSettings },
    { signal: expect.any(AbortSignal) },
  );
});
