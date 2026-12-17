import { expect, test } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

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

for (const notice of ['message', 'task'] as const) {
  for (const running of [false, true]) {
    for (const key of ['Enter', 'Escape'] as const) {
      test(`LOCAL ${key} after the first ${notice} notice clears during a ${running ? 'running' : 'finished'} turn`, async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalAgentV2();
        fixture.streamKeepAliveMs = 250;
        fixture.boundary.agent = {
          ...fixture.boundary.agent,
          status: 'ready',
          first_message: {
            purpose: 'task',
            state: 'failed',
            queued_at: fixture.started,
            failed_at: fixture.started,
            ...(notice === 'task' ? { turn_sequence: 1 } : {}),
          },
        };
        try {
          await page.setViewportSize({ width: 390, height: 844 });
          await fixture.route(page, baseURL!);
          await page.route('**/api/v2/agents/agt_contract/responses/resp_1/controls', (route) => {
            if (route.request().method() !== 'GET') return route.fallback();
            return route.fulfill({
              json: {
                object: 'cma.response.controls',
                response: { ...commandStatus(fixture.started), turn_sequence: 2 },
                target: { response_id: 'resp_1', turn_sequence: 2 },
                agent_revision: 10,
                target_active: true,
                runtime_support: { cancel: true, steer: true, resolve_approval: true },
              },
            });
          });
          await page.goto('/agents/agt_contract');
          const field = page.getByRole('textbox', { name: 'Message', exact: true });
          const draft = 'Keep this unsent draft.';
          const close = page.getByRole('button', { name: `Dismiss first ${notice} failure` });
          await expect.poll(() => fixture.streams.size).toBe(1);
          await field.fill(draft);
          await close.focus();
          await expect(close).toBeFocused();

          fixture.append({ type: 'first_message_changed', state: 'failed' });
          fixture.append(
            { type: 'turn_started', turn_sequence: 2 },
            { ...binding, turn_sequence: 2 },
          );
          fixture.append({ type: 'message', role: 'assistant', content: 'Saved follow-up.' });
          if (!running) fixture.append({ type: 'turn_completed', turn_sequence: 2 });
          await expect(close).toHaveCount(0);
          const action = page.getByRole('button', {
            name: running ? 'Queue message' : 'Send message',
            exact: true,
          });
          await expect(action).toBeEnabled();
          await page.keyboard.press(key);
          await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
          await expect(field).toHaveValue(draft);
          expect(fixture.writes).toEqual([]);
          expect(fixture.boundary.writes).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
}
