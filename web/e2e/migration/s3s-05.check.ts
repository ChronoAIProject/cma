import { expect, test } from '@playwright/test';
import { fixtureReply } from '../../build/devFixtures';
import { agentId } from '../../build/fixtures/agent';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Agent draft survives reload at ${width}px in ${theme}`, async ({ page, baseURL }) => {
      const writes: string[] = [];
      const errors: string[] = [];
      page.on('pageerror', (error) => errors.push(error.message));
      await page.route('**/*', (route) => {
        const request = route.request();
        const url = new URL(request.url());
        if (url.origin !== baseURL) return route.abort();
        if (url.pathname.startsWith('/api/') && request.method() !== 'GET') {
          writes.push(request.method());
          return route.abort();
        }
        const reply = fixtureReply(request.method(), url.pathname, url.search);
        if (!reply) return route.continue();
        if ('stream' in reply)
          return route.fulfill({ contentType: 'text/event-stream', body: reply.stream });
        return route.fulfill({ status: reply.status, json: reply.json });
      });
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );

      await page.goto(`/agents/${agentId}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      if (width === 390) {
        const panel = page.getByRole('dialog', { name: 'Agent panel' });
        await expect(panel).toBeVisible();
        await panel.press('Escape');
        await expect(panel).toBeHidden();
      }
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(composer).toBeEditable();
      const draft = 'Unsaved fixture draft with Unicode 💬';
      await composer.click();
      await expect(composer).toBeFocused();
      await composer.fill(draft);
      await expect
        .poll(() =>
          page.evaluate(() =>
            Object.keys(sessionStorage).some((key) => key.startsWith('cma:agent-draft:')),
          ),
        )
        .toBe(true);

      await page.reload();
      await expect(composer).toHaveValue(draft);
      await expect(composer).toBeEditable();
      expect(writes).toEqual([]);
      expect(errors).toEqual([]);
    });
  }
}
