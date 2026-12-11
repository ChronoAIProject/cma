import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

test('LOCAL separate removal conflicts retain each message and retry its exact request', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  const queue = ['First queued message', 'Second queued message'].map((text, index) => ({
    response: {
      ...commandStatus(fixture.started),
      receipt: {
        ...commandStatus(fixture.started).receipt,
        agent_order: index + 1,
        response_id: `resp_${index + 1}`,
        command_id: `cmd_${index + 1}`,
      },
      status: 'queued',
      turn_sequence: null,
      observed_cursor: null,
      delivery: null,
    },
    command_revision: 7,
    text,
    editable: true,
  }));
  const writes: { target: string; key?: string; body: string | null }[] = [];
  const copy = "We couldn't confirm that this message was removed. It may still be sent.";
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/api/v2/agents/agt_contract/queued-inputs*', (route) =>
      route.fulfill({
        json: {
          object: 'cma.agent.queued_inputs',
          agent_id: 'agt_contract',
          data: queue,
          next_after: null,
        },
      }),
    );
    for (const { response } of queue)
      await page.route(`**/api/v2/commands/${response.receipt.command_id}`, (route) =>
        route.fulfill({ json: response }),
      );
    await page.route('**/responses/*/queued-cancellation', (route) => {
      const request = route.request();
      if (request.method() !== 'POST') return route.fallback();
      writes.push({
        target: new URL(request.url()).pathname,
        key: request.headers()['idempotency-key'],
        body: request.postData(),
      });
      return route.fulfill({
        status: 409,
        json: {
          error: {
            type: 'invalid_request_error',
            code: 'queued_response_cancellation_conflict',
            message:
              'The source command or current authority changed. Retry the original key and body.',
            param: null,
          },
        },
      });
    });
    await page.goto('/agents/agt_contract');
    const row = (index: number) =>
      page.getByRole('article', { name: `Queued message ${index}`, exact: true });
    const remove = (index: number) =>
      row(index).getByRole('button', { name: `Remove queued message ${index}`, exact: true });
    const retry = (index: number) =>
      row(index).getByRole('button', { name: 'Retry removal', exact: true });
    await expect(remove(1)).toBeEnabled();
    await remove(1).click();
    await expect(row(1).getByRole('alert')).toHaveText(copy);
    await expect(remove(2)).toBeEnabled();
    await expect(retry(2)).toHaveCount(0);
    await remove(2).click();
    for (const index of [1, 2]) {
      await expect(row(index).getByText(queue[index - 1]!.text, { exact: true })).toBeVisible();
      await expect(row(index).getByRole('alert')).toHaveText(copy);
      await expect(retry(index)).toHaveAccessibleDescription('Retry the saved removal.');
      await retry(index).focus();
      await expect(retry(index)).toBeFocused();
      await page.keyboard.press('Enter');
      await expect.poll(() => writes.length).toBe(index + 2);
      await expect(row(index).getByRole('alert')).toHaveText(copy);
      await expect(retry(index)).toBeEnabled();
    }
    await page.reload();
    for (const index of [1, 2]) {
      await expect(row(index).getByRole('alert')).toHaveText(copy);
      await expect(retry(index)).toBeEnabled();
    }
    expect(writes[0]!.key).toBeTruthy();
    expect(writes[1]!.key).toBeTruthy();
    expect(writes[1]!.key).not.toBe(writes[0]!.key);
    expect(writes.slice(2)).toEqual(writes.slice(0, 2));
  } finally {
    await fixture.close(page);
  }
});
