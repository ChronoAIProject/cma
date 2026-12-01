import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { openSkills, skill, SkillCatalogFixture } from './skill-catalog.fixture';

function gate() {
  let release!: () => void;
  const ready = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { ready, release };
}

test('Consumer skill picker announces zero results and preserves the search tab order', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: { authenticated: true, subject: 'local-owner', capabilities: ['manage_own_bots'] },
    }),
  );
  await page.route('**/api/v1/bots', (route) => route.fulfill({ json: { items: [] } }));
  await page.route('**/api/v1/bots/connections', (route) =>
    route.fulfill({ json: [{ connection_ref: 'connection-fixture', label: 'Research channel' }] }),
  );
  await page.route('**/api/v1/profile-authoring/skills*', (route) => {
    const query = new URL(route.request().url()).searchParams.get('q');
    return route.fulfill({ json: { items: query === 'missing' ? [] : [skill] } });
  });
  await page.goto('/bots');
  await page
    .getByRole('region', { name: 'Consumer workspace' })
    .getByRole('button', { name: 'New consumer' })
    .click();
  const wizard = page.getByRole('region', { name: 'New consumer' });
  await wizard.getByLabel('Consumer name').fill('Review consumer');
  await wizard.getByRole('button', { name: 'Event Gateway connection', exact: true }).click();
  await page.getByRole('menuitemradio', { name: 'Research channel' }).click();
  const next = wizard.getByRole('button', { name: 'Continue' });
  await next.click();
  const search = wizard.getByRole('textbox', { name: 'Search Ornn skills' });
  const status = page.getByRole('status').filter({ hasText: '1 skill loaded' });
  await expect(status).toBeVisible();
  const liveRegion = await status.elementHandle();
  await search.fill('missing');
  await expect.poll(() => liveRegion?.textContent()).toBe('No matching skills');
  await expect(search).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(wizard.getByRole('button', { name: 'Back' })).toBeFocused();
  await search.clear();
  await expect(status).toBeVisible();
  await expect(search).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(wizard.getByRole('link', { name: 'Review', exact: true })).toBeFocused();
  expect(boundary.writes).toEqual([]);
});

test('Agent Skills announces empty, failure, and recovered results in place', async ({
  page,
  baseURL,
}) => {
  const boundary = new SkillCatalogFixture();
  boundary.catalog = (route) => {
    const query = new URL(route.request().url()).searchParams.get('q');
    if (query === 'unavailable')
      return route.fulfill({
        status: 503,
        json: {
          status: 503,
          code: 'profile_skills_unavailable',
          detail: 'Catalogue unavailable',
          message: 'Catalogue unavailable',
        },
      });
    return route.fulfill({ json: { items: query === 'missing' ? [] : [skill] } });
  };
  await boundary.route(page, baseURL!);
  await page.goto('/agents/agt_contract');
  const details = await openSkills(page);
  const search = details.getByRole('textbox', { name: 'Search available Ornn skills' });
  const status = details.getByRole('status').filter({ hasText: '1 skill loaded' });
  await expect(status).toBeVisible();
  const liveRegion = await status.elementHandle();

  await search.fill('missing');
  await expect.poll(() => liveRegion?.textContent()).toBe('No matching Ornn skills.');
  const empty = details.getByRole('status').filter({ hasText: 'No matching Ornn skills.' });
  await expect(empty).toHaveAttribute('aria-live', 'polite');
  await expect(empty).toHaveAttribute('aria-atomic', 'true');
  expect(await empty.ariaSnapshot()).toContain('No matching Ornn skills.');
  await expect(search).toBeFocused();
  await search.fill('unavailable');
  await expect(details.getByRole('alert')).toContainText('temporarily unavailable');
  await expect(search).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(details.getByRole('button', { name: 'Retry Ornn catalog' })).toBeFocused();
  await search.clear();
  await expect(status).toBeVisible();
  await expect(search).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(details.getByRole('button', { name: 'Version for Review' })).toBeFocused();
  boundary.assertReadBoundary();
});

test('Technical details announces Events loading and empty without moving dialog focus', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const response = gate();
  await page.route('**/api/v1/sandboxes/sbx_route/events**', async (route) => {
    await response.ready;
    await route.fulfill({ json: [] });
  });
  await page.goto('/sandboxes/sbx_route');
  const menu = page.getByRole('button', { name: 'More actions', exact: true });
  await menu.press('Enter');
  await page.getByRole('menuitem', { name: 'Technical details' }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Technical details' });
  const close = dialog.getByRole('button', { name: 'Close' });
  const status = dialog.getByRole('status').filter({ hasText: 'Loading events' });
  await expect(status).toBeVisible();
  const liveRegion = await status.elementHandle();
  await expect(close).toBeFocused();
  response.release();
  await expect.poll(() => liveRegion?.textContent()).toBe('No events');
  await expect(close).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(dialog.getByRole('button', { name: 'Copy technical details' })).toBeFocused();
  expect(boundary.writes).toEqual([]);
});

test('Sandbox Activity announces sync, reconnect, and completion outside its event list', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, status: 'active', lifecycle: undefined };
  await boundary.route(page, baseURL!);
  const interrupt = gate();
  const recover = gate();
  let attempts = 0;
  await page.route('**/api/v1/sandboxes/sbx_route/events**', async (route) => {
    if (++attempts === 1) {
      await interrupt.ready;
      return route.fulfill({ status: 503, json: { code: 'unavailable' } });
    }
    await recover.ready;
    await route.fulfill({ json: [] });
  });
  await page.goto('/sandboxes/sbx_route');
  const tab = page.getByRole('tab', { name: 'Activity' });
  await tab.press('Enter');
  const live = page.getByRole('region', { name: 'Live activity' });
  const records = live.getByRole('region', { name: 'Recorded activity' });
  const status = live.getByRole('status');
  await expect(status).toHaveText('Syncing recorded activity.');
  await expect(tab).toBeFocused();
  interrupt.release();
  await expect(status).toHaveText('Activity updates interrupted. Reconnecting.');
  await expect(tab).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(records).toBeFocused();
  await expect(records).toHaveAttribute('aria-live', 'off');
  await expect(records.getByRole('status')).toHaveCount(0);
  recover.release();
  await expect(status).toHaveText('Recorded activity is up to date.', { timeout: 10_000 });
  await expect(records).toBeFocused();
  expect(boundary.writes).toEqual([]);
});
