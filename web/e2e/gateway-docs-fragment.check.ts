import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

for (const [width, height] of [
  [390, 844],
  [1600, 1000],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL keyboard arrival waits for Gateway docs at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      await page.setViewportSize({ width, height });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      let release!: () => void;
      const chunk = new Promise<void>((resolve) => {
        release = resolve;
      });
      await page.route('**/assets/EventGatewayDocs-*.js', async (route) => {
        await chunk;
        await route.continue();
      });
      await page.goto('/docs');
      const main = page.getByRole('main');
      try {
        await main.getByRole('link', { name: /^Event Gateway Protocol/ }).press('Enter');
        await expect(page).toHaveURL(/\/docs\/event-gateway$/);
        await expect(main.getByRole('status')).toHaveText('Loading documentation');
        release();
        await expect(
          main.getByRole('heading', { level: 1, name: 'Event Gateway Protocol' }),
        ).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(main.getByRole('link', { name: 'Download document' })).toBeFocused();
        expect(fixture.errors).toEqual([]);
      } finally {
        release();
      }
    });

    test(`LOCAL Gateway docs restore section links at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      await page.setViewportSize({ width, height });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/docs');
      await page.getByRole('link', { name: /^Event Gateway Protocol/ }).click();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const contents = page.getByRole('navigation', { name: 'On this page' });
      const article = page.getByRole('article');
      const sectionURLs: string[] = [];

      for (const title of ['11. S3 latency and Server-Timing', 'Flow E — Use the agent tools']) {
        const link = contents.getByRole('link', { name: title, exact: true });
        const heading = article.getByRole('heading', { name: title, exact: true });
        const url = await link.evaluate((anchor: HTMLAnchorElement) => anchor.href);
        sectionURLs.push(url);
        await link.press('Enter');
        await expect(page).toHaveURL(url);
        await expect(heading).toBeInViewport({ ratio: 1 });
        await page.reload();
        await expect(page).toHaveURL(url);
        await expect(heading).toBeInViewport({ ratio: 1 });
        await expect(heading).toBeFocused();
      }

      await page.goBack();
      await expect(page).toHaveURL(sectionURLs[0]!);
      await page.goForward();
      await expect(page).toHaveURL(sectionURLs[1]!);

      const bindingLink = article.getByRole('link', { name: 'the CMA binding API', exact: true });
      const bindingHeading = article.getByRole('heading', {
        name: 'CMA binding API verified sender line and replay',
        exact: true,
      });
      await bindingLink.press('Enter');
      await expect(page).toHaveURL(/#protocol-cma-binding-api-verified-sender-line-and-replay$/);
      await expect(bindingHeading).toBeInViewport({ ratio: 1 });

      const direct = await page.context().newPage();
      await fixture.route(direct, baseURL!);
      await direct.goto(sectionURLs[0]!);
      await expect(direct.getByRole('heading', { name: /^11\. S3 latency/ })).toBeInViewport({
        ratio: 1,
      });
      await direct.goto('/docs/event-gateway#%E0%A4%A');
      await direct.reload();
      await expect(
        direct.getByRole('heading', { name: 'Event Gateway Protocol', exact: true }),
      ).toBeInViewport();
      await direct.close();
      expect(fixture.writes).toEqual([]);
      expect(fixture.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
    });
  }
}
