import { expect, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';

const sandboxPath = '/sandboxes/sbx_route';
const eventsPath = '**/api/v1/sandboxes/sbx_route/events?**';

function gate() {
  let release!: () => void;
  const wait = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { wait, release };
}

function event(seq: number) {
  return {
    sandbox_id: 'sbx_route',
    seq,
    appended_at: localTime,
    kind: { type: 'created' },
  };
}

async function openTechnicalDetails(page: Page) {
  await page.getByRole('button', { name: 'More actions', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Technical details' }).click();
  const dialog = page.getByRole('dialog', { name: 'Technical details' });
  await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused();
  return dialog;
}

test('Sandbox Activity announces sync and recovery without moving focus or reading each event', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, status: 'reviving' };
  await boundary.route(page, baseURL!);
  const initial = gate();
  const disconnected = gate();
  const resumed = gate();
  let batches = 0;
  await page.route(eventsPath, async (route) => {
    batches += 1;
    if (batches === 1) {
      await initial.wait;
      return route.fulfill({ json: Array.from({ length: 28 }, (_, i) => event(i + 1)) });
    }
    if (batches === 3) {
      await disconnected.wait;
      return route.fulfill({ status: 403, json: { detail: 'Activity unavailable' } });
    }
    if (batches === 4) {
      await resumed.wait;
      expect(new URL(route.request().url()).searchParams.get('after')).toBe('0');
      return route.fulfill({ json: [event(1)] });
    }
    return route.fulfill({ json: [] });
  });
  await page.goto(`${sandboxPath}?tab=activity`);
  const activity = page.getByRole('region', { name: 'Live activity' });
  const status = activity.getByRole('status');
  const history = activity.getByRole('region', { name: 'Recorded activity' });
  await expect(status).toHaveText('Syncing recorded activity.');
  await expect(page.getByRole('tab', { name: 'Activity' })).toBeFocused();
  await expect(status).toHaveAttribute('aria-live', 'polite');
  await expect(status).toHaveAttribute('aria-atomic', 'true');
  await expect(history).toHaveAttribute('aria-live', 'off');
  const original = await status.elementHandle();
  initial.release();
  await expect(status).toHaveText('Recorded activity is up to date.');
  await expect(history.getByRole('listitem')).toHaveCount(28);
  await history.focus();
  await history.evaluate((node) => {
    node.scrollTop = 0;
  });
  await expect(history).toBeFocused();

  disconnected.release();
  await expect(status).toHaveText('Activity updates interrupted. Reconnecting.');
  await expect(history.getByRole('listitem')).toHaveCount(0);
  await expect(history).toBeFocused();
  resumed.release();
  await expect(status).toHaveText('Activity updates restored.', { timeout: 10_000 });
  await expect(history.getByRole('listitem')).toHaveCount(1);
  await expect(history).toBeFocused();
  expect(await status.evaluate((node, old) => node === old, original)).toBe(true);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('Technical details announces paged results, errors, retry and an empty reopening', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const firstPage = gate();
  const errorPage = gate();
  const retry = gate();
  const reopen = gate();
  let mode: 'first' | 'retry' | 'reopen' = 'first';
  const cursors: string[] = [];
  await page.route(eventsPath, async (route) => {
    const cursor = new URL(route.request().url()).searchParams.get('after') ?? '';
    cursors.push(cursor);
    if (mode === 'first') {
      if (cursor === '0') {
        await firstPage.wait;
        return route.fulfill({ json: [event(1)] });
      }
      await errorPage.wait;
      return route.fulfill({ status: 503, json: { detail: 'Events unavailable.' } });
    }
    if (mode === 'retry' && cursor === '0') {
      await retry.wait;
      return route.fulfill({ json: [event(1), event(2)] });
    }
    if (mode === 'reopen') await reopen.wait;
    return route.fulfill({ json: [] });
  });

  await page.goto(sandboxPath);
  const dialog = await openTechnicalDetails(page);
  const close = dialog.getByRole('button', { name: 'Close' });
  const events = dialog.getByRole('region', { name: 'Events' });
  const status = events.getByRole('status');
  await expect(status).toHaveText('Loading events');
  const original = await status.elementHandle();
  firstPage.release();
  await expect.poll(() => cursors).toEqual(['0', '1']);
  await expect(status).toHaveText('Loading events');
  await expect(close).toBeFocused();
  errorPage.release();
  const alert = events.getByRole('alert');
  await expect(alert).toContainText('Events unavailable.');
  await expect(status).toBeEmpty();
  await expect(close).toBeFocused();

  mode = 'retry';
  const tryAgain = events.getByRole('button', { name: 'Try again' });
  await tryAgain.focus();
  await tryAgain.press('Enter');
  await expect(status).toHaveText('Loading events');
  await expect(close).toBeFocused();
  await expect(alert).toBeEmpty();
  retry.release();
  await expect(status).toHaveText('2 events loaded.');
  await expect(events.getByRole('listitem')).toHaveCount(2);
  await expect(close).toBeFocused();
  expect(await status.evaluate((node, old) => node === old, original)).toBe(true);
  await close.press('Enter');
  await expect(dialog).toHaveCount(0);
  mode = 'reopen';
  await openTechnicalDetails(page);
  await expect(status).toHaveText('Loading events');
  reopen.release();
  await expect(status).toHaveText('No events');
  await expect(close).toBeFocused();
  expect(cursors).toEqual(['0', '1', '0', '2', '0']);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('View progress focuses the selected Activity tab and Sandbox titles follow browser navigation', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, name: 'Atlas', status: 'reviving' };
  await boundary.route(page, baseURL!);
  const second = { ...boundary.sandbox, id: 'sbx_other', name: 'Beacon', workspaces: [] };
  await page.route('**/api/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/api/v1/sandboxes/sbx_other') return route.fulfill({ json: second });
    if (path === '/api/v1/sandboxes/sbx_other/workspaces') {
      return route.fulfill({ json: { items: [] } });
    }
    if (path === '/api/v1/resource-access/sandbox/sbx_other') {
      return route.fulfill({
        json: {
          capabilities: ['view_details', 'view_history'],
          owner: { kind: 'person', is_current_person: true },
          revalidate_at: null,
          policy_revision: 1,
        },
      });
    }
    return route.fallback();
  });
  await page.goto(`${sandboxPath}?tab=workspaces`);
  const workspaces = page.getByRole('tab', { name: 'Workspaces' });
  const progress = page.getByRole('button', { name: 'View progress' });
  const activity = page.getByRole('tab', { name: 'Activity' });
  await expect(page).toHaveTitle('Atlas · CMA');
  await expect(workspaces).toHaveAttribute('aria-selected', 'true');
  await progress.focus();
  await progress.press('Enter');
  await expect(activity).toBeFocused();
  await expect(activity).toHaveAttribute('aria-selected', 'true');
  await expect(page).toHaveURL(/\?tab=activity$/);

  await workspaces.click();
  await progress.click();
  await expect(activity).toBeFocused();
  await expect(progress).toHaveCount(0);
  await expect(page).toHaveTitle('Atlas · CMA');

  await page.getByRole('link', { name: 'Agent Manager', exact: true }).last().click();
  await expect(page).not.toHaveTitle('Atlas · CMA');
  await page.goBack();
  await expect(page).toHaveURL(/\?tab=activity$/);
  await expect(activity).toHaveAttribute('aria-selected', 'true');
  await expect(activity).toBeFocused();
  await expect(page).toHaveTitle('Atlas · CMA');

  await page.goto('/sandboxes/sbx_other');
  await expect(page).toHaveTitle('Beacon · CMA');
  await expect(page.getByRole('heading', { level: 1, name: 'Beacon' })).toBeVisible();
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
