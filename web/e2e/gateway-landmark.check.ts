import { expect, test } from '@playwright/test';
import axe from 'axe-core';
import { LocalStartup } from './agent-startup-fixtures';
import { channelCapabilities, cmaSession, gatewaySession } from '../build/fixtures/eventGateway';

for (const moduleAvailable of [true, false]) {
  test(`Gateway loads its route module during the account check (${moduleAvailable ? 'available' : 'unavailable'})`, async ({
    page,
    baseURL,
  }) => {
    const startup = new LocalStartup();
    await startup.route(page, baseURL!);
    const portalAsset = /\/assets\/EventGatewayPortal-[^/]+\.js$/;
    if (!moduleAvailable) {
      await page.route(portalAsset, (route) => route.fulfill({ status: 503 }));
    }
    let releaseIdentity!: () => void;
    const identityPending = new Promise<void>((resolve) => {
      releaseIdentity = resolve;
    });
    await page.route(`${baseURL}/auth/session`, async (route) => {
      await identityPending;
      await route.fulfill({ json: cmaSession });
    });
    const gatewayReads: string[] = [];
    await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
      const path = new URL(route.request().url()).pathname;
      gatewayReads.push(path);
      if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
      if (path.endsWith('/v1/channel-capabilities'))
        return route.fulfill({ json: channelCapabilities });
      return route.fulfill({ json: { items: [], next_cursor: null } });
    });

    try {
      const portalModule = page.waitForResponse((response) => portalAsset.test(response.url()), {
        timeout: 5_000,
      });
      await page.goto('/event-gateway');
      expect((await portalModule).ok()).toBe(moduleAvailable);
      const main = page.getByRole('main');
      await expect(main.getByRole('status', { name: 'Signing you in' })).toBeVisible();
      expect(startup.errors).toEqual([]);
      expect(gatewayReads).toEqual([]);
      releaseIdentity();
      if (moduleAvailable) {
        await expect(main.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
        await expect(
          page.getByRole('region', { name: 'Channels', exact: true }).getByText('No channels yet.'),
        ).toBeVisible();
        expect(gatewayReads[0]).toBe('/api/event-gateway/auth/session');
      } else {
        await expect(page.getByRole('button', { name: 'Reload page' })).toBeVisible();
        expect(gatewayReads).toEqual([]);
      }
    } finally {
      releaseIdentity();
    }
  });
}

