import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const notice = 'Partial reply · The beginning may be missing.';
const prefix = '```javascript\nfunction example() {\n';
const codeTail = '    const label = "你好 λ";\n    return label;\n}\n';
const suffix = `${codeTail}\`\`\`\n\n9. Review the result.`;
const code = `function example() {\n${codeTail}`;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const recovery of ['reload', 'reconnect'] as const) {
      test(`LOCAL partial reply after ${recovery} at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        fixture.append({ type: 'message', role: 'user', content: 'Show a Unicode code example.' });
        try {
          await page.setViewportSize({ width, height: 850 });
          await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
          await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
          await fixture.route(page, baseURL!);
          await page.goto('/agents/agt_contract');
          await expect.poll(() => fixture.streams.size).toBe(1);
          if (recovery === 'reload') {
            fixture.live('text_delta', prefix);
            await expect(page.locator('.message--assistant pre code')).toHaveText(
              'function example() {',
            );
            await page.reload();
          } else {
            const original = [...fixture.streams][0];
            fixture.endTails();
            await expect.poll(() => fixture.streams.has(original!)).toBe(false);
          }
          await expect.poll(() => fixture.streams.size).toBe(1);
          fixture.gap(1, 'reconnected');
          await expect(page.getByText(notice, { exact: true })).toHaveCount(0);
          fixture.live('text_delta', suffix);

          const reply = page.locator('.message--assistant');
          await expect(reply).toHaveCount(1);
          await expect(reply.getByText(notice, { exact: true })).toBeVisible();
          const announcement = page
            .locator('[data-live-announcer] [aria-live="polite"]')
            .getByRole('img', { name: notice, exact: true });
          const inert = await reply.evaluate((element) => element.closest('[inert]') !== null);
          if (inert) await expect(announcement).toHaveCount(0);
          else await expect(announcement).toBeAttached();
          const content = reply.locator('.agent-content');
          const partial = content.locator('p');
          await expect(partial).toHaveCount(1);
          expect(await partial.textContent()).toBe(suffix);
          await expect(partial).toHaveCSS('white-space', 'pre-wrap');
          await expect(content.locator('pre, ol')).toHaveCount(0);
          const caret = content.locator('[data-streaming-caret]');
          await expect(caret).toBeVisible();
          await expect(partial.locator('[data-streaming-caret]:last-child')).toHaveCount(1);
          await expect(caret).toHaveAttribute('aria-hidden', 'true');
          await expect(caret).toHaveCSS('animation-name', 'none');
          await reply.evaluate((element) => element.setAttribute('data-test-original-reply', ''));
          await page.screenshot({ path: info.outputPath('partial.png'), animations: 'disabled' });

          fixture.append({ type: 'message', role: 'assistant', content: prefix + suffix });
          fixture.append({ type: 'turn_completed', turn_sequence: 1 });
          const expectRecorded = async () => {
            await expect(reply).toHaveCount(1);
            await expect(reply.locator('pre code')).toHaveCount(1);
            expect(await reply.locator('pre code').textContent()).toBe(code);
            await expect(reply.locator('ol')).toHaveAttribute('start', '9');
            await expect(reply.getByText(notice, { exact: true })).toHaveCount(0);
            await expect(caret).toHaveCount(0);
          };
          await expectRecorded();
          await expect(reply).toHaveAttribute('data-test-original-reply', '');
          await page.screenshot({ path: info.outputPath('recorded.png'), animations: 'disabled' });

          await page.reload();
          await expectRecorded();
          expect(fixture.writes).toEqual([]);
          expect(fixture.boundary.unexpected).toEqual([]);
          expect(fixture.boundary.errors).toEqual([]);
          expect(fixture.errors).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
}
