import { expect, test } from '@playwright/test';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../../build/fixtures/eventGateway';
import type { Bot } from '../../src/api-client';
import { LocalStartup, recorded } from '../agent-startup-fixtures';

test('Gateway retains capability discovery while navigating to a consumer', async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error('Missing fixture server URL');
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
  let discoveryReads = 0;
  await page.route('**/api/event-gateway/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
    if (path.endsWith('/v1/channels')) {
      return route.fulfill({ json: { items: [teamChannel], next_cursor: null } });
    }
    if (path.endsWith('/v1/channel-capabilities')) {
      discoveryReads += 1;
      return route.fulfill({ json: channelCapabilities });
    }
    if (path.endsWith('/activity/stream')) {
      return route.fulfill({ contentType: 'text/event-stream', body: ': idle\n\n' });
    }
    return route.fulfill({ json: { items: [] } });
  });
  const bots = ['one', 'two'].map((id) => ({
    ...recorded<Bot>('bots.json', 'bots-get-success'),
    bot_id: id,
    name: 'Consumer ' + id,
  }));
  await page.route('**/api/v1/bots**', (route) => {
    const path = new URL(route.request().url()).pathname;
    return route.fulfill({
      json:
        path === '/api/v1/bots'
          ? { items: bots, next_after: null }
          : bots.find(({ bot_id }) => path === '/api/v1/bots/' + bot_id),
    });
  });

  await page.goto('/event-gateway');
  await page.getByRole('treeitem', { name: /^Team workspace/ }).click();
  const map = page.getByRole('region', { name: 'Delivery map' });
  await map.getByRole('button', { name: /^Toolsets: Event tools/ }).click();
  await expect(page.getByText('readEventContext', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await page.getByRole('button', { name: 'Consumers', exact: true }).click();
  const consumers = page.getByRole('tree', { name: 'Consumers' });
  const first = consumers.getByRole('treeitem', { name: /Consumer one/ });
  const second = consumers.getByRole('treeitem', { name: /Consumer two/ });
  await first.focus();
  await page.keyboard.press('ArrowDown');
  await expect(second).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(second).toHaveAttribute('aria-selected', 'true');
  await expect(page).toHaveURL(/\/bots\/two$/);
  expect(discoveryReads).toBe(1);
  expect(boundary.writes).toEqual([]);
});
