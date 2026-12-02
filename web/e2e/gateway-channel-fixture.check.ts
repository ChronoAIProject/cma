import { expect, test } from '@playwright/test';
import { fixtureReply } from '../build/devFixtures';
import { LocalStartup } from './agent-startup-fixtures';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL populated Gateway tree supports keyboard navigation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/api/event-gateway/**`, async (route) => {
        const request = route.request();
        const { pathname, search } = new URL(request.url());
        expect(request.method()).toBe('GET');
        const reply = fixtureReply(request.method(), pathname, search);
        if (!reply) throw new Error(`Missing Gateway fixture for ${pathname}`);
        if ('stream' in reply)
          return route.fulfill({ contentType: 'text/event-stream', body: reply.stream });
        expect(reply.status).toBe(200);
        return route.fulfill({ json: reply.json });
      });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.goto('/event-gateway');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);

      if (width === 390)
        await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
      const tree = page.getByRole('tree', { name: 'Channels', exact: true });
      const team = tree.getByRole('treeitem', { name: /^Team workspace/ });
      const review = tree.getByRole('treeitem', { name: /^Review workspace/ });
      await expect(team).toBeVisible();
      await expect(review).toBeVisible();
      await team.focus();
      await page.keyboard.press('ArrowDown');
      await expect(review).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(
        page.getByRole('main').getByRole('heading', { name: 'Review workspace', exact: true }),
      ).toBeVisible();
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
