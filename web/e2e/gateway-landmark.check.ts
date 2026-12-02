import { expect, test } from '@playwright/test';
import axe from 'axe-core';
import { LocalStartup } from './agent-startup-fixtures';
import { channelCapabilities, cmaSession, gatewaySession } from '../build/fixtures/eventGateway';

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL Gateway main landmark at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      let releaseIdentity!: () => void;
      const identity = new Promise<void>((resolve) => {
        releaseIdentity = resolve;
      });
      let releaseGateway!: () => void;
      const gateway = new Promise<void>((resolve) => {
        releaseGateway = resolve;
      });
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/auth/session`, async (route) => {
        await identity;
        await route.fulfill({ json: cmaSession });
      });
      let recover = false;
      await page.route(`${baseURL}/api/event-gateway/**`, async (route) => {
        expect(route.request().method()).toBe('GET');
        const { pathname } = new URL(route.request().url());
        if (pathname.endsWith('/auth/session')) {
          await gateway;
          return recover
            ? route.fulfill({ json: gatewaySession })
            : route.fulfill({
                status: 503,
                json: { detail: 'Gateway is temporarily unavailable.' },
              });
        }
        if (pathname.endsWith('/v1/channel-capabilities')) {
          return route.fulfill({ json: channelCapabilities });
        }
        expect(pathname).toMatch(/\/v1\/(channels|connections)$/);
        return route.fulfill({ json: { items: [], next_cursor: null } });
      });
      await page.route(
        (url) => url.origin === baseURL && url.pathname === '/api/v1/bots',
        (route) => route.fulfill({ json: { items: [], next_after: null } }),
      );
      await page.goto('/event-gateway');

      const main = page.getByRole('main');
      await expect(page.getByRole('status', { name: 'Signing you in' })).toBeVisible();
      await expect.soft(main.getByRole('status', { name: 'Signing you in' })).toBeVisible({
        timeout: 1500,
      });
      releaseIdentity();
      await expect(page.getByText('Opening Event Gateway…')).toBeVisible();
      await expect.soft(main.getByText('Opening Event Gateway…')).toBeVisible({ timeout: 1500 });
      releaseGateway();
      const retry = page.getByRole('button', { name: 'Try again', exact: true });
      await expect(retry).toBeVisible();
      await expect
        .soft(main.getByRole('alert').getByRole('button', { name: 'Try again' }))
        .toBeVisible({ timeout: 1500 });
      recover = true;
      await retry.click();
      await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
      await expect(main).toHaveCount(1);
      await expect(main.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
      expect(await page.locator('body').getAttribute('data-ds-dark-theme')).toBe(
        theme === 'dark' ? '' : null,
      );
      await page.screenshot({ path: info.outputPath('channels.png'), animations: 'disabled' });

      const navigation = page.getByRole('navigation', { name: 'Event Gateway navigation' });
      const openNavigation = page.getByRole('button', { name: 'Show navigation', exact: true });
      if (width === 390) await openNavigation.click();
      await expect(navigation).toBeVisible();
      await expect(main.getByRole('navigation', { name: 'Event Gateway navigation' })).toHaveCount(
        0,
      );
      await navigation.getByRole('button', { name: 'Consumers', exact: true }).click();
      await expect(main).toHaveCount(1);
      await expect(main.getByRole('heading', { name: 'An agent for every event' })).toBeVisible();
      await expect(page.getByRole('main', { includeHidden: true })).toHaveCount(2);
      await page.screenshot({ path: info.outputPath('consumers.png'), animations: 'disabled' });

      if (width === 390 && !(await navigation.isVisible())) await openNavigation.click();
      await navigation.getByRole('button', { name: 'Channels', exact: true }).click();
      await expect(main).toHaveCount(1);
      await expect(main.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
      await expect(page.getByRole('main', { includeHidden: true })).toHaveCount(2);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}

test('LOCAL signed-out Consumer landing uses a single main landmark', async ({ page, baseURL }) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route(`${baseURL}/auth/session`, (route) =>
    route.fulfill({ json: { authenticated: false } }),
  );
  await page.goto('/bots');
  const main = page.getByRole('main');
  await expect(main.getByRole('heading', { name: 'ChronoAI Managed Agent' })).toBeVisible();
  await expect(main).toHaveCount(1);
});

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL channel list retry stays in main at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      let retryRequested = false;
      let retryRequests = 0;
      let releaseRetry!: () => void;
      const retryReady = new Promise<void>((resolve) => {
        releaseRetry = resolve;
      });
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/auth/session`, (route) => route.fulfill({ json: cmaSession }));
      await page.route(`${baseURL}/api/v1/bots`, (route) =>
        route.fulfill({ json: { items: [], next_after: null } }),
      );
      await page.route(`${baseURL}/api/event-gateway/**`, async (route) => {
        expect(route.request().method()).toBe('GET');
        const { pathname } = new URL(route.request().url());
        if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
        if (pathname.endsWith('/v1/channel-capabilities'))
          return route.fulfill({ json: channelCapabilities });
        if (pathname.endsWith('/v1/connections'))
          return route.fulfill({ json: { items: [], next_cursor: null } });
        expect(pathname).toBe('/api/event-gateway/v1/channels');
        if (!retryRequested)
          return route.fulfill({
            status: 503,
            json: { detail: 'Channels are temporarily unavailable.' },
          });
        retryRequests += 1;
        await retryReady;
        return route.fulfill({ json: { items: [], next_cursor: null } });
      });

      try {
        await page.goto('/event-gateway');
        const navigation = page.getByRole('navigation', { name: 'Event Gateway navigation' });
        if (width === 390) await expect(navigation).toBeHidden();
        const main = page.getByRole('main');
        const error = main.getByRole('alert');
        const retry = error.getByRole('button', { name: 'Try again', exact: true });
        const welcome = main.getByRole('heading', { name: 'Connect events to action' });
        await expect(error).toContainText('Channels are temporarily unavailable.', {
          timeout: 2500,
        });
        await expect(welcome).toBeHidden();
        await page.addScriptTag({ content: axe.source });
        const headingViolations = await page.evaluate(async () => {
          const engine = (window as unknown as { axe: typeof axe }).axe;
          const { violations } = await engine.run({ runOnly: ['page-has-heading-one'] });
          return violations.map(({ id }) => id);
        });
        expect.soft(headingViolations).toEqual([]);
        await expect
          .soft(main.getByRole('heading', { level: 1, name: 'Channels unavailable' }))
          .toBeVisible();
        await expect(retry).toBeInViewport();
        await expect(page.getByRole('button', { name: 'Try again', exact: true })).toHaveCount(1);
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await page.screenshot({
          path: info.outputPath('channel-list-error.png'),
          animations: 'disabled',
        });

        await retry.focus();
        retryRequested = true;
        await page.keyboard.press('Enter');
        await expect.poll(() => retryRequests).toBe(1);
        await expect(retry).toBeDisabled();
        releaseRetry();
        await expect(welcome).toBeVisible();
        await expect(error).toHaveCount(0);
        if (width === 390) await expect(navigation).toBeHidden();
        await page.screenshot({
          path: info.outputPath('channel-list-recovered.png'),
          animations: 'disabled',
        });
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.writes).toEqual([]);
        expect(boundary.errors).toEqual([]);
      } finally {
        releaseRetry();
      }
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL restricted Bot management offers help and return at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/auth/session`, (route) =>
        route.fulfill({ json: { ...cmaSession, capabilities: ['use_own_sandboxes'] } }),
      );
      await page.route(`${baseURL}/api/v1/bots?**`, (route) =>
        route.fulfill({ status: 403, json: { detail: 'Bot management is not permitted.' } }),
      );
      await page.goto('/bots');

      const main = page.getByRole('main');
      const heading = main.getByRole('heading', { name: 'Bot management unavailable' });
      const help = main.getByText('Ask your CMA administrator if you need access to manage Bots.');
      const back = main.getByRole('link', { name: 'Return to Agent Manager' });
      await expect(heading).toBeVisible();
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      await expect(help).toBeInViewport();
      await expect(back).toBeInViewport();
      await page.screenshot({
        path: info.outputPath('restricted-bots.png'),
        animations: 'disabled',
      });

      await back.focus();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL(new URL('/agent-manager', baseURL!).href);
      await expect(page.locator('#agent-manager-main')).toBeVisible();
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
