import { act, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it } from 'vitest';
import { renderWithQueryClient as render } from '../test/query';
import { parseEffectiveConfig } from '../api-client/admin/effective-config';
import { configSnapshot } from '../api-client/tests/effective-config.fixture';
import { Operations } from './Operations';
import { operatorClient } from './testFixtures';

afterEach(() => window.history.replaceState(null, '', '/'));

it.each([['Activity', 'activity']])(
  'clears a Settings deep link when clicking %s (#5972)',
  async (label, tab) => {
    window.history.replaceState(null, '', '/operations?tab=settings#setting-cloud_metering');
    const actor = userEvent.setup();
    const client = operatorClient();
    client.admin.readEffectiveConfig.mockResolvedValue(
      parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
    );
    render(
      <Operations client={client} capabilities={['configure_platform', 'read_activity_log']} />,
    );
    await actor.click(screen.getByRole('tab', { name: label }));
    expect(screen.getByRole('tab', { name: label, selected: true })).toBeVisible();
    expect(window.location.search).toBe(`?tab=${tab}`);
    expect(window.location.hash).toBe('');
  },
);

it.each([
  ['warm_pools', 'Warm pools', 'warm-pools'],
  ['effective_config', 'Service configuration and spend', 'service-configuration'],
])('redirects the old %s tab without adding a history entry', async (old, label, section) => {
  window.history.replaceState(null, '', '/operations?tab=' + old + '&owner=example');
  const entries = window.history.length;
  render(<Operations client={operatorClient()} capabilities={['configure_platform']} />);
  expect(await screen.findByRole('link', { name: label, current: 'page' })).toBeVisible();
  expect(window.location.search).toContain('section=' + section);
  expect(window.location.search).toContain('owner=example');
  expect(window.history.length).toBe(entries);
  expect(screen.getByRole('tab', { name: 'Platform settings', selected: true })).toBeVisible();
});

it('keeps native Settings anchors and restores clean tabs through back/forward (#5972)', async () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-platform_period');
  const actor = userEvent.setup();
  render(
    <Operations
      client={operatorClient()}
      capabilities={['configure_platform', 'read_activity_log']}
    />,
  );
  const entries = window.history.length;
  await actor.click(await screen.findByRole('link', { name: 'Cloud metering' }));
  await waitFor(() => expect(window.location.hash).toBe('#setting-cloud_metering'));
  expect(window.location.search).toBe('?tab=settings');
  expect(window.history.length).toBe(entries + 1);
  await actor.click(screen.getByRole('tab', { name: 'Activity' }));
  expect(window.location.search + window.location.hash).toBe('?tab=activity');
  expect(window.history.length).toBe(entries + 1);

  await act(async () => {
    const navigated = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.back();
    await navigated;
  });
  expect(window.location.search + window.location.hash).toBe(
    '?tab=settings#setting-platform_period',
  );
  expect(screen.getByRole('tab', { name: 'Platform settings', selected: true })).toBeVisible();
  await act(async () => {
    const navigated = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.forward();
    await navigated;
  });
  expect(window.location.search + window.location.hash).toBe('?tab=activity');
  expect(screen.getByRole('tab', { name: 'Activity', selected: true })).toBeVisible();
});

it('opens the owning section of an old settings anchor and names the source of revision zero', async () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-visitor_sandboxes');
  const client = operatorClient();
  const initial = await client.admin.readSettings({});
  client.admin.readSettings.mockResolvedValue({ ...initial, revision: 0 });
  render(<Operations client={client} capabilities={['configure_platform']} />);
  expect(
    await screen.findByRole('link', { name: 'Sandbox limits', current: 'page' }),
  ).toBeVisible();
  expect(await screen.findByText('Agent Manager initial settings')).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Visitor Sandboxes' })).toHaveFocus();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});
