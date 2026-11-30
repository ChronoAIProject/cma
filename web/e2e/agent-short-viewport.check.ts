import { expect, test, type Locator } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const draft = Array.from({ length: 12 }, (_, index) => `Draft line ${index + 1}`).join('\n');
const scrolled = (target: Locator) => target.evaluate((element) => element.scrollTop);

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`conversation at ${width}px in ${theme}`, () => {
      test.use({
        viewport: { width, height: 844 },
        colorScheme: theme,
        isMobile: width === 390,
        hasTouch: width === 390,
      });

      test('keeps history usable while composing in a short viewport', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        fixture.append({ type: 'turn_started', turn_sequence: 1 });
        fixture.append({ type: 'message', role: 'user', content: 'Original question' });
        fixture.append({
          type: 'message',
          role: 'assistant',
          content: Array.from({ length: 30 }, (_, index) => `History paragraph ${index + 1}`).join(
            '\n\n',
          ),
        });
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        try {
          await page.emulateMedia({ reducedMotion: 'reduce' });
          await fixture.route(page, baseURL!);
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
          await page.goto('/agents/agt_contract');
          const field = page.getByRole('textbox', { name: 'Message', exact: true });
          const send = page.getByRole('button', { name: 'Send message', exact: true });
          const history = page.locator('.agent-surface__conversation');
          await expect(page.getByText('History paragraph 30', { exact: true })).toBeVisible();
          if (width === 390) await field.tap();
          else await field.click();
          await field.fill(draft);
          await expect(send).toBeEnabled();
          await history.evaluate((element) => {
            element.scrollTop = 100;
          });
          await expect.poll(() => scrolled(history)).toBe(100);
          await page.screenshot({ path: info.outputPath('before.png') });

          for (const height of [460, 420, 844]) {
            await page.setViewportSize({ width, height });
            await expect
              .poll(() => history.evaluate((element) => element.clientHeight))
              .toBeGreaterThanOrEqual(64);
            await expect(field).toHaveValue(draft);
            await expect(field).toBeFocused();
            await expect.poll(() => scrolled(history)).toBe(100);
            await expect(field).toBeInViewport();
            await expect(send).toBeInViewport({ ratio: 1 });
            await send.click({ trial: true });
            await expect
              .poll(() =>
                history.evaluate((element) => element.scrollHeight - element.clientHeight),
              )
              .toBeGreaterThan(100);
            await page.screenshot({ path: info.outputPath(`${height}.png`) });
          }
          if (width === 390) {
            // Exercise the keyboard geometry used when the layout viewport keeps its height.
            await page.evaluate(() => {
              const viewport = window.visualViewport!;
              Object.defineProperty(viewport, 'height', { configurable: true, value: 420 });
              viewport.dispatchEvent(new Event('resize'));
            });
            await expect
              .poll(async () => (await send.boundingBox())!.y + (await send.boundingBox())!.height)
              .toBeLessThanOrEqual(420);
            await expect
              .poll(() => history.evaluate((element) => element.clientHeight))
              .toBeGreaterThanOrEqual(64);
            await expect(field).toHaveValue(draft);
            await expect(field).toBeFocused();
            await expect.poll(() => scrolled(history)).toBe(100);
            await page.screenshot({ path: info.outputPath('visual-viewport-only.png') });

            await field.blur();
            await expect
              .poll(async () => {
                const button = (await send.boundingBox())!;
                return button.y + button.height;
              })
              .toBeLessThanOrEqual(420);

            await page.evaluate(() => {
              const viewport = window.visualViewport!;
              Reflect.deleteProperty(viewport, 'height');
              viewport.dispatchEvent(new Event('resize'));
            });
            await expect.poll(async () => (await send.boundingBox())!.y).toBeGreaterThan(420);
            await expect(field).toHaveValue(draft);
            await expect.poll(() => scrolled(history)).toBe(100);
          }
          expect(fixture.writes).toHaveLength(0);
          expect(fixture.errors).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    });
  }
}
