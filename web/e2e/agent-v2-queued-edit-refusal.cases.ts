import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL preserves a late refused queued edit through an assistant update and reload', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const original = 'Review the handoff notes.';
  const edit = 'Review the handoff notes and include the remaining items.';
  const assistant = 'I have an update on the handoff.';
  fixture.queued.enabled = true;
  fixture.queued.admit(original);
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  let releaseRefusal!: () => void;
  const refusal = new Promise<void>((resolve) => {
    releaseRefusal = resolve;
  });
  let attempts = 0;
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/responses/resp_1/queued-input', async (route) => {
      attempts += 1;
      await refusal;
      await route.fulfill({
        status: 422,
        json: {
          error: {
            type: 'invalid_request_error',
            code: 'invalid_queued_input_request',
            message: 'Invalid queued edit.',
            param: 'body',
          },
        },
      });
    });
    await page.goto('/agents/agt_contract');
    const composer = page.getByRole('textbox', { name: 'Message', exact: true });
    await composer.fill('Keep my separate draft');
    await page.getByRole('button', { name: 'Edit queued message content' }).click();
    await page.getByRole('textbox', { name: 'Queued message', exact: true }).fill(edit);
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect.poll(() => attempts).toBe(1);
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.append({ type: 'message', role: 'assistant', content: assistant });
    await expect(page.getByText(assistant, { exact: true })).toBeVisible();
    const pending = page.getByRole('textbox', { name: 'Edit awaiting confirmation' });
    await expect(pending).toHaveValue(edit);
    releaseRefusal();
    await expect(pending).toHaveCount(0);

    const saved = page.getByRole('region', { name: 'Unapplied queued edits' });
    for (const phase of ['live', 'reloaded']) {
      if (phase === 'reloaded') await page.reload();
      await expect
        .soft(saved.getByRole('textbox', { name: 'Unapplied edit' }), phase)
        .toHaveValue(edit, { timeout: 2000 });
      await expect(composer).toHaveValue('Keep my separate draft');
    }
    expect(attempts).toBe(1);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    releaseRefusal();
    await fixture.close(page);
  }
});
