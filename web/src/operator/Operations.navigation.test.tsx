import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it } from 'vitest';
import { renderPageWithQueryClient as render } from '../test/query';
import { needsNavigationConfirmation } from '../routing/navigationGuard';
import { parseEffectiveConfig } from '../api-client/admin/effective-config';
import { configSnapshot } from '../api-client/tests/effective-config.fixture';
import { Operations } from './Operations';
import { settingsItemHref } from './settingsSections';
import { operatorClient, settings } from './testFixtures';

afterEach(() => window.history.replaceState(null, '', '/'));

it('clears a Settings deep link when clicking Sandboxes & Usage (#5972)', async () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-cloud_metering');
  const actor = userEvent.setup();
  const client = operatorClient();
  client.admin.readEffectiveConfig.mockResolvedValue(
    parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
  );
  render(
    <Operations client={client} capabilities={['configure_platform', 'read_all_sandboxes']} />,
  );
  const label = 'Sandboxes & Usage';
  await actor.click(screen.getByRole('tab', { name: label }));
  expect(screen.getByRole('tab', { name: label, selected: true })).toBeVisible();
  expect(window.location.search).toBe('');
  expect(window.location.hash).toBe('');
});

it.each([
  ['warm_pools', 'Warm Pools', 'warm-pools'],
  ['effective_config', 'Service Configuration and Spend', 'service-configuration'],
])('redirects the old %s tab without adding a history entry', async (old, label, section) => {
  window.history.replaceState(null, '', '/operations?tab=' + old + '&owner=example');
  const entries = window.history.length;
  render(<Operations client={operatorClient()} capabilities={['configure_platform']} />);
  expect(await screen.findByRole('link', { name: label, current: 'page' })).toBeVisible();
  expect(screen.getByRole('heading', { level: 2, name: label })).toBeVisible();
  expect(window.location.search).toContain('section=' + section);
  expect(window.location.search).toContain('owner=example');
  expect(window.history.length).toBe(entries);
  expect(screen.getByRole('tab', { name: 'Platform Settings', selected: true })).toBeVisible();
});

it('keeps native Settings anchors and restores clean tabs through back/forward (#5972)', async () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-platform_period');
  const actor = userEvent.setup();
  render(
    <Operations
      client={operatorClient()}
      capabilities={['configure_platform', 'read_all_sandboxes']}
    />,
  );
  const entries = window.history.length;
  const overview = await screen.findByRole('navigation', { name: 'Settings overview' });
  await actor.click(within(overview).getByRole('button', { name: 'Settings overview' }));
  const index = await screen.findByRole('dialog', { name: 'Settings overview' });
  await actor.click(within(index).getByRole('link', { name: 'Cloud Metering' }));
  await waitFor(() => expect(window.location.hash).toBe('#setting-cloud_metering'));
  expect(window.location.search).toBe('?tab=settings');
  expect(window.history.length).toBe(entries + 1);
  await actor.click(screen.getByRole('tab', { name: 'Sandboxes & Usage' }));
  expect(window.location.search + window.location.hash).toBe('');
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
  expect(screen.getByRole('tab', { name: 'Platform Settings', selected: true })).toBeVisible();
  await act(async () => {
    const navigated = new Promise((resolve) =>
      window.addEventListener('popstate', resolve, { once: true }),
    );
    window.history.forward();
    await navigated;
  });
  expect(window.location.search + window.location.hash).toBe('');
  expect(screen.getByRole('tab', { name: 'Sandboxes & Usage', selected: true })).toBeVisible();
});

