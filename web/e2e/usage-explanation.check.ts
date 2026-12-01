import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport } from './shell-layout.fixture';

const context =
  'Context: 21,264 / 258,400 (8%). Latest context usage reported by the model provider.';
const lifetime =
  'Input and output reported across all model calls for this Agent. Each call may include earlier context again.';
const billing =
  'Provider-reported input may include cache reads. Billed usage is unavailable here.';

for (const width of [390, 1600]) {
  test.describe(`${width}px Agent settings`, () => {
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
        const settings = page.getByRole('form', { name: 'Message Agent' }).getByRole('button', {
          name: /^Agent settings:/,
        });
        await expect(settings).toHaveAccessibleDescription(
          `${context} Total tokens: 186,625 (66,070 uncached input · 120,000 cached input · 555 output). ${lifetime} ` +
            `This turn: 63,218 uncached input · 0 cached input · 256 output. Usage from the model calls in this turn. ${billing}`,
        );
        const panel = page.getByRole('region', { name: 'Agent settings' });
        const open = async () => {
          await expect(panel).toBeHidden();
          if (width === 390) await settings.tap();
          else {
            await settings.focus();
            await settings.press('Enter');
            await expect(settings).toBeFocused();
          }
          await expect(settings).toHaveAttribute('aria-expanded', 'true');
          await expect(panel).toBeVisible();
        };
        const breakdown = panel.getByText(/Total tokens: 186,625/);
        const turn = panel.getByText(/This turn: 63,218/);
        const expectVisibleBreakdown = async () => {
          await expect(breakdown).toBeVisible();
          await expect(turn).toBeVisible();
          await insideViewport(breakdown);
          await insideViewport(turn);
          await expect(settings).not.toHaveAttribute('title', /.*/);
        };

        await open();
        await expect(breakdown).toContainText(
          '66,070 uncached input · 120,000 cached input · 555 output',
        );
        await expect(turn).toContainText('63,218 uncached input · 0 cached input · 256 output');
        await expectVisibleBreakdown();
        await page.screenshot({ path: info.outputPath('usage-known.png'), animations: 'disabled' });
        await settings.press('Enter');
        await expect(panel).toBeHidden();
        await expect(settings).toBeFocused();

        reportCache = false;
        await page.reload();
        await expect(settings).toHaveAccessibleDescription(
          `${context} Total tokens: 186,625 (186,070 input · 555 output · Cache split unknown). ${lifetime} ` +
            `This turn: 63,218 input · 256 output · Cache split unknown. Usage from the model calls in this turn. ${billing}`,
        );
        await open();
        await expect(breakdown).toContainText('186,070 input · 555 output · Cache split unknown');
        await expect(turn).toContainText('63,218 input · 256 output · Cache split unknown');
        await expectVisibleBreakdown();
        await page.screenshot({
          path: info.outputPath('usage-unknown.png'),
          animations: 'disabled',
        });
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      });
    }
  });
}
