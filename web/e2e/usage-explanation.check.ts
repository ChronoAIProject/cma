import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport } from './shell-layout.fixture';

const context = [
  'Context usage',
  '21,264 / 258,400 (8%)',
  'Latest context usage reported by the model provider.',
];
const lifetime =
  'Input and output reported across all model calls for this Agent. Each call may include earlier context again.';
const billing =
  'Provider-reported input may include cache reads. Billed usage is unavailable here.';

for (const width of [390, 1600]) {
  test.describe(`${width}px composer usage`, () => {
    test.use({ hasTouch: width === 390, viewport: { width, height: 900 } });
    for (const theme of ['light', 'dark']) {
      test(`LOCAL model usage cache split at ${width}px in ${theme} mode`, async ({
        page,
        baseURL,
      }, info) => {
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        await page.clock.install();
        let reportCache = true;
        await page.route('**/api/v1/agents/agt_contract/usage', (route) =>
          route.fulfill({
            json: {
              agent_id: 'agt_contract',
              through_seq: 0,
              input_tokens: 186070,
              cached_input_tokens: reportCache ? 120000 : undefined,
              output_tokens: 555,
              context_used: 21264,
              context_window: 258400,
              current_turn: {
                turn_sequence: 3,
                input_tokens: 63218,
                cached_input_tokens: reportCache ? 0 : undefined,
                output_tokens: 256,
              },
            },
          }),
        );
        await page.route('**/api/v1/agents/agt_contract/models', (route) =>
          route.fulfill({ json: { models: [{ id: 'gpt-6', label: 'GPT-6', available: true }] } }),
        );
        await page.goto('/agents/agt_contract');
        await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
        const form = page.getByRole('form', { name: 'Message Agent' });
        const contextButton = form.getByRole('button', { name: 'Context usage', exact: true });
        const tokenButton = form.getByRole('button', { name: 'Turn token usage', exact: true });
        const tooltip = page.getByRole('tooltip');
        for (const cacheKnown of [true, false]) {
          if (!cacheKnown) {
            reportCache = false;
            await page.reload();
          }
          const split = cacheKnown
            ? '66,070 uncached input · 120,000 cached input · 555 output'
            : '186,070 input · 555 output · Cache split unknown';
          const turnCache = cacheKnown
            ? '63,218 uncached input · 0 cached input'
            : 'Cache split unknown';
          const tokens = [
            'This turn',
            '63,218 input · 256 output',
            turnCache,
            'Usage from the model calls in this turn.',
            'Agent total',
            '186,625',
            split,
            lifetime,
            billing,
          ];
          await expect(contextButton).toHaveText('8%');
          await expect(tokenButton).toHaveText('63.2k256');
          for (const [button, lines] of [
            [contextButton, context],
            [tokenButton, tokens],
          ] as const) {
            await insideViewport(button);
            await expect(button).not.toHaveAttribute('title', /.*/);
            for (const line of lines)
              await expect(button).toHaveAccessibleDescription(
                new RegExp(line.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')),
              );
            if (width === 390) await button.tap();
            else await button.hover();
            await expect(tooltip).toBeVisible();
            for (const line of lines) await expect(tooltip).toContainText(line);
            await insideViewport(tooltip);
            if (width !== 390) {
              await tooltip.hover();
              // Stay over the details past the trigger's pointer-leave delay.
              await page.clock.runFor(300);
              await expect(tooltip).toBeVisible();
              await expect(button).toHaveAttribute('aria-expanded', 'true');
            }
            if (button === tokenButton) {
              await page.screenshot({
                path: info.outputPath(cacheKnown ? 'usage-known.png' : 'usage-unknown.png'),
                animations: 'disabled',
              });
            }
            if (width === 390) await button.tap();
            else await page.mouse.move(0, 0);
            await expect(tooltip).toBeHidden();
          }
        }
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      });
    }
  });
}
