import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL daily model budget refusal shows the server reset and restores the draft', async ({
  page,
  baseURL,
}) => {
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
    const message = page.getByRole('textbox', { name: 'Message', exact: true });
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    await message.fill(draft);
    await send.click();
    const feedback = page.getByRole('alert').filter({ hasText: 'daily model budget' });
    await expect(feedback).toContainText(/Jan 20.*14:35:00.*UTC/);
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
    await expect(page.getByText(/model billing account has insufficient credits/)).toBeVisible();
    await expect(page.getByText(draft, { exact: true })).toBeVisible();
    await expect(page.getByText('Synthetic provider detail', { exact: true })).toHaveCount(0);
    await expect(feedback).toHaveCount(0);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});
