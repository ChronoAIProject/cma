import { expect, test } from '@playwright/test';
import { limitFocusLayout, limitFocusLayouts } from './limit-focus-layout.fixture';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const layout of limitFocusLayouts) {
  test(`LOCAL daily model budget refusal retains focus and draft at ${layout.width}px in ${layout.theme}`, async ({
    page,
    baseURL,
  }) => {
    await limitFocusLayout(page, layout);
    const fixture = new LocalAgentV2();
    let requests = 0;
    const draft = 'Keep this model task until funding is available.';
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/responses', (route) => {
        expect(route.request().method()).toBe('POST');
        return ++requests === 1
          ? route.fulfill({
              status: 402,
              json: {
                error: {
                  code: 'owner_budget_exhausted',
                  type: 'invalid_request_error',
                  param: null,
                  message:
                    "HTTP 402: The owner's model budget is exhausted. The daily window resets at 2027-01-20T14:35:00Z.",
                },
              },
            })
          : route.fallback();
      });
      await page.goto('/agents/agt_contract');
      await expect(page.locator('html')).toHaveCSS('color-scheme', layout.theme);
      const message = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await message.fill(draft);
      await expect(send).toBeEnabled();
      await send.press('Enter');
      const feedback = page.getByRole('region', { name: 'Message status', exact: true });
      await expect(feedback).toContainText('Not sent');
      await expect(feedback).toContainText('daily model budget');
      await expect(feedback).toContainText(/Jan 20.*14:35:00.*UTC/);
      // Whoever pressed Send with the keyboard stands at the reason. The text is one step further.
      await expect(feedback.getByRole('article')).toBeFocused();
      await expect(feedback).toBeInViewport();
      await page.keyboard.press('Tab');
      await expect(message).toBeFocused();
      await expect(message).toHaveValue(draft);
      await expect(send).toBeEnabled();
      expect(requests).toBe(1);
      expect(fixture.writes).toEqual([]);
      await send.click();
      await expect.poll(() => fixture.writes.length).toBe(1);

      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: draft });
      fixture.append({
        type: 'turn_failed',
        turn_sequence: 1,
        failure: { class: 'insufficient_credits', detail: 'Synthetic provider detail' },
      });
      await expect(page.getByRole('heading', { name: 'Out of model credits' })).toBeVisible();
      await expect(page.getByText(draft, { exact: true })).toBeVisible();
      await expect(page.getByText('Synthetic provider detail', { exact: true })).toHaveCount(0);
      await expect(feedback).toHaveCount(0);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
