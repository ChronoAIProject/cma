import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const recoveryViewports = [
  { width: 1440, height: 900 },
  ...[320, 321, 360, 390].flatMap((width) =>
    [568, 569, 600, 667, 844].map((height) => ({ width, height })),
  ),
  { width: 320, height: 440 },
  { width: 195, height: 422 },
];

const recoveryScenarios = (['light', 'dark'] as const).flatMap((theme) =>
  (['short', 'long'] as const).map((length) => ({ theme, length })),
);

for (const { theme, length } of recoveryScenarios) {
  test(`LOCAL ${theme} preserves a late refused queued edit and Composer space with a ${length} edit`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    const original = 'Review the handoff notes.';
    const edit = 'Review the handoff notes and include the remaining items.\n'
      .repeat(length === 'long' ? 30 : 1)
      .trimEnd();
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
      await page.setViewportSize({ width: 320, height: 568 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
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
      await expect(page.getByText(original, { exact: true })).toBeVisible();
      const toolbar = page.locator('.agent-composer__controls');
      const copy = saved.getByRole('button', { name: 'Copy edit' });
      const dismiss = saved.getByRole('button', { name: 'Dismiss draft' });
      const measures: {
        width: number;
        height: number;
        textHeight: number;
        lineHeight: number;
      }[] = [];
      for (const size of recoveryViewports) {
        const name = `${size.width}x${size.height}`;
        await test.step(name, async () => {
          await page.setViewportSize(size);
          await saved.evaluate((area) => {
            area.scrollTop = 0;
          });
          const field = await composer.evaluate((element) => {
            const { lineHeight, paddingTop, paddingBottom } = getComputedStyle(element);
            return {
              textHeight: element.clientHeight - parseFloat(paddingTop) - parseFloat(paddingBottom),
              lineHeight: parseFloat(lineHeight),
            };
          });
          measures.push({ ...size, ...field });
          expect(field.textHeight).toBeGreaterThanOrEqual(field.lineHeight);
          await expect(composer).toBeInViewport({ ratio: 1 });
          await expect(toolbar).toBeInViewport({ ratio: 1 });
          const overflowing = await saved.evaluate((area) => area.scrollHeight > area.clientHeight);
          if (size.width === 1440) expect(overflowing).toBe(false);
          await copy.click({ trial: true });
          await dismiss.click({ trial: true });
          if (overflowing)
            expect(await saved.evaluate((area) => area.scrollTop)).toBeGreaterThan(0);
          await expect(composer).toBeInViewport({ ratio: 1 });
          await expect(toolbar).toBeInViewport({ ratio: 1 });
          if (['1440x900', '390x844', '321x568', '320x569'].includes(name))
            await page.screenshot({
              path: info.outputPath(`${name}.png`),
              animations: 'disabled',
            });
        });
      }
      await info.attach('composer-heights', {
        body: JSON.stringify(measures),
        contentType: 'application/json',
      });
      expect(attempts).toBe(1);
      expect(fixture.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      releaseRefusal();
      await fixture.close(page);
    }
  });
}

test('LOCAL blocks another queued edit until the refused draft is dismissed', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.queued.enabled = true;
  fixture.queued.admit('Original queued text');
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  const attempts: unknown[] = [];
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/responses/resp_1/queued-input', (route) => {
      attempts.push(route.request().postDataJSON());
      return route.fulfill({
        status: 409,
        json: {
          error: {
            type: 'invalid_request_error',
            code: 'queued_input_not_admitted',
            message: 'The original edit was not admitted.',
            param: null,
          },
        },
      });
    });
    await page.goto('/agents/agt_contract');
    const opener = page.getByRole('button', { name: 'Edit queued message content' });
    const field = page.getByRole('textbox', { name: 'Queued message', exact: true });
    const unapplied = page.getByRole('textbox', { name: 'Unapplied edit', exact: true });
    await opener.click();
    await field.fill('Keep this edit');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(unapplied).toHaveValue('Keep this edit');
    expect(attempts).toEqual([
      { source_command_id: 'cmd_1', expected_command_revision: 7, text: 'Keep this edit' },
    ]);
    fixture.queued.admit('Updated in another tab');
    fixture.queued.revision = 8;
    await page.reload();
    await expect(opener).toHaveText('Updated in another tab');
    await expect(unapplied).toHaveValue('Keep this edit');
    await expect(opener).toBeDisabled();
    await expect(page.getByRole('button', { name: 'Remove queued message 1' })).toBeEnabled();
    await expect(field).toHaveCount(0);
    expect(attempts).toHaveLength(1);
    await page.getByRole('button', { name: 'Dismiss draft' }).click();
    await expect(unapplied).toHaveCount(0);
    await opener.click();
    await expect(field).toHaveValue('Updated in another tab');
    expect(fixture.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});
