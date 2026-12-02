import { expect, test, type Page } from '@playwright/test';
import { channelCapabilities, gatewaySession } from '../build/fixtures/eventGateway';
import { LocalDocuments } from './documents.fixture';

async function fixture(page: Page, baseURL: string, sessionReady = Promise.resolve()) {
  const documents = new LocalDocuments();
  await documents.route(page, baseURL);
  await page.route('**/api/event-gateway/**', async (route) => {
    expect(route.request().method()).toBe('GET');
    const { pathname } = new URL(route.request().url());
    if (pathname.endsWith('/auth/session')) {
      await sessionReady;
      return route.fulfill({ json: gatewaySession });
    }
    if (pathname.endsWith('/v1/channel-capabilities'))
      return route.fulfill({ json: channelCapabilities });
    expect(pathname).toMatch(/\/v1\/(channels|connections)$/);
    return route.fulfill({ json: { items: [], next_cursor: null } });
  });
  return documents;
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`Gateway keyboard navigation at ${width}px in ${theme}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      });

      test('service switch and history land in the destination', async ({ page, baseURL }) => {
        let releaseSession!: () => void;
        const sessionReady = new Promise<void>((resolve) => {
          releaseSession = resolve;
        });
        const documents = await fixture(page, baseURL!, sessionReady);
        await page.goto('/artifacts');
        const main = page.getByRole('main');
        await expect(main.getByRole('searchbox', { name: 'Search artifacts' })).toBeVisible();
        await page.keyboard.press('Tab');
        await expect(page.getByRole('link', { name: 'Skip to main content' })).toBeFocused();
        await page.keyboard.press('Tab');
        if (width === 390) {
          await expect(page.getByRole('button', { name: 'Show navigation' })).toBeFocused();
          await page.keyboard.press('Enter');
        }
        await expect(page.getByRole('link', { name: 'CMA home', exact: true })).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(page.getByRole('button', { name: 'Service: Agent Manager' })).toBeFocused();
        await page.keyboard.press('Enter');
        const menu = page.getByRole('menu', { name: 'CMA services' });
        await expect(menu.getByRole('menuitemradio', { name: 'Agent Manager' })).toBeFocused();
        await page.keyboard.press('ArrowDown');
        await expect(menu.getByRole('menuitemradio', { name: 'Event Gateway' })).toBeFocused();
        await page.keyboard.press('Enter');
        try {
          await expect(page.getByText('Opening Event Gateway…')).toBeVisible();
          await expect(main).toBeFocused({ timeout: 2500 });
        } finally {
          releaseSession();
        }
        const gateway = main.getByRole('heading', { name: 'Connect events to action' });
        await expect(gateway).toBeVisible();
        await expect(main).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(main.getByRole('button', { name: 'New channel' })).toBeFocused();

        await page.goBack();
        await expect(page).toHaveURL(`${baseURL}/artifacts`);
        await expect(main.getByRole('searchbox', { name: 'Search artifacts' })).toBeVisible();
        await expect(main).toBeFocused();
        await page.goForward();
        await expect(page).toHaveURL(`${baseURL}/event-gateway`);
        await expect(gateway).toBeVisible();
        await expect(main).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(main.getByRole('button', { name: 'New channel' })).toBeFocused();
        expect(documents.boundary.unexpected).toEqual([]);
        expect(documents.boundary.errors).toEqual([]);
        expect(documents.boundary.writes).toEqual([]);
        expect(documents.writes).toEqual([]);
      });

      test('skip link is first and focuses Gateway main', async ({ page, baseURL }) => {
        const documents = await fixture(page, baseURL!);
        await page.goto('/event-gateway');
        const main = page.getByRole('main');
        await expect(main.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await page.keyboard.press('Tab');
        const skip = page.getByRole('link', { name: 'Skip to main content' });
        await expect(skip).toBeFocused({ timeout: 2500 });
        await expect(skip).toHaveAttribute('href', '/event-gateway#event-gateway-main');
        await page.keyboard.press('Enter');
        await expect(main).toBeFocused();
        await expect(page).toHaveURL(`${baseURL}/event-gateway`);
        await page.keyboard.press('Tab');
        await expect(main.getByRole('button', { name: 'New channel' })).toBeFocused();
        expect(documents.boundary.unexpected).toEqual([]);
        expect(documents.boundary.errors).toEqual([]);
      });
    });
  }
}
