import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const defaultModel = { id: 'gpt-6', label: 'GPT-6', available: true };
const concreteModels = [
  { id: 'gpt-6.2-sol', label: 'GPT-6.2 (Sol)', available: true },
  { id: 'gpt-6.2-astra', label: 'GPT-6.2 (Astra)', available: true },
];

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    for (const selected of concreteModels) {
      test(`LOCAL ${selected.id} first response at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        const previous = selected.id === 'gpt-6.2-sol' ? '' : defaultModel.id;
        const initialLabel = previous === '' ? 'Provider default' : defaultModel.label;
        const originalSettings = {
          model: previous,
          reasoning_effort: 'high',
          permission_mode: 'autonomous',
        };
        let saved = originalSettings;
        const updates: unknown[] = [];
        try {
          await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
          await page.emulateMedia({ reducedMotion: 'reduce' });
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
          await fixture.route(page, baseURL!);
          await page.route('**/api/v1/agents/agt_contract/models', (route) =>
            route.fulfill({ json: { models: [defaultModel, ...concreteModels] } }),
          );
          await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
            const request = route.request();
            if (request.method() === 'PATCH') {
              const body: unknown = request.postDataJSON();
              updates.push(body);
              if (
                typeof body === 'object' &&
                body &&
                'model' in body &&
                typeof body.model === 'string'
              ) {
                saved = { ...saved, model: body.model };
              }
            } else {
              expect(request.method()).toBe('GET');
            }
            return route.fulfill({ json: saved });
          });
          await page.goto('/agents/agt_contract');
          await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
            theme === 'dark' ? 1 : 0,
          );
          await expect.poll(() => fixture.streams.size).toBe(1);
          const composer = page.getByRole('form', { name: 'Message Agent' });
          const summary = composer.getByRole('button', { name: /^Agent settings:/ });
          const chip = composer.getByRole('button', { name: /^Model and reasoning effort:/ });
          const card = page.getByRole('dialog', { name: 'Model and reasoning effort' });
          const model = card.getByRole('button', { name: 'Model', exact: true });
          const menu = page.getByRole('menu', { name: 'Model', exact: true });
          const apply = composer.getByRole('button', { name: 'Apply settings', exact: true });
          await summary.click();
          await expect(summary).toHaveText(`${initialLabel} · High`);
          await expect(chip).toHaveText(`${initialLabel} High`);
          await chip.click();
          await model.click();
          const current = menu.getByRole('menuitemradio', { checked: true });
          await expect(current).toContainText(initialLabel);
          for (const entry of concreteModels) {
            await expect(menu.getByRole('menuitemradio', { name: entry.label })).toBeEnabled();
          }
          await expect(menu).toBeInViewport({ ratio: 1 });
          await expect(apply).toHaveCount(0);
          expect(updates).toEqual([]);
          await page.screenshot({
            path: info.outputPath('model-picker.png'),
            animations: 'disabled',
          });

          await menu.getByRole('menuitemradio', { name: selected.label }).click();
          await expect(chip).toHaveText(`${selected.label} High`);
          await expect(model).toBeFocused();
          await apply.press('Enter');
          await expect(summary).toHaveText(`${selected.label} · High`);
          expect(updates).toEqual([{ ...originalSettings, model: selected.id }]);
          expect(fixture.writes).toEqual([]);
          await summary.click();
          await expect(summary).toHaveAttribute('aria-expanded', 'false');

          const input = 'Check the selected model.';
          await composer.getByRole('textbox', { name: 'Message', exact: true }).fill(input);
          const send = composer.getByRole('button', { name: 'Send message', exact: true });
          const stop = composer.getByRole('button', { name: 'Stop response', exact: true });
          await send.click();
          await expect
            .poll(() => fixture.writes.map(({ body }) => body))
            .toEqual([{ input, stream: true }]);
          fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
          fixture.append({ type: 'message', role: 'user', content: input });
          await expect(stop).toBeVisible();
          const answer = 'The selected model completed the first response.';
          fixture.live('text_delta', 'The selected model');
          await expect(page.locator('.message--assistant')).toContainText('The selected model');
          fixture.append({ type: 'message', role: 'assistant', content: answer });
          fixture.append({ type: 'turn_completed', turn_sequence: 1 });
          await expect(page.getByText(answer, { exact: true })).toBeVisible();
          await expect(stop).toHaveCount(0);
          await expect(send).toBeVisible();
          await expect(summary).toHaveText(`${selected.label} · High`);

          await page.reload();
          await summary.click();
          await expect(summary).toHaveText(`${selected.label} · High`);
          await chip.click();
          await model.click();
          await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveText(
            selected.label,
          );
          expect(updates).toHaveLength(1);
          await menu
            .getByRole('menuitemradio', { name: defaultModel.label, exact: true })
            .press('Enter');
          await expect(model).toBeFocused();
          await apply.press('Enter');
          await expect(summary).toHaveText(`${defaultModel.label} · High`);
          expect(updates).toEqual([
            { ...originalSettings, model: selected.id },
            { ...originalSettings, model: defaultModel.id },
          ]);
          expect(fixture.writes).toHaveLength(1);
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
