import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport } from './shell-layout.fixture';

for (const width of [1440, 390]) {
  test.describe(`${width}px composer usage`, () => {
    test.use({
      hasTouch: width === 390,
      viewport: { width, height: width === 390 ? 844 : 900 },
    });
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL one composer context ring at ${width}px in ${theme} mode`, async ({
        page,
        baseURL,
      }, info) => {
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        const usage = {
          agent_id: 'agt_contract',
          through_seq: 0,
          input_tokens: 186_070,
          cached_input_tokens: 120_000,
          output_tokens: 555,
          context_used: 34_000,
          context_window: 100_000,
          current_turn: {
            turn_sequence: 3,
            input_tokens: 63_218,
            cached_input_tokens: 0,
            output_tokens: 256,
          },
        };
        let sample: 'typical' | 'large' | 'unknown' = 'typical';
        await page.route('**/api/v1/agents/agt_contract/usage', (route) =>
          route.fulfill({
            json:
              sample === 'typical'
                ? usage
                : sample === 'large'
                  ? {
                      ...usage,
                      input_tokens: 14_600_000,
                      output_tokens: 125_000,
                      cached_input_tokens: 12_000_000,
                      current_turn: {
                        ...usage.current_turn,
                        input_tokens: 1_460_000,
                        cached_input_tokens: 1_250_000,
                        output_tokens: 6_750,
                      },
                    }
                  : {
                      ...usage,
                      cached_input_tokens: undefined,
                      context_window: undefined,
                      current_turn: undefined,
                    },
          }),
        );
        const form = page.getByRole('form', { name: 'Message Agent' });
        const ring = form.getByRole('button', { name: /^Context usage:/ });
        const popover = page.getByRole('dialog', { name: 'Composer usage' });
        const capture = (state: string) =>
          page.screenshot({
            path: info.outputPath(`${state}-${width}-${theme}.png`),
            animations: 'disabled',
          });
        const open = async () => {
          if (width === 390) await ring.tap();
          else await ring.hover();
          await expect(popover).toBeVisible();
          await insideViewport(popover);
          await expect
            .poll(() =>
              popover.evaluate((card) => {
                const { left, top, width, height } = card.getBoundingClientRect();
                return (
                  card.checkVisibility({ opacityProperty: true }) &&
                  card.contains(document.elementFromPoint(left + width / 2, top + height / 2))
                );
              }),
            )
            .toBe(true);
          await expect(popover.locator('dt')).toHaveText(['Context', 'This turn', 'Agent total']);
        };
        await page.goto('/agents/agt_contract');
        await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
        await expect(ring).toHaveAccessibleName('Context usage: 34%');
        await expect(ring).toHaveText('34%');
        await expect(form.getByRole('button', { name: 'Turn token usage' })).toHaveCount(0);
        await expect(popover).toHaveCount(0);
        await insideViewport(ring);
        expect((await ring.boundingBox())?.width).toBe(44);
        expect((await ring.boundingBox())?.height).toBe(44);
        await capture('closed');

        await open();
        await expect(popover).toContainText('34,000 / 100,000 (34%)');
        await expect(popover).toContainText('63,218 input · 256 output');
        await expect(popover).toContainText('0 cached input');
        await expect(popover).toContainText('186,625 tokens');
        await capture('open');
        if (width === 390) {
          await ring.tap();
          await expect(popover).toHaveCount(0);
        } else {
          await popover.hover();
          await expect(ring).toHaveAttribute('aria-expanded', 'true');
          await page.mouse.move(0, 0);
          await expect(popover).toHaveCount(0);
          await ring.focus();
          await expect(popover).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(popover).toHaveCount(0);
          await expect(ring).toBeFocused();
          await page.keyboard.press('Enter');
          await expect(popover).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(popover).toHaveCount(0);
        }

        sample = 'large';
        await page.reload();
        await expect(ring).toHaveAccessibleName('Context usage: 34%');
        await open();
        await expect(popover).toContainText('1,460,000 input · 6,750 output');
        await expect(popover).toContainText('1,250,000 cached input');
        await expect(popover).toContainText('14,725,000 tokens');
        await capture('large');

        sample = 'unknown';
        await page.reload();
        await expect(ring).toHaveAccessibleName('Context usage: not reported');
        await expect(ring).toHaveText('–');
        await expect(ring).toHaveAccessibleDescription(/34,000.*limit not reported/i);
        await open();
        await expect(popover.getByText('Not reported', { exact: true })).toBeVisible();
        await expect(popover).toContainText('Cache split unknown');
        await capture('unknown');
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    }
  });
}
