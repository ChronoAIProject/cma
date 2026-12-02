import { expect, test } from '@playwright/test';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../../build/fixtures/eventGateway';
import { LocalStartup } from '../agent-startup-fixtures';

test('service selection follows access refusal and a fresh sign-in', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('Missing fixture server URL');
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  let signedIn = false;
  let sessionReads = 0;
  await page.route(`${baseURL}/auth/session`, (route) => route.fulfill({ json: cmaSession }));
  await page.route(`${baseURL}/auth/login?*`, (route) => {
    signedIn = true;
    return route.fulfill({ status: 302, headers: { location: '/event-gateway' } });
  });
  await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith('/auth/session')) {
      sessionReads += 1;
      return signedIn
        ? route.fulfill({ json: gatewaySession })
        : route.fulfill({ status: 401, json: { detail: 'Authentication required' } });
    }
    expect(signedIn).toBe(true);
    if (path.endsWith('/v1/channels'))
      return route.fulfill({ json: { items: [teamChannel], next_cursor: null } });
    if (path.endsWith('/v1/channel-capabilities'))
      return route.fulfill({ json: channelCapabilities });
    expect(path).toMatch(/\/v1\/connections$/);
    return route.fulfill({ json: { items: [] } });
  });

  await page.goto('/agent-manager');
  await page.getByRole('button', { name: 'Service: Agent Manager' }).click();
  await page.getByRole('menuitemradio', { name: 'Event Gateway' }).click();
  const signIn = page.getByRole('link', { name: 'Sign in with NyxID' });
  await expect(signIn).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect(signIn).toBeVisible();
  expect(sessionReads).toBe(1);
  await signIn.click();
  await expect(
    page.getByRole('treeitem', { name: new RegExp(teamChannel.definition.name) }),
  ).toBeVisible();
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
