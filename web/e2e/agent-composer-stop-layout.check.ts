import { expect, test, type Locator } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

async function bounds(locator: Locator) {
  const box = await locator.boundingBox();
  if (!box) throw new Error('Composer or transcript is missing');
  return box;
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [320, 360, 390, 430, 768, 1440]) {
    for (const draft of ['empty', 'long'] as const) {
      test(`LOCAL Stop keeps Composer geometry at ${width}px in ${theme} with the ${draft} draft`, async ({
        page,
        baseURL,
      }, info) => {
        if (!baseURL) throw new Error('Composer check requires a loopback preview');
        const fixture = new LocalAgentV2();
        fixture.queued.enabled = true;
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        fixture.append({ type: 'message', role: 'user', content: 'Review the checklist.' });
        let release!: () => void;
        const pending = new Promise<void>((resolve) => {
          release = resolve;
        });
        try {
          await page.setViewportSize({ width, height: width < 768 ? 844 : 900 });
          await page.emulateMedia({ reducedMotion: 'reduce' });
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
          await fixture.route(page, baseURL);
          await page.route('**/responses/resp_1/controls', async (route) => {
            if (route.request().method() === 'POST') await pending;
            await route.fallback();
          });
          await page.goto('/agents/agt_contract');
          const field = page.getByRole('textbox', { name: 'Message', exact: true });
          const activity = page.getByRole('region', { name: 'What the agent is working through' });
          const toolbar = page.locator('.agent-composer__controls');
          const stop = page.getByRole('button', { name: 'Stop response', exact: true });
          const action = toolbar.locator('.agent-composer__submit');
          const phase = activity.getByRole('status');
          const snapshot = async () => ({
            editor: await bounds(field),
            activity: await bounds(activity),
            toolbar: await bounds(toolbar),
            action: await bounds(action),
          });
          await expect(stop).toBeEnabled();
          await expect.poll(() => fixture.streams.size).toBe(1);
          fixture.live('text_delta', 'The first item is to confirm the schedule.');
          await expect(phase).toHaveText('Responding');
          await page.evaluate(() => document.fonts.ready.then(() => undefined));
          const text = draft === 'long' ? Array(30).fill('Review the checklist.').join('\n') : '';
          if (text) await field.fill(text);
          await expect(action).toBeEnabled();
          if (width === 390 || width === 1440)
            await page.screenshot({ path: info.outputPath(`${theme}-${draft}-ready.png`) });
          const before = await snapshot();

          if (text) await field.press('Escape');
          else await stop.click();
          await expect(phase).toHaveText('Stopping…');
          await expect(field).toHaveAccessibleDescription(/Draft only/);
          await expect(field).toHaveAttribute(
            'placeholder',
            'Keep a draft until sending is available',
          );
          await expect(action).toBeDisabled();
          if (width === 390 || width === 1440)
            await page.screenshot({ path: info.outputPath(`${theme}-${draft}-stopping.png`) });
          expect(await snapshot()).toEqual(before);
          if (width < 480) {
            expect(before.action.width).toBeGreaterThanOrEqual(44);
            expect(before.action.height).toBeGreaterThanOrEqual(44);
          }
          await expect(action).toBeInViewport({ ratio: 1 });
          await field.press('Enter');
          await expect(field).toHaveValue(text);
          expect(fixture.writes).toEqual([]);
          expect(fixture.errors).toEqual([]);
        } finally {
          release();
          await fixture.close(page);
        }
      });
    }
  }
}
