import { expect, test } from '@playwright/test';
import axe from 'axe-core';
import { LocalStartup } from './agent-startup-fixtures';
import { channelCapabilities, cmaSession, gatewaySession } from '../build/fixtures/eventGateway';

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
  await page.clock.install();
  await page.goto('/event-gateway');
  const announcer = page.locator('[data-live-announcer]');
  const polite = announcer.locator('[aria-live="polite"]');
  const refresh = page.getByRole('button', { name: 'Refresh channels', exact: true });
  const channels = page.getByRole('region', { name: 'Channels', exact: true });
  const failure = page.getByRole('alert').getByText(message, { exact: true });
  const empty = polite.getByText('No channels yet.', { exact: true });
  await expect(failure).toHaveCount(1);
  await expect(empty).toHaveCount(0);
  // React Aria expires announcements independently of the request. Observe additions
  // for this document so an expired message cannot mask or mimic a new announcement.
  const emptyAnnouncements = await page.evaluateHandle(() => {
    const observed = { count: 0 };
    new MutationObserver((mutations) => {
      for (const { target, addedNodes } of mutations) {
        if (
          target instanceof Element &&
          target.matches('[data-live-announcer] [aria-live="polite"]')
        ) {
          for (const node of addedNodes) {
            if (node.textContent === 'No channels yet.') observed.count++;
          }
        }
      }
    }).observe(document.body, { childList: true, subtree: true });
    return observed;
  });
  const emptyCount = () => emptyAnnouncements.evaluate(({ count }) => count);
  async function retryWith(outcome: 'error' | 'empty') {
    let release!: () => void;
    pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    failed = outcome === 'error';
    const priorError = failed ? await failure.elementHandle() : null;
    const before = reads;
    try {
      await refresh.press('Enter');
      await expect.poll(() => reads).toBe(before + 1);
      await expect(refresh).toHaveAttribute('aria-disabled', 'true');
      if (outcome === 'empty') {
        // The previous polite announcement can expire while this request is still held.
        await page.clock.fastForward(7_500);
        await expect(empty).toHaveCount(0);
        expect(await emptyCount()).toBe(1);
      } else {
        await expect(failure).toHaveCount(1);
      }
      await expect(refresh).toBeFocused();
    } finally {
      release();
    }
    await expect(refresh).toHaveAttribute('aria-disabled', 'false');
    await expect(refresh).toBeFocused();
    if (priorError) {
      await expect.poll(() => priorError.evaluate((node) => node.isConnected)).toBe(false);
      await expect(failure).toHaveCount(1);
      await priorError.dispose();
    } else {
      await expect(empty).toHaveCount(1);
      expect(await emptyCount()).toBe(2);
    }
  }
  await retryWith('error');
  failed = false;
  await refresh.press('Enter');
  await expect(empty).toHaveCount(1);
  expect(await emptyCount()).toBe(1);
  await expect(failure).toHaveCount(0);
  await expect(announcer.getByText(message, { exact: true })).toHaveCount(0);
  await retryWith('empty');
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
