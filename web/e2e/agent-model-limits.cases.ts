import { expect, test } from '@playwright/test';
import { limitFocusLayout, limitFocusLayouts } from './limit-focus-layout.fixture';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL credit refusal identifies the affected request with a positive personal balance', async ({
  context,
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const billingUrl = 'https://identity.example.test/billing';
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'user', content: 'Summarize the fixture.' });
  fixture.append({
    type: 'turn_failed',
    turn_sequence: 1,
    failure: { class: 'insufficient_credits', detail: 'Synthetic credit refusal' },
  });
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({
        json: {
          authenticated: true,
          subject: fixture.owner,
          display_name: fixture.owner,
          capabilities: ['use_own_sandboxes'],
          model_credits_management_url: billingUrl,
        },
      }),
    );
    await context.route(billingUrl, (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: '<h1>Personal billing</h1><p>Available credits: 8</p>',
      }),
    );
    await page.goto('/agents/agt_contract');
    const link = page.getByRole('link', { name: 'Check credits in NyxID (opens in a new tab)' });
    const card = page.getByRole('article').filter({ has: link });
    const [billing] = await Promise.all([context.waitForEvent('page'), link.click()]);
    await expect(billing.getByRole('heading', { name: 'Personal billing' })).toBeVisible();
    await expect(billing.getByText('Available credits: 8', { exact: true })).toBeVisible();
    await billing.close();
    await expect(
      card.getByRole('heading', { name: 'Not enough credits for this request', exact: true }),
    ).toBeVisible();
    await expect(
      card.getByText('Check the billing account used for this request and its available credits.', {
        exact: true,
      }),
    ).toBeVisible();
  } finally {
    await fixture.close(page);
  }
});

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
      const feedback = page.getByRole('alert').filter({ hasText: 'daily model budget' });
      await expect(feedback).toContainText(/Jan 20.*14:35:00.*UTC/);
      await expect(feedback).toBeFocused();
      await expect(feedback).toBeInViewport();
      await page.keyboard.press('Tab');
      await expect(feedback.getByRole('button', { name: 'Dismiss error' })).toBeFocused();
      await expect(message).toHaveValue(draft);
      await expect(send).toBeEnabled();
      await expect(page.getByRole('button', { name: 'Recover pending request' })).toHaveCount(0);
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
      await expect(
        page.getByRole('heading', { name: 'Not enough credits for this request' }),
      ).toBeVisible();
      await expect(page.getByText(draft, { exact: true })).toBeVisible();
      await expect(page.getByText('Synthetic provider detail', { exact: true })).toHaveCount(0);
      await expect(feedback).toHaveCount(0);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
