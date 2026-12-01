import { expect, test } from '@playwright/test';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { channelCapabilities, gatewaySession } from '../build/fixtures/eventGateway';

const redirectEnabled = process.env.VITE_DENIED_AGENT_HOME_ENABLED === 'true';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL denied Agent deep link from Event Gateway at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const agentPath = '/agents/agt_denied';
      const agentRead = `/api/v1${agentPath}`;
      await page.setViewportSize({ width, height: 850 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
        const { pathname } = new URL(route.request().url());
        expect(route.request().method()).toBe('GET');
        if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
        if (pathname.endsWith('/v1/channel-capabilities'))
          return route.fulfill({ json: channelCapabilities });
        expect(pathname).toMatch(/\/v1\/(channels|connections)$/);
        return route.fulfill({ json: { items: [], next_cursor: null } });
      });
      await page.route(`${baseURL}/api/v1/bots`, (route) =>
        route.fulfill({ json: { items: [], next_after: null } }),
      );
      const accessRead = '/api/v1/resource-access/agent/agt_denied';
      await page.route(
        (url) => url.origin === baseURL && [agentRead, accessRead].includes(url.pathname),
        (route) => {
          expect(route.request().method()).toBe('GET');
          return route.fulfill({
            status: 404,
            contentType: 'application/problem+json',
            json: recorded('agents.json', 'agent-missing'),
          });
        },
      );
      await page.goto('/event-gateway');
      const gatewayHeading = page.getByRole('heading', { name: 'Connect events to action' });
      await expect(gatewayHeading).toBeVisible();
      const denial = page.waitForResponse(
        (response) => new URL(response.url()).pathname === agentRead && response.status() === 404,
      );
      await page.goto(agentPath);
      await denial;

      const destination = redirectEnabled ? '/agent-manager' : agentPath;
      await expect(page).toHaveURL(`${baseURL}${destination}`);
      expect(await page.evaluate(() => location.pathname)).toBe(destination);
      await expect(gatewayHeading).toHaveCount(0);
      await expect(page.getByRole('navigation', { name: 'Event Gateway navigation' })).toHaveCount(
        0,
      );
      const agentSurface = redirectEnabled
        ? '.agent-surface'
        : '.agent-surface:not(.agent-surface--error)';
      await expect(page.locator(agentSurface)).toHaveCount(0);
      await expect(page.getByRole('textbox', { name: 'Message Agent' })).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Sandbox details' })).toHaveCount(0);
      if (redirectEnabled) {
        await expect(
          page.locator('[data-task-home]').getByRole('heading', { level: 1 }),
        ).toBeVisible();
      } else {
        await expect(page.getByRole('heading', { name: 'Agent unavailable' })).toBeVisible();
      }

      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
      await expect(page.getByRole('button', { name: 'Service: Agent Manager' })).toBeVisible();
      await page.screenshot({ path: info.outputPath('agent-manager.png'), animations: 'disabled' });

      await page.goBack();
      await expect(page).toHaveURL(`${baseURL}/event-gateway`);
      await expect(gatewayHeading).toBeVisible();
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
