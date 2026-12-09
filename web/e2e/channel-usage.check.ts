import { test, expect } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

test('LOCAL channel history retains manual origin and drafts while current authority controls private binding details', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, owner: 'local-owner' };
  await boundary.route(page, baseURL!);
  await page.route('**/auth/connections/check', (route) =>
    route.fulfill({
      json: { owner: 'local-owner', ready: true, checked_at: localTime, services: [] },
    }),
  );
  let detached = false;
  let manager = true;
  const agentId = 'agt_contract';
  const agentTitle = 'Channel review';
  const organization = 'org_review';
  const inventoryPath = `/organizations/${organization}/agents`;
  const channelUsage = () => ({
    active: !detached,
    has_history: true,
    first_used_at: detached ? localTime : null,
    last_used_at: detached ? localTime : null,
  });
  const binding = {
    binding_id: 'binding-review',
    bridge_id: 'bridge-review',
    partition_id: 'private-partition',
    generation: 1,
    previous_binding_id: null,
    attached_at: localTime,
    first_used_at: null,
    last_used_at: null,
  };
  const used = { ...binding, first_used_at: localTime, last_used_at: localTime };
  const event = (revision: number) => ({
    revision,
    actor: { kind: 'human', subject: 'local-manager' },
    at: localTime,
    detached_at: revision === 3 ? localTime : null,
    reason: revision === 1 ? 'attachment' : revision === 2 ? 'accepted_command' : 'detachment',
    change: {
      kind: revision === 1 ? 'attach' : revision === 2 ? 'use' : 'detach',
      binding_id: binding.binding_id,
    },
    before: revision === 1 ? [] : [revision === 2 ? binding : used],
    after: revision === 3 ? [] : [revision === 1 ? binding : used],
  });
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        owner: { kind: 'organization', organization_id: organization },
        capabilities: [
          'view_details',
          'view_history',
          'interact',
          ...(manager ? ['manage_bridge'] : []),
        ],
        revalidate_at: null,
        policy_revision: manager ? 1 : 2,
      },
    }),
  );
  await page.route('**/api/v1/organizations', (route) =>
    route.fulfill({
      json: { items: [{ id: organization, display_name: 'Review', role: 'member' }] },
    }),
  );
  await page.route(`**/api/v1/agents/${agentId}`, (route) =>
    route.fulfill({
      json: {
        access: 'shared',
        id: agentId,
        title: agentTitle,
        status: 'ready',
        created_at: localTime,
        updated_at: localTime,
      },
    }),
  );
  await page.route('**/api/v1/agents/provenance?*', (route) => {
    const { searchParams } = new URL(route.request().url());
    expect(searchParams.get('organization')).toBe(organization);
    const active = searchParams.get('channel_active');
    const matches = active === null || active === String(!detached);
    return route.fulfill({
      json: {
        items: matches
          ? [
              {
                agent_id: agentId,
                title: agentTitle,
                status: 'ready',
                created_at: localTime,
                updated_at: localTime,
                creation_origin: 'manual',
                channel_usage: channelUsage(),
              },
            ]
          : [],
      },
    });
  });
  const incarnation = 'a'.repeat(64);
  await page.route(`**/api/v2/agents/${agentId}/events/head`, (route) =>
    route.fulfill({
      json: {
        object: 'cma.agent.event_head',
        schema_version: 1,
        agent_id: agentId,
        incarnation,
        through_cursor: `ag1.${incarnation}.0`,
        active_turn: null,
      },
    }),
  );
  await page.route('**/api/v1/agents/agt_contract/provenance', (route) =>
    route.fulfill({
      json: {
        agent_id: 'agt_contract',
        creation_origin: 'manual',
        created_at: localTime,
      },
    }),
  );
  await page.route('**/api/v1/agents/agt_contract/channel-usage**', (route) => {
    const url = new URL(route.request().url());
    if (url.pathname.endsWith('/history')) {
      if (!manager)
        return route.fulfill({
          status: 403,
          json: { code: 'resource_forbidden', detail: 'Management access removed' },
        });
      const revision = Number(url.searchParams.get('cursor') ?? 0) + 1;
      return route.fulfill({
        json: {
          agent_id: 'agt_contract',
          items: [event(revision)],
          ...(revision < 3 ? { next: String(revision) } : {}),
        },
      });
    }
    return route.fulfill({
      json: {
        agent_id: 'agt_contract',
        channel_usage: channelUsage(),
        ...(manager ? { bindings: detached ? [] : [binding] } : {}),
      },
    });
  });
  const inventory = page.locator('.agent-inventory');
  const agentLink = inventory.getByRole('link', { name: agentTitle, exact: true });
  async function selectChannelFilter(active: boolean, label: string) {
    await inventory.getByRole('button', { name: 'Channel activity', exact: true }).click();
    const filteredRead = page.waitForResponse((response) => {
      const { pathname, searchParams } = new URL(response.url());
      return (
        pathname === '/api/v1/agents/provenance' &&
        searchParams.get('channel_active') === String(active)
      );
    });
    await page.getByRole('option', { name: label, exact: true }).click();
    const response = await filteredRead;
    expect(response.ok()).toBe(true);
    if (!active) expect(new URL(response.url()).searchParams.get('channel_history')).toBe('true');
    await expect(agentLink).toBeVisible();
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(inventoryPath);
  await selectChannelFilter(true, 'Currently linked to a channel');
  await expect(inventory.getByText('Linked to a channel', { exact: true })).toBeVisible();
  await agentLink.click();
  const composer = page.getByRole('textbox', { name: 'Message' });
  await composer.fill('Keep this draft while checking channel history');
  const node = await composer.elementHandle();
  await page.getByRole('button', { name: 'Show Agent details', exact: true }).click();
  const details = page.getByRole('complementary', { name: 'Agent details', exact: true });
  await expect(details.getByText('Linked to a channel', { exact: true })).toBeVisible();
  await details.getByRole('button', { name: 'Channel history', exact: true }).click();
  const modal = page.getByRole('dialog', { name: 'Channel history' });
  await expect(modal.getByRole('heading', { name: 'Channel attached' })).toBeVisible();
  await modal.getByText('Binding changes for event 1').click();
  await expect(modal.getByText('binding-review', { exact: true })).toBeVisible();
  await expect(modal.getByText('None recorded')).toHaveCount(2);
  await expect(modal.getByText('private-partition')).toHaveCount(0);
  await modal.getByRole('button', { name: 'Next channel events' }).click();
  await expect(modal.getByRole('heading', { name: 'Channel message accepted' })).toBeVisible();
  await modal.getByRole('button', { name: 'Next channel events' }).click();
  await expect(modal.getByRole('heading', { name: 'Channel detached' })).toBeVisible();
  const modalNode = await modal.elementHandle();
  const refreshedPage = page.waitForResponse((response) => {
    const { pathname, searchParams } = new URL(response.url());
    return (
      pathname === `/api/v1/agents/${agentId}/channel-usage/history` &&
      searchParams.get('cursor') === '2'
    );
  });
  await modal.getByRole('button', { name: 'Refresh channel history' }).click();
  expect((await refreshedPage).ok()).toBe(true);
  await expect(modal.getByRole('heading', { name: 'Channel detached' })).toBeVisible();
  expect(await modal.evaluate((element, previous) => element === previous, modalNode)).toBe(true);
  await modal.getByText('Binding changes for event 3').click();
  await expect(modal.getByText('binding-review', { exact: true })).toBeVisible();
  await expect(modal.getByRole('button', { name: 'Next channel events' })).toBeDisabled();
  for (const theme of ['light', 'dark']) {
    await page.evaluate((value) => {
      document.body.toggleAttribute('data-ds-dark-theme', value === 'dark');
      document.documentElement.style.colorScheme = value;
    }, theme);
    for (const width of [1440, 390, 320]) {
      await page.setViewportSize({ width, height: 1000 });
      await expect
        .poll(() =>
          modal.evaluate((element) =>
            [...element.querySelectorAll('button,dd')].every((item) => {
              const rect = item.getBoundingClientRect();
              return rect.left >= 0 && rect.right <= innerWidth + 1;
            }),
          ),
        )
        .toBe(true);
      await page.screenshot({
        path: info.outputPath(`channel-history-${theme}-${width}.png`),
        fullPage: true,
        animations: 'disabled',
      });
    }
  }
  manager = false;
  await modal.getByRole('button', { name: 'Refresh channel history' }).click();
  await expect(modal.getByText('Current access does not allow channel history.')).toBeVisible();
  await expect(modal.getByText('binding-review', { exact: true })).toHaveCount(0);
  await modal.getByRole('button', { name: 'Close', exact: true }).click();
  expect(await composer.evaluate((element, previous) => element === previous, node)).toBe(true);
  await expect(composer).toHaveValue('Keep this draft while checking channel history');
  detached = true;
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await page.setViewportSize({ width: 1440, height: 1000 });
  await expect(details.getByText(/Previously linked to a channel/)).toBeVisible();
  await expect(details.getByRole('button', { name: 'Channel history', exact: true })).toHaveCount(
    0,
  );
  await expect(details.getByText('Created manually', { exact: true })).toBeVisible();
  await page.goto(inventoryPath);
  await selectChannelFilter(false, 'Previously linked, now detached');
  await expect(
    inventory.getByText('Previously linked to a channel', { exact: true }),
  ).toBeVisible();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});
