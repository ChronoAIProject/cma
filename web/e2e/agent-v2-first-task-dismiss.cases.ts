import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

test.describe('First task notice', () => {
  test.use({ hasTouch: true });
  for (const width of [1440, 390, 320]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL dismisses a first-task notice from the keyboard at ${width}px in ${theme}`, async ({
        page,
        baseURL,
        browserName,
      }, info) => {
        const fixture = new LocalAgentV2();
        fixture.boundary.agent = {
          ...fixture.boundary.agent,
          status: 'ready',
          first_message: {
            purpose: 'task',
            state: 'failed',
            queued_at: fixture.started,
            failed_at: fixture.started,
            turn_sequence: 1,
          },
        };
        const failure = page.getByText('First task failed', { exact: true });
        const close = page.getByRole('button', { name: 'Dismiss first task failure' });
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        try {
          await page.setViewportSize({
            width,
            height: width === 1440 ? 900 : width === 390 ? 844 : 568,
          });
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
          await fixture.route(page, baseURL!);
          await page.goto('/agents/agt_contract');
          await expect(failure).toBeVisible();
          const fieldBefore = await composer.boundingBox();
          const tab = browserName === 'webkit' && process.platform === 'darwin' ? 'Alt+Tab' : 'Tab';
          await close.focus();
          await page.keyboard.press('Shift+' + tab);
          await expect(close).not.toBeFocused();
          await page.keyboard.press(tab);
          await expect(close).toBeFocused();
          if (width < 1440) {
            const closeBounds = await close.boundingBox();
            const titleBounds = await failure.boundingBox();
            expect(closeBounds?.width).toBeGreaterThanOrEqual(44);
            expect(closeBounds?.height).toBeGreaterThanOrEqual(44);
            expect(closeBounds?.y).toBe(titleBounds?.y);
          }
          await info.attach('notice-open', {
            body: await page.screenshot({ fullPage: true }),
            contentType: 'image/png',
          });
          if (width < 1440 && theme === 'dark') await close.tap();
          else await page.keyboard.press(theme === 'light' ? 'Enter' : 'Space');
          await expect(failure).toHaveCount(0);
          await expect(composer).toBeFocused();
          await expect.poll(() => composer.boundingBox()).toEqual(fieldBefore);
          await page.reload();
          await expect(composer).toBeVisible();
          await expect.poll(() => fixture.streams.size).toBe(1);
          await expect(failure).toHaveCount(0);
          await info.attach('notice-dismissed', {
            body: await page.screenshot({ fullPage: true }),
            contentType: 'image/png',
          });
          if (width === 390 && theme === 'light') {
            const reopened = await page.context().newPage();
            try {
              await fixture.route(reopened, baseURL!);
              await reopened.goto('/agents/agt_contract');
              await expect(reopened.getByRole('textbox', { name: 'Message' })).toBeVisible();
              await expect.poll(() => fixture.streams.size).toBe(2);
              await expect(reopened.getByText('First task failed', { exact: true })).toHaveCount(0);
            } finally {
              await reopened.close();
            }
          }

          fixture.append({ type: 'turn_started', turn_sequence: 1 });
          fixture.append({
            type: 'message',
            role: 'assistant',
            content: 'A saved partial result.',
          });
          fixture.append({
            type: 'turn_failed',
            turn_sequence: 1,
            failure: {
              class: 'upstream_timeout',
              detail: 'The example task stopped before it finished.',
            },
          });
          await page.reload();
          await expect(page.getByText('A saved partial result.', { exact: true })).toBeVisible();
          await expect(
            page.getByRole('article', { name: 'Service request timed out' }),
          ).toBeVisible();
          await expect(failure).toHaveCount(0);
          expect(fixture.writes).toEqual([]);
          expect(fixture.boundary.writes).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
});