for (const width of [390, 1600]) {
  test(`Gateway skip link leads to main content at ${width}px`, async ({ page, baseURL }) => {
    await page.setViewportSize({ width, height: 900 });
    await new LocalStartup().route(page, baseURL!);
    await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
    await page.route('**/api/event-gateway/**', (route) => {
      const path = new URL(route.request().url()).pathname;
      if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
      if (path.endsWith('/v1/channel-capabilities'))
        return route.fulfill({ json: channelCapabilities });
      return route.fulfill({ json: { items: [], next_cursor: null } });
    });
    await page.goto('/event-gateway');
    const main = page.getByRole('main');
    await expect(main.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
    await page.keyboard.press('Tab');
    const skip = page.getByRole('link', { name: 'Skip to main content' });
    await expect(skip).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(main).toBeFocused();
  });
}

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
      await expect(main.getByText('Opening Event Gateway…', { exact: true })).toBeVisible({
        timeout: 1500,
      });
      await expect(
        page
          .locator('[data-live-announcer] [aria-live="polite"]')
          .getByText('Opening Event Gateway…', { exact: true }),
      ).toHaveCount(1);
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

test('LOCAL Channels and Consumers share status announcements across navigation', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  let releaseChannels!: () => void;
  const channels = new Promise<void>((resolve) => {
    releaseChannels = resolve;
  });
  let releaseConsumers!: () => void;
  const consumers = new Promise<void>((resolve) => {
    releaseConsumers = resolve;
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await boundary.route(page, baseURL!);
  await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
  await page.route('**/api/event-gateway/**', async (route) => {
    const pathname = new URL(route.request().url()).pathname;
    if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
    if (pathname.endsWith('/v1/channel-capabilities'))
      return route.fulfill({ json: channelCapabilities });
    if (pathname.endsWith('/v1/channels')) await channels;
    return route.fulfill({ json: { items: [], next_cursor: null } });
  });
  await page.route(
    (url) => url.origin === baseURL && url.pathname === '/api/v1/bots',
    async (route) => {
      await consumers;
      return route.fulfill({ json: { items: [], next_after: null } });
    },
  );
  const announcer = page.locator('[data-live-announcer]');
  const polite = announcer.locator('[aria-live="polite"]');
  const channelSidebar = page.getByRole('region', { name: 'Channels', exact: true });
  const consumerSidebar = page.getByRole('region', { name: 'Consumers', exact: true });
  try {
    await page.goto('/event-gateway');
    await expect(
      page.getByRole('main').getByText('Loading channels…', { exact: true }),
    ).toBeVisible();
    await expect(polite.getByText('Loading channels…', { exact: true })).toHaveCount(1);
    releaseChannels();
    await expect(channelSidebar.getByText('No channels yet.', { exact: true })).toBeVisible();
    await expect(polite.getByText('No channels yet.', { exact: true })).toHaveCount(1);
    await page
      .getByRole('navigation', { name: 'Event Gateway navigation' })
      .getByRole('button', { name: 'Consumers', exact: true })
      .press('Enter');
    await expect(consumerSidebar.getByText('Loading consumers…', { exact: true })).toBeVisible();
    await expect(polite.getByText('Loading consumers…', { exact: true })).toHaveCount(1);
    releaseConsumers();
    await expect(consumerSidebar.getByText('No consumers yet.', { exact: true })).toBeVisible();
    await expect(polite.getByText('No consumers yet.', { exact: true })).toHaveCount(1);
    await expect(announcer).toHaveCount(1);
  } finally {
    releaseChannels();
    releaseConsumers();
  }
});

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

test('LOCAL same channel outcomes announce again after explicit refresh settles', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
  await page.route('**/api/v1/bots*', (route) =>
    route.fulfill({ json: { items: [], next_after: null } }),
  );
  const message = 'Channels are temporarily unavailable.';
  let reads = 0;
  let failed = true;
  let pending: Promise<void> | undefined;
  await page.route('**/api/event-gateway/**', async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
    if (path.endsWith('/v1/channel-capabilities'))
      return route.fulfill({ json: channelCapabilities });
    if (path.endsWith('/v1/connections')) return route.fulfill({ json: { items: [] } });
    expect(path).toBe('/api/event-gateway/v1/channels');
    reads++;
    await pending;
    return failed
      ? route.fulfill({ status: 503, json: { detail: message } })
      : route.fulfill({ json: { items: [], next_cursor: null } });
  });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/event-gateway');
  const announcer = page.locator('[data-live-announcer]');
  const polite = announcer.locator('[aria-live="polite"]');
  const refresh = page.getByRole('button', { name: 'Refresh channels', exact: true });
  const channels = page.getByRole('region', { name: 'Channels', exact: true });
  const failure = page.getByRole('alert').getByText(message, { exact: true });
  const empty = polite.getByText('No channels yet.', { exact: true });
  await expect(failure).toHaveCount(1);
  async function retryWith(outcome: boolean, result: typeof failure) {
    let release!: () => void;
    pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    failed = outcome;
    const previous = await result.count();
    const priorError = outcome ? await result.elementHandle() : null;
    const before = reads;
    await refresh.press('Enter');
    try {
      await expect.poll(() => reads).toBe(before + 1);
      await expect(result).toHaveCount(previous);
      await expect(refresh).toBeFocused();
    } finally {
      release();
    }
    await expect(refresh).toHaveAttribute('aria-disabled', 'false');
    await expect(refresh).toBeFocused();
    if (priorError) {
      await expect.poll(() => priorError.evaluate((node) => node.isConnected)).toBe(false);
      await expect(result).toHaveCount(1);
      await priorError.dispose();
    } else {
      await expect(result).toHaveCount(previous + 1);
    }
  }
  await retryWith(true, failure);
  failed = false;
  await refresh.press('Enter');
  await expect(empty).toHaveCount(1);
  await expect(failure).toHaveCount(0);
  await expect(announcer.getByText(message, { exact: true })).toHaveCount(0);
  await retryWith(false, empty);
  await expect(channels.getByText(message, { exact: true })).toHaveCount(0);
  await page.addScriptTag({ content: axe.source });
  const violations = await page.evaluate(async () => {
    const engine = (window as unknown as { axe: typeof axe }).axe;
    const { violations } = await engine.run('[data-live-announcer]', {
      runOnly: ['role-img-alt'],
    });
    return violations.map(({ id, nodes }) => ({ id, targets: nodes.map(({ target }) => target) }));
  });
  expect(violations).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL channel list retry stays in main at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      let requests = 0;
      let phase: 'failure' | 'success' = 'failure';
      let releaseRetry = () => {};
      let retryReady: Promise<void> | undefined;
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
        requests++;
        await retryReady;
        if (phase === 'failure')
          return route.fulfill({
            status: 503,
            json: { detail: 'Channels are temporarily unavailable.' },
          });
        return route.fulfill({ json: { items: [], next_cursor: null } });
      });

      try {
        await page.goto('/event-gateway');
        const navigation = page.getByRole('navigation', { name: 'Event Gateway navigation' });
        if (width === 390) await expect(navigation).toBeHidden();
        const main = page.getByRole('main');
        const error = main.getByText('Channels are temporarily unavailable.', { exact: true });
        const retry = main.getByRole('button', { name: 'Try again', exact: true });
        const welcome = main.getByRole('heading', { name: 'Connect events to action' });
        await expect(error).toBeVisible({
          timeout: 2500,
        });
        const announcement = main
          .getByRole('alert')
          .getByText('Channels are temporarily unavailable.', { exact: true });
        await expect(announcement).toHaveCount(1);
        await expect(welcome).toBeHidden();
        await expect(retry).toBeInViewport();
        await expect(page.getByRole('button', { name: 'Try again', exact: true })).toHaveCount(1);
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await page.screenshot({
          path: info.outputPath('channel-list-error.png'),
          animations: 'disabled',
        });

        for (const result of ['failure', 'success'] as const) {
          const priorError = await announcement.elementHandle();
          if (!priorError) throw new Error('Expected the current channel error before retry.');
          phase = result;
          retryReady = new Promise<void>((resolve) => {
            releaseRetry = resolve;
          });
          const before = requests;
          await retry.press('Enter');
          await expect.poll(() => requests).toBe(before + 1);
          await expect(retry).toHaveAttribute('aria-disabled', 'true');
          await expect(retry).toBeFocused();
          await page.keyboard.press('Enter');
          await page.keyboard.press('Space');
          expect(requests).toBe(before + 1);
          releaseRetry();
          if (result === 'failure') {
            await expect(retry).toBeEnabled();
            await expect(retry).toBeFocused();
            await expect.poll(() => priorError.evaluate((node) => node.isConnected)).toBe(false);
            await expect(announcement).toHaveCount(1);
          }
          await priorError.dispose();
        }
        await expect(welcome).toBeVisible();
        await expect(welcome).toBeFocused();
        await expect(error).toHaveCount(0);
        await expect(announcement).toHaveCount(0);
        await expect(
          page.locator('[data-live-announcer]').getByText('Channels are temporarily unavailable.', {
            exact: true,
          }),
        ).toHaveCount(0);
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
