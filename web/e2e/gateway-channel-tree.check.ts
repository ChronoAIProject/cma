import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  reviewChannel,
  teamChannel,
} from '../build/fixtures/eventGateway';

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
      await page.route('**/api/event-gateway/**', async (route) => {
        const { pathname } = new URL(route.request().url());
        const method = route.request().method();
        if (method === 'GET') {
          if (pathname.endsWith('/auth/session')) {
            // Exercise the transition from the loading shell to the ready Gateway.
            await new Promise<void>((resolve) => setTimeout(resolve, 1500));
            return route.fulfill({ json: gatewaySession });
          }
          if (pathname.endsWith('/v1/channels'))
            return route.fulfill({
              json: { items: [teamChannel, reviewChannel], next_cursor: null },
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
      await expect(page.getByRole('region', { name: 'Channel workspace' })).toBeVisible();
      // On mobile the populated tree is mounted inside the closed drawer.
      await expect(
        page
          .getByRole('tree', { name: 'Channels', exact: true, includeHidden: true })
          .getByRole('treeitem', { includeHidden: true }),
      ).toHaveCount(2);
      await expect(page).toHaveTitle('Event Gateway · CMA');
      const toggle = page.getByRole('button', { name: 'Show navigation', exact: true });
      if (width === 390) await toggle.press('Enter');
      const tree = page.getByRole('tree', { name: 'Channels', exact: true });
      const first = tree.getByRole('treeitem', { name: /^Team workspace/ });
      const second = tree.getByRole('treeitem', { name: /^Review workspace/ });
      await expect(first).toBeVisible();
      await expect(second).toBeVisible();
      await first.focus();
      await page.keyboard.press('ArrowDown');
      await expect(second).toBeFocused();
      await page.keyboard.press('Enter');
      const destination = page.getByRole('heading', { name: 'Review workspace', exact: true });
      await expect(destination).toBeVisible();
      await expect(page).toHaveTitle('Review workspace · CMA');
      if (width === 390) {
        await expect(destination).toBeFocused();
        const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
        const refresh = drawer.getByRole('button', { name: 'Refresh channels', exact: true });
        const breadcrumb = page.getByRole('navigation', { name: 'Breadcrumb' });
        const focusChannelRow = async () => {
          await toggle.press('Enter');
          await expect(drawer).toBeVisible();
          await refresh.press('Tab');
          await expect(tree.locator(':focus')).toHaveAttribute('role', 'treeitem');
          await page.keyboard.press('Home');
          await page.keyboard.press('ArrowDown');
          await expect(second).toBeFocused();
        };
        await focusChannelRow();
        await page.keyboard.press('Escape');
        await expect(drawer).toBeHidden();
        await expect(toggle).toBeFocused();
        await focusChannelRow();
        await page.keyboard.press('Escape');
        await page.keyboard.press('Tab');
        await expect(drawer).toBeHidden();
        await expect(breadcrumb.getByRole('link', { name: 'Channels', exact: true })).toBeFocused();
        await toggle.press('Enter');
      } else {
        await expect(second).toBeFocused();
      }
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
