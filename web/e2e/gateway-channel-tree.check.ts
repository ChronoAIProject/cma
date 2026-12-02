import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../build/fixtures/eventGateway';

const incidentChannel = {
  ...teamChannel,
  channel_id: 'channel-incident-fixture',
  record_id: 'record-incident-fixture',
  definition: { ...teamChannel.definition, name: 'Incident updates' },
};

for (const width of [390, 1600]) {
  for (const scheme of ['light', 'dark'] as const) {
    test(`LOCAL keyboard selects a populated channel row at ${width}px in ${scheme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
      const unexpected: string[] = [];
      await page.route('**/api/event-gateway/**', (route) => {
        const { pathname } = new URL(route.request().url());
        const method = route.request().method();
        if (method === 'GET') {
          if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
          if (pathname.endsWith('/v1/channels'))
            return route.fulfill({
              json: { items: [teamChannel, incidentChannel], next_cursor: null },
            });
          if (pathname.endsWith('/v1/channel-capabilities'))
            return route.fulfill({ json: channelCapabilities });
          if (pathname.endsWith('/v1/connections')) return route.fulfill({ json: { items: [] } });
          if (pathname.endsWith('/activity/stream'))
            return route.fulfill({ contentType: 'text/event-stream', body: ': fixture\n\n' });
        }
        unexpected.push(`${method} ${pathname}`);
        return route.abort();
      });

      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), scheme);
      await page.goto('/event-gateway');
      const toggle = page.getByRole('button', { name: 'Show navigation', exact: true });
      if (width === 390) await toggle.press('Enter');
      const tree = page.getByRole('tree', { name: 'Channels', exact: true });
      const first = tree.getByRole('treeitem', { name: /^Team workspace/ });
      const second = tree.getByRole('treeitem', { name: /^Incident updates/ });
      await expect(first).toBeVisible();
      await expect(second).toBeVisible();
      await first.focus();
      await page.keyboard.press('ArrowDown');
      await expect(second).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(
        page.getByRole('heading', { name: 'Incident updates', exact: true }),
      ).toBeVisible();
      if (width === 390) await toggle.press('Enter');
      await expect(second).toHaveAttribute('aria-selected', 'true');
      await expect(first).toHaveAttribute('aria-selected', 'false');
      await info.attach('populated-channels', {
        body: await tree.ariaSnapshot(),
        contentType: 'text/plain',
      });
      expect(unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
