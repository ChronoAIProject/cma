import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import {
  clickUsagePopoverTrigger,
  LocalUsageFilterOptions,
  filterOwners,
  openUsageOwnerChoices,
} from './usage-filter-options.fixture';

test('Operations shows activity and quota for users without Sandboxes across empty and failed reports', async ({
  page,
  baseURL,
}) => {
  const shell = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  const options = new LocalUsageFilterOptions();
  const first = { value: 'directory-first', name: 'Sasha Gray', hint: '' };
  const next = { value: 'directory-next', name: 'Sam Rivera', hint: '' };
  options.users.push(first, next);
  metrics.presentationRows = [];
  await shell.route(page, baseURL!);
  await metrics.session(page, [
    'use_own_sandboxes',
    'read_all_sandboxes',
    'read_activity_log',
    'configure_platform',
  ]);
  await metrics.route(page);
  await options.route(page);
  const quotas: string[] = [];
  const activity: string[] = [];
  await page.route('**/api/v1/admin/settings/sandbox-quotas/lookup', (route) => {
    const { owner_id } = route.request().postDataJSON() as { owner_id: string };
    quotas.push(owner_id);
    const limit = owner_id === first.value ? 4 : 7;
    return route.fulfill({
      json: {
        owner_id,
        revision: 1,
        default_limit: 10,
        override_limit: limit,
        effective_limit: limit,
      },
    });
  });
  await page.route('**/api/v1/admin/activity?**', (route) => {
    const actor = new URL(route.request().url()).searchParams.get('actor')!;
    activity.push(actor);
    return route.fulfill({
      json: {
        items: [
          {
            actor,
            id: 'sample-request',
            at: '2026-04-07T06:00:00Z',
            method: 'GET',
            route: actor === first.value ? '/api/v1/profiles' : '/api/v1/settings',
            http_status: 200,
            action: 'read',
            outcome: { status: 'succeeded' },
          },
        ],
        next: null,
      },
    });
  });
  await page.goto('/operations?tab=sandboxes');
  const details = page.getByRole('region', { name: 'User details' });
  const choices = await openUsageOwnerChoices(page);
  await page.getByRole('textbox', { name: 'Search user choices' }).fill('Sasha');
  await choices.getByRole('menuitemradio', { name: first.name }).click();
  await expect(details.getByRole('heading', { name: first.name })).toBeVisible();
  await expect(details).toContainText('4 effective');
  await expect(details).toContainText('/api/v1/profiles');
  await expect(page.getByText('No Sandboxes match this selection.')).toBeVisible();
  expect(metrics.creates.at(-1)?.input.filters?.owner).toBe(first.value);
  const more = page.getByRole('button', { name: 'More filters' });
  if (await more.isVisible()) await more.click();
  await clickUsagePopoverTrigger(page.getByRole('button', { name: 'Sandbox: All Sandboxes' }));
  await expect(page.getByText('No matching sandbox choices.')).toBeVisible();
  await page.keyboard.press('Escape');

  metrics.failure = 503;
  await clickUsagePopoverTrigger(page.getByRole('button', { name: `User: ${first.name}` }));
  await choices.getByRole('menuitemradio', { name: next.name }).click();
  await expect(details.getByRole('heading', { name: next.name })).toBeVisible();
  await expect(details).toContainText('7 effective');
  await expect(details).toContainText('/api/v1/settings');
  await expect(page.getByText('Retrying usage automatically…')).toBeVisible();
  await expect(page.getByText('Usage reporting is unavailable', { exact: true })).toBeVisible({
    timeout: 12_000,
  });
  await expect(details).toContainText('7 effective');
  await expect(details).toContainText('/api/v1/settings');
  await expect(details).not.toContainText('4 effective');
  await expect(details).not.toContainText('/api/v1/profiles');
  await expect(page.locator('body')).not.toContainText(
    /directory-first|directory-next|sample-request/,
  );
  expect(quotas).toEqual([first.value, next.value]);
  expect(activity).toEqual([first.value, next.value]);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(details).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'User: Everyone' })).toBeVisible();
  expect(shell.errors).toEqual([]);
  expect(shell.unexpected).toEqual([]);
});

