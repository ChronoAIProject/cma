import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const eventGatewayDocsModule =
  /\/(?:assets\/EventGatewayDocs-[^/]+\.js|src\/services\/EventGatewayDocs\.tsx)(?:\?.*)?$/;

for (const [width, height] of [
  [390, 844],
  [1600, 1000],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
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
      const directArticle = direct.getByRole('article');
      const latencyHeading = directArticle.getByRole('heading', {
        name: '11. S3 latency and Server-Timing',
        exact: true,
      });
      await expect(latencyHeading).toBeInViewport({ ratio: 1 });
      await expect(latencyHeading).toBeFocused();
      await direct.goto(sectionURLs[1]!);
      const flowHeading = directArticle.getByRole('heading', {
        name: 'Flow E — Use the agent tools',
        exact: true,
      });
      await expect(flowHeading).toBeInViewport({ ratio: 1 });
      await expect(flowHeading).toBeFocused();
      await direct.keyboard.press('Tab');
      await expect(
        directArticle.getByRole('link', {
          name: 'Open full-size Flow E — Use the agent tools — service flow diagram',
          exact: true,
        }),
      ).toBeFocused();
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

    test(`LOCAL RouteBoundary reloads a failed module by keyboard at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      await page.setViewportSize({ width, height });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.route('**/api/v1/telemetry/browser', (route) => route.fulfill({ status: 204 }));
      let failedRequests = 0;
      let recoveredRequests = 0;
      let online = false;
      await page.route(eventGatewayDocsModule, (route) => {
        if (online) {
          recoveredRequests += 1;
          return route.continue();
        }
        failedRequests += 1;
        return route.abort('failed');
      });

      await page.goto('/docs');
      await page.getByRole('link', { name: /^Event Gateway Protocol/ }).press('Enter');
      const fallback = page.getByRole('heading', { level: 1, name: 'This page couldn’t open' });
      await expect(fallback).toBeFocused();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      expect(failedRequests).toBeGreaterThan(0);
      expect(recoveredRequests).toBe(0);

      const reload = page.getByRole('button', { name: 'Reload page' });
      const restingShadow = await reload.evaluate((button) => getComputedStyle(button).boxShadow);
      await page.keyboard.press('Tab');
      await expect(reload).toBeFocused();
      await expect(reload).not.toHaveCSS('box-shadow', restingShadow);
      expect(await reload.evaluate((button) => button.matches(':focus-visible'))).toBe(true);
      online = true;
      await page.keyboard.press('Enter');

      await expect(
        page.getByRole('heading', { level: 1, name: 'Event Gateway Protocol' }),
      ).toBeVisible();
      await expect(page).toHaveURL('/docs/event-gateway');
      await expect(page).toHaveTitle('Event Gateway Protocol · CMA');
      await expect(fallback).toHaveCount(0);
      expect(recoveredRequests).toBe(1);
      expect(fixture.writes).toEqual([]);
      expect(fixture.unexpected).toEqual([]);
    });
  }
}

test('LOCAL RouteBoundary waits for the documentation chunk before moving keyboard focus', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  let release = () => {};
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(eventGatewayDocsModule, async (route) => {
    await pending;
    await route.continue();
  });
  await page.goto('/docs');
  const destination = page.getByRole('link', { name: /^Event Gateway Protocol/ });
  try {
    await destination.press('Enter');
    await expect(page.getByText('Loading documentation', { exact: true })).toBeVisible();
    await expect(page.locator('[data-route-announcement]')).toBeEmpty();
  } finally {
    release();
  }
  const heading = page.getByRole('heading', { level: 1, name: 'Event Gateway Protocol' });
  await expect(heading).toBeFocused();
  await expect(page).toHaveTitle('Event Gateway Protocol · CMA');
  await expect(page.locator('[data-route-announcement]')).toHaveText('Event Gateway Protocol');
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'Docs' })).toBeFocused();
  expect(fixture.writes).toEqual([]);
  expect(fixture.unexpected).toEqual([]);
});

for (const width of [794, 1440]) {
  test(`LOCAL Gateway docs print whole at ${width}px, without the console around them`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalStartup();
    await page.setViewportSize({ width, height: 1123 });
    await fixture.route(page, baseURL!);
    await page.goto('/docs/event-gateway');
    const article = page.getByRole('article');
    const contents = page.getByRole('navigation', { name: 'On this page' });
    await expect(contents).toBeVisible();
    await page.emulateMedia({ media: 'print' });

    await expect(contents).toBeHidden();
    await expect(page.getByRole('complementary')).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Show navigation' })).toHaveCount(0);
    // A box that scrolls, or is shorter than the text, would cut the document off after one page.
    expect(
      await article.evaluate((node) => {
        const cutting: string[] = [];
        for (let box = node.parentElement; box; box = box.parentElement) {
          const { display, overflow } = getComputedStyle(box);
          const short = box.getBoundingClientRect().height < node.getBoundingClientRect().height;
          if (display === 'grid' || overflow !== 'visible' || short)
            cutting.push(`${box.outerHTML.slice(0, 80)} ${display} ${overflow} ${short}`);
        }
        return cutting;
      }),
    ).toEqual([]);

    const diagrams = article.locator('a:has(> img)');
    await expect(diagrams).toHaveCount(12);
    const maxHeight = (240 / 25.4) * 96;
    for (const diagram of await diagrams.all()) {
      await expect(diagram).toHaveCSS('break-inside', 'avoid');
      const image = await diagram.evaluate((link) => {
        const img = link.querySelector('img')!;
        const style = getComputedStyle(img);
        return {
          fit: style.objectFit,
          maxHeight: Number.parseFloat(style.maxHeight),
          narrower: link.getBoundingClientRect().width - img.getBoundingClientRect().width,
        };
      });
      expect(image.fit).toBe('contain');
      expect(image.maxHeight).toBeCloseTo(maxHeight, 0);
      expect(image.narrower).toBeLessThanOrEqual(2);
    }
    expect(
      await article
        .locator('h2, h3, h4')
        .evaluateAll((headings) => [
          ...new Set(headings.map((heading) => getComputedStyle(heading).breakAfter)),
        ]),
    ).toEqual(['avoid']);
  });
}
