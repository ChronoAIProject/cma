import { expect, test, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../build/fixtures/eventGateway';
import { activityPage } from './redesign-channel.fixture';

type ErrorTrackingWindow = Window & { gatewayBrowserErrors: string[] };

export const strictBrowserTest = test.extend<{ rawBrowserErrors: void }>({
  rawBrowserErrors: [
    async ({ page }, use, info) => {
      await page.addInitScript(() => {
        const target = window as unknown as ErrorTrackingWindow;
        target.gatewayBrowserErrors = [];
        window.addEventListener('error', (event) =>
          target.gatewayBrowserErrors.push(event.message),
        );
      });
      await use();
      const errors = await page.evaluate(
        () => (window as unknown as ErrorTrackingWindow).gatewayBrowserErrors,
      );
      await info.attach('raw-browser-errors.json', {
        body: JSON.stringify(errors),
        contentType: 'application/json',
      });
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

export async function sectionDialog(page: Page, baseURL: string, theme: 'light' | 'dark') {
  const boundary = new LocalStartup();
  const name = 'Team updates with a long channel title and retained delivery information';
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
  await boundary.route(page, baseURL);
  await page.route(`${baseURL}/auth/session`, (route) => route.fulfill({ json: cmaSession }));
  await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
    const request = route.request();
    const { pathname } = new URL(request.url());
    if (request.method() === 'GET') {
      if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
      if (pathname.endsWith('/v1/channels'))
        return route.fulfill({
          json: {
            items: [
              {
                ...teamChannel,
                definition: {
                  ...teamChannel.definition,
                  name,
                  routing: {
                    ...teamChannel.definition.routing,
                    default_consumer: { name: 'assistant', label: name },
                  },
                },
              },
            ],
            next_cursor: null,
          },
        });
      if (pathname.endsWith('/v1/channel-capabilities'))
        return route.fulfill({ json: channelCapabilities });
      if (pathname.endsWith('/v1/connections')) return route.fulfill({ json: { items: [] } });
      if (pathname.endsWith('/activity/stream'))
        return route.fulfill({
          contentType: 'text/event-stream',
          body: `event: activity\ndata: ${JSON.stringify(activityPage())}\n\n`,
        });
    }
    boundary.unexpected.push(`${request.method()} ${pathname}`);
    return route.abort();
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/event-gateway');
  await page.getByRole('treeitem', { name: new RegExp(`^${name}`) }).click();
  const opener = page
    .getByRole('region', { name: 'Delivery map' })
    .getByRole('button', { name: new RegExp(`^Channel: ${name}`) });
  await opener.click();
  const dialog = page.getByRole('dialog', { name: 'Channel settings', exact: true });
  await expect(dialog).toBeVisible();
  const longTitleOpener = page
    .getByRole('region', { name: 'Delivery map' })
    .getByRole('button', { name: `Consumer: ${name}, cma_codex, Default consumer`, exact: true });
  return { boundary, dialog, opener, longTitleOpener, name };
}
