import { expect, test, type Page } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';
import { openInApp } from './navigation.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const path = `/artifacts/${documentId}`;
const token = 'b'.repeat(64);
const title = (page: Page) => page.getByRole('textbox', { name: 'Document title' });
const question = (page: Page) => page.getByRole('dialog', { name: 'Leave without saving?' });
const answer = (page: Page, name: 'Stay' | 'Leave without saving') =>
  question(page).getByRole('button', { name, exact: true }).click();
const address = (page: Page) =>
  page.evaluate(() => location.pathname + location.search + location.hash);
const back = (page: Page, entries = 1) =>
  page.evaluate((entries) => history.go(-entries), entries);

async function open(page: Page, baseURL: string, at: string) {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL);
  await new LocalUsageMetrics().route(page);
  await page.goto(at);
  return fixture;
}

/** Playwright's own reload hides the state of the entry from Firefox. */
const reload = (page: Page) =>
  Promise.all([page.waitForEvent('load'), page.evaluate(() => setTimeout(() => location.reload()))]);

test('LOCAL router keeps a document behind Event Gateway and asks where it would be lost', async ({
  page,
  baseURL,
}) => {
  await open(page, baseURL!, path);
  await title(page).fill('Unsaved title');
  const editor = await title(page).elementHandle();
  await openInApp(page, '/event-gateway');
  await expect(title(page)).toBeHidden();
  await expect(question(page)).toHaveCount(0);
  await expect.poll(() => address(page)).toBe('/event-gateway');

  const warning = page.waitForEvent('dialog');
  const refused = page.reload({ timeout: 2000 }).catch(() => undefined);
  const dialog = await warning;
  expect(dialog.type()).toBe('beforeunload');
  await dialog.dismiss();
  await refused;

  await openInApp(page, '/agents');
  await expect(question(page)).toBeVisible();
  expect(await address(page)).toBe('/event-gateway');
  await answer(page, 'Stay');
  await back(page);
  await expect(title(page)).toHaveValue('Unsaved title');
  expect(await title(page).evaluate((node, old) => node === old, editor)).toBe(true);

  await openInApp(page, '/agents');
  await answer(page, 'Leave without saving');
  await expect.poll(() => address(page)).toBe('/agents');
});

test('LOCAL router holds its place when Back is pressed again while it asks', async ({
  page,
  baseURL,
}) => {
  await open(page, baseURL!, '/docs');
  await openInApp(page, '/artifacts');
  await openInApp(page, path);
  await title(page).fill('Unsaved title');
  await back(page);
  await expect(question(page)).toBeVisible();
  await back(page);
  await expect.poll(() => address(page)).toBe(path);
  await answer(page, 'Stay');
  await expect(title(page)).toHaveValue('Unsaved title');
  await back(page, 2);
  await answer(page, 'Leave without saving');
  await expect.poll(() => address(page)).toBe('/docs');
  await page.evaluate(() => history.forward());
  await expect.poll(() => address(page)).toBe('/artifacts');
});

test('LOCAL router reads old addresses and old entries, and Back never repeats a redirect', async ({
  page,
  baseURL,
}) => {
  await open(page, baseURL!, '/docs');
  await openInApp(page, '/settings/general?range=30d');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage).toBeVisible();
  expect(await address(page)).toBe('/usage?range=30d');
  await openInApp(page, '/console');
  await expect.poll(() => address(page)).toBe('/event-gateway');
  await back(page);
  await expect(usage).toBeVisible();
  await back(page);
  await expect.poll(() => address(page)).toBe('/docs');

  // An entry of the release before this one, with the page behind Your usage in its old place.
  await page.evaluate((path) => {
    history.replaceState({ cmaNavigation: { session: 's', index: 4 }, other: 'kept' }, '', path);
    const next = { cmaNavigation: { session: 's', index: 5 }, usageBackground: path };
    history.pushState(next, '', '/usage?range=7d');
  }, path);
  for (let visit = 0; visit < 2; visit += 1) {
    await reload(page);
    await expect(usage).toBeVisible();
    await expect(page.locator('input[aria-label="Document title"]')).toHaveValue('Product brief');
    expect(await address(page)).toBe('/usage?range=7d');
  }
  await usage.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(title(page)).toHaveValue('Product brief');
  expect(await address(page)).toBe(path);
  expect(await page.evaluate(() => history.state.other)).toBe('kept');
});

for (const opened of ['on load', 'in an open tab'])
  test(`LOCAL router takes a share token out of the address ${opened}`, async ({
    page,
    baseURL,
  }) => {
    const log: string[] = [];
    page.on('console', (message) => log.push(message.text()));
    const link = `${path}#token=${token}`;
    const fixture = await open(page, baseURL!, opened === 'on load' ? link : '/docs');
    if (opened !== 'on load') await openInApp(page, link);
    await expect(title(page)).toHaveValue('Product brief');
    const seen = await page.evaluate(() => JSON.stringify([location.href, history.state]));
    expect(seen).toContain(path);
    expect(seen + log.join()).not.toContain(token);
    const read = () => fixture.reads.filter(({ path: at }) => at.endsWith(documentId)).at(-1);
    expect(read()?.token).toBe(token);
    fixture.reads.length = 0;
    await reload(page);
    await expect(title(page)).toHaveValue('Product brief');
    expect(read()?.token).toBe(token);
  });

test('LOCAL router goes on when the browser limits changes of its history', async ({
  page,
  baseURL,
  browserName,
}) => {
  test.setTimeout(90_000);
  await open(page, baseURL!, '/artifacts');
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  const limited = await page.evaluate(() => {
    try {
      for (let call = 0; call < 500; call += 1) history.replaceState(history.state, '');
      return false;
    } catch {
      return true;
    }
  });
  // Playwright turns this limit off in Chromium.
  expect(limited).toBe(browserName !== 'chromium');
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(title(page)).toHaveValue('Product brief');
  await expect.poll(() => address(page), { timeout: 60_000 }).toBe(path);
  await back(page);
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  expect(await address(page)).toBe('/artifacts');
});

test('LOCAL router shows our own page with a reload when a page cannot load', async ({
  page,
  baseURL,
}) => {
  await open(page, baseURL!, '/docs');
  await expect(page.getByRole('heading', { level: 1 }).first()).toBeVisible();
  const loaded = await page.evaluate(() =>
    performance.getEntriesByType('resource').map(({ name }) => new URL(name).pathname),
  );
  await page.route('**/assets/*.js', (route) =>
    loaded.includes(new URL(route.request().url()).pathname) ? route.fallback() : route.abort(),
  );
  await openInApp(page, path);
  const retry = page.getByRole('button', { name: 'Reload page' });
  await expect(retry).toBeVisible();
  expect(await address(page)).toBe(path);
  await page.unroute('**/assets/*.js');
  await retry.click();
  await expect(title(page)).toHaveValue('Product brief');
});
