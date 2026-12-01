import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const code = 'const count = 2;\n  console.log(count);';
const denied = 'Copy failed. Select and copy the code above.';

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`LOCAL code copy gives visible feedback and retries at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((appearance) => {
        localStorage.setItem('cma:appearance', appearance);
        Object.defineProperty(navigator, 'clipboard', {
          configurable: true,
          value: {
            readText: async () => 'Existing clipboard text',
            writeText: async () => {
              throw new DOMException('Clipboard write denied', 'NotAllowedError');
            },
          },
        });
      }, theme);
      const fixture = new LocalAgentV2();
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({
        type: 'message',
        role: 'assistant',
        content: ['```js', code, '```'].join('\n'),
      });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      try {
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        const block = page.locator('.message--assistant .code-block');
        const copy = block.getByRole('button', { name: 'Copy code', exact: true });
        const status = block.getByRole('status');
        const source = block.locator('pre code');

        await copy.click();
        await expect(status).toContainText('Copy failed');
        expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
          'Existing clipboard text',
        );
        await expect(status).toBeInViewport();
        expect((await status.boundingBox())?.height).toBeGreaterThan(1);
        await expect(status).toHaveText(denied);
        await expect(source).not.toHaveCSS('user-select', 'none');
        expect(
          await source.evaluate((element) => {
            const selection = window.getSelection()!;
            selection.selectAllChildren(element);
            return selection.toString().trimEnd();
          }),
        ).toBe(code);

        await page.evaluate(() => {
          navigator.clipboard.writeText = async (text) => {
            navigator.clipboard.readText = async () => text;
          };
        });
        await copy.click();
        await expect(status).toHaveText('Code copied');
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(code);
        await expect(page.getByText(denied)).toHaveCount(0);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
