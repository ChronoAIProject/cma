import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport } from './shell-layout.fixture';

const description =
  'Context: 21,264 / 258,400 (8%). Latest context usage reported by the model provider. ' +
  'Total tokens: 186,625 (186,070 input · 555 output). ' +
  'Input and output reported across all model calls for this Agent. Each call may include earlier context again. ' +
  'This turn: 63,218 input · 256 output. Usage from the model calls in this turn. ' +
  'Provider-reported input may include cache reads. Cache breakdown and billed usage are unavailable here.';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL model usage explanation at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      await page.route('**/api/v1/agents/agt_contract/usage', (route) =>
        route.fulfill({
          json: {
            agent_id: 'agt_contract',
            through_seq: 0,
            input_tokens: 186070,
            output_tokens: 555,
            context_used: 21264,
            context_window: 258400,
            current_turn: { turn_sequence: 3, input_tokens: 63218, output_tokens: 256 },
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
      await expect(settings).toHaveAccessibleDescription(description);
      await expect(settings).toHaveAttribute(
        'title',
        new RegExp('Each call may include earlier context again'),
      );
      await settings.focus();
      await expect(settings).toBeFocused();
      await insideViewport(settings);
      await page.screenshot({
        path: info.outputPath('usage-settings.png'),
        animations: 'disabled',
      });
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