it('opens the owning section of an old settings anchor and names the source of revision zero', async () => {
  window.history.replaceState(null, '', '/operations?tab=settings#setting-visitor_sandboxes');
  const client = operatorClient();
  const initial = await client.admin.readSettings({});
  client.admin.readSettings.mockResolvedValue({ ...initial, revision: 0 });
  render(<Operations client={client} capabilities={['configure_platform']} />);
  expect(
    await screen.findByRole('link', { name: 'Sandbox Limits', current: 'page' }),
  ).toBeVisible();
  expect(await screen.findByText('Agent Manager initial settings')).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Visitor Sandboxes' })).toHaveFocus();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

const cardTitles = () =>
  screen.getAllByRole('heading', { level: 3 }).map(({ textContent }) => textContent);

it('lists the items of the current section only and shows a selected panel alone', async () => {
  window.history.replaceState(
    null,
    '',
    '/operations?tab=settings&section=feature-switches&item=runtime-switches',
  );
  render(<Operations client={operatorClient()} capabilities={['configure_platform']} />);
  const nav = await screen.findByRole('navigation', { name: 'Platform settings sections' });
  expect(within(nav).getAllByRole('link', { current: 'page' })).toEqual([
    within(nav).getByRole('link', { name: 'Runtime Switches' }),
  ]);
  const items = within(nav).getByRole('list', { name: 'Feature Switches' });
  expect(
    within(items)
      .getAllByRole('link')
      .map(({ textContent }) => textContent),
  ).toEqual([
    'Measured Usage',
    'Triggers',
    'Trigger Orchestration',
    'Marketplace',
    'Runtime Switches',
  ]);
  expect(within(nav).queryByRole('link', { name: 'Automatic Pause' })).toBeNull();
  expect(
    await screen.findByRole('heading', { name: 'Agent Manager runtime switches' }),
  ).toBeVisible();
  // The settings cards stay mounted, hidden, so the page keeps its one draft.
  const card = await screen.findByRole('heading', { name: 'Measured usage', hidden: true });
  expect(card).not.toBeVisible();
  expect(screen.queryByRole('heading', { name: 'Feature Switches' })).toBeNull();
  expect(screen.queryByRole('heading', { level: 3 })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save settings' })).toBeNull();
});

it('shows one setting card per item and keeps one draft without a prompt between items', async () => {
  window.history.replaceState(
    null,
    '',
    '/operations?tab=settings&section=sandbox-limits&item=visitor_sandboxes',
  );
  const actor = userEvent.setup();
  const client = operatorClient();
  render(<Operations client={client} capabilities={['configure_platform']} />);
  await actor.click(await screen.findByRole('button', { name: 'Edit Visitor Sandboxes' }));
  expect(cardTitles()).toEqual(['Visitor Sandboxes']);
  const sectionLink = screen.getByRole('link', { name: 'Sandbox Limits' });
  expect(screen.getByRole('heading', { level: 2, name: sectionLink.textContent! })).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Settings overview' })).toBeNull();
  const field = screen.getByLabelText('Visitor Sandboxes', { selector: 'input' });
  fireEvent.change(field, { target: { value: '3' } });

  const next = settingsItemHref('auto_pause', window.location);
  expect(needsNavigationConfirmation({ url: next, state: null })).toBe(false);
  expect(needsNavigationConfirmation({ url: '/docs', state: null })).toBe(true);
  act(() => {
    window.history.pushState(null, '', next);
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(
    await screen.findByRole('link', { name: 'Automatic Pause', current: 'page' }),
  ).toBeVisible();
  expect(cardTitles()).toEqual(['Automatic pause', 'Idle Sandbox operations']);
  const notice = 'Unsaved changes in Visitor Sandboxes will also be saved.';
  expect(screen.getByText(notice)).toBeVisible();

  await actor.click(screen.getByRole('button', { name: 'Save settings' }));
  await screen.findByText('Settings saved at revision 5.');
  expect(client.admin.replaceSettings).toHaveBeenCalledWith(
    {
      expected_revision: 4,
      settings: { ...settings, limits: { ...settings.limits, visitor_max_sandboxes: 3 } },
    },
    { signal: expect.any(AbortSignal) },
  );
  expect(field).toHaveValue(3);
});