for (const [width, height] of [
  [1440, 900],
  [390, 844],
] as const) {
  for (const theme of ['light', 'dark']) {
    test(`Operations keeps inventory global and user actions scoped at ${width} ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height });
      const shell = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      await shell.route(page, baseURL!);
      await metrics.session(page, [
        'use_own_sandboxes',
        'read_all_sandboxes',
        'read_activity_log',
        'configure_platform',
      ]);
      await metrics.route(page);
      const options = new LocalUsageFilterOptions();
      await options.route(page);
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const owner = filterOwners[0]!.value;
      const writes: unknown[] = [];
      let calls = 0;
      let requests = 0;
      let quota = 0;
      page.on('request', (request) => {
        if (new URL(request.url()).pathname === '/api/v1/admin/sandboxes/overview') calls++;
      });
      await page.route('**/api/v1/admin/settings/sandbox-quotas**', (route) => {
        const body = route.request().postDataJSON() as { owner_id: string; limit?: number };
        expect(body.owner_id).toBe(owner);
        if (route.request().method() === 'PUT') writes.push(body);
        else quota++;
        return route.fulfill({
          json: {
            owner_id: owner,
            revision: writes.length,
            default_limit: 10,
            override_limit: body.limit ?? null,
            effective_limit: body.limit ?? 10,
          },
        });
      });
      await page.route('**/api/v1/admin/activity?**', (route) => {
        const q = new URL(route.request().url()).searchParams;
        expect(q.get('actor')).toBe(owner);
        expect(q.get('view')).toBe('requests');
        requests++;
        return route.fulfill({
          json: {
            items: Array.from({ length: 10 }, (_, i) => ({
              id: 'sample-' + i,
              actor: owner,
              at: new Date(Date.UTC(2026, 8, 5, 8, 12 - i)).toISOString(),
              method: 'GET',
              route: q.has('cursor') ? '/api/v1/workspaces' : '/api/v1/sandboxes',
              http_status: 200,
              duration_ms: 23 + i,
              action: 'read',
              outcome: { status: 'succeeded' },
            })),
            next: q.has('cursor') ? null : 'next-page',
          },
        });
      });
      const button = (name: string) => page.getByRole('button', { name, exact: true });
      const screenshot = async (name: string) => {
        await page.locator('.operator-scroll').evaluate((element) => element.scrollTo(0, 0));
        await page.screenshot({ path: info.outputPath(name + '.png'), animations: 'disabled' });
        expect(
          await page.locator('.operator-scroll').evaluate((e) => e.scrollWidth - e.clientWidth),
        ).toBeLessThanOrEqual(1);
      };
      await page.goto('/operations?tab=sandboxes');
      const counts = page.getByLabel('Current Sandbox counts');
      await expect(counts).toContainText('Running12');
      await expect(counts).toContainText('Total20');
      await expect(button('Research Sandbox')).toBeVisible();
      await expect(
        page.getByRole('tablist', { name: 'Operations views' }).getByRole('tab'),
      ).toHaveCount(2);
      await expect(page.getByRole('tab', { name: 'Activity', exact: true })).toHaveCount(0);
      await expect(page.getByRole('button', { name: /Apply.*filters/i })).toHaveCount(0);
      await expect(button('Runtime details for Research Sandbox')).toHaveCount(0);
      await screenshot('overview');
      const scroll = page.locator('.operator-scroll');
      const geometry = () =>
        scroll.evaluate((el) => ({
          y: el.scrollTop,
          height: el.scrollHeight,
          table: el.querySelector('table')?.getBoundingClientRect().top,
          chart: el
            .querySelector('[aria-label="Allocation comparison chart"]')
            ?.getBoundingClientRect().top,
        }));
      const more = button('Details for Research Sandbox');
      await more.evaluate((el) => el.scrollIntoView({ block: 'center' }));
      const before = await geometry();
      await more.click();
      await expect(button('Runtime details for Research Sandbox')).toBeVisible();
      expect(await geometry()).toEqual(before);
      await page.keyboard.press('Escape');
      await expect(button('Runtime details for Research Sandbox')).toHaveCount(0);
      expect(await geometry()).toEqual(before);
      await page.getByRole('tab', { name: 'Resource usage' }).click();
      const how = button('How this is calculated');
      await how.evaluate((el) => el.scrollIntoView({ block: 'center' }));
      const resources = await geometry();
      await how.click();
      const explanation = page.getByRole('dialog', { name: 'How this is calculated' });
      await expect(explanation).toBeVisible();
      expect(await geometry()).toEqual(resources);
      await button('Close calculation').click();
      await expect(explanation).toHaveCount(0);
      expect(await geometry()).toEqual(resources);
      await page.getByRole('tab', { name: 'Sandboxes', exact: true }).click();
      expect([requests, quota]).toEqual([0, 0]);
      const choices = await openUsageOwnerChoices(page);
      await choices
        .getByRole('menuitemradio', { name: /Alex Chen/ })
        .first()
        .click();
      await expect(button('Set sandbox quota')).toBeVisible();
      const table = page.getByRole('table', { name: 'API requests' });
      await expect(table).toContainText('/api/v1/sandboxes');
      await screenshot('owner');
      await expect(counts).toContainText('Running12');
      expect([calls, requests, quota]).toEqual([1, 1, 1]);
      await page.locator('.operator-scroll').evaluate((element) => element.scrollTo(0, 420));
      await expect(counts).toBeInViewport({ ratio: 1 });
      await button('Next API requests').click();
      await expect(table).toContainText('/api/v1/workspaces');
      await button('Set sandbox quota').click();
      await page.getByLabel('New Sandbox limit').fill('0');
      await button('Review change').click();
      expect(writes).toHaveLength(0);
      await button('Confirm change').click();
      await expect(page.getByText('0 effective', { exact: true })).toBeVisible();
      expect(writes).toEqual([{ owner_id: owner, expected_revision: 0, limit: 0 }]);
      await button('Clear filters').click();
      await expect(table).toHaveCount(0);
      await expect(button('Set sandbox quota')).toHaveCount(0);
      expect(calls).toBe(1);
      expect(shell.errors).toEqual([]);
      expect(shell.unexpected).toEqual([]);
    });
  }
}
