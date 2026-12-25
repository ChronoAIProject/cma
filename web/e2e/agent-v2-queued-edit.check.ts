import { test, expect } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';
import './agent-v2-queued-edit-focus.cases';
import './agent-v2-queued-edit-refusal.cases';

function startQueuedTurn(fixture: LocalAgentV2) {
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  const turnSequence = fixture.items.length + 1;
  const dispatched = { ...binding, turn_sequence: turnSequence };
  fixture.append({ type: 'turn_started', turn_sequence: turnSequence }, dispatched);
}

function dispatchQueuedMessage(fixture: LocalAgentV2, message: string) {
  startQueuedTurn(fixture);
  fixture.append({ type: 'message', role: 'user', content: message });
}

test('LOCAL queued dispatch waits for a Chinese composition and preserves the clipboard', async ({
  page,
  baseURL,
  browserName,
}) => {
  test.skip(browserName !== 'chromium', 'Chromium composition uses the DevTools input protocol');
  const fixture = new LocalAgentV2();
  const original = 'Review the handoff notes.';
  fixture.queued.enabled = true;
  fixture.queued.admit(original);
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  try {
    await page.setViewportSize({ width: 390, height: 440 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await page.evaluate(() => navigator.clipboard.writeText('Keep the clipboard'));
    await page.getByRole('button', { name: 'Edit queued message content' }).press('Enter');
    const field = page.getByRole('textbox', { name: 'Queued message', exact: true });
    await field.fill('');
    const keyboard = await page.context().newCDPSession(page);
    await keyboard.send('Input.imeSetComposition', {
      text: 'zhong',
      selectionStart: 5,
      selectionEnd: 5,
    });
    await expect(field).toHaveValue('zhong');
    await expect.poll(() => fixture.streams.size).toBe(1);
    dispatchQueuedMessage(fixture, original);
    const row = page.getByRole('article', { name: 'Retained message draft 1' });
    await expect(row).toBeVisible();
    await expect(field).toBeFocused();
    await keyboard.send('Input.insertText', { text: '中' });

    const card = row.getByRole('region', { name: 'Retained message draft', exact: true });
    await expect(card).toBeFocused();
    await expect(card.getByRole('region', { name: 'Retained draft' })).toHaveText('中');
    await page.keyboard.press('Space');
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('Keep the clipboard');
    await page.evaluate(() => {
      navigator.clipboard.writeText = async () => {
        throw new DOMException('Clipboard permission denied', 'NotAllowedError');
      };
    });
    await page.keyboard.press('Tab');
    const copy = card.getByRole('button', { name: 'Copy draft' });
    await expect(copy).toBeFocused();
    await page.keyboard.press('Space');
    const status = card.getByRole('status');
    await expect(status).toHaveText('Copy failed');
    await expect(status).toBeInViewport({ ratio: 1 });
    await expect(card.getByRole('button', { name: 'Dismiss' })).toBeInViewport({ ratio: 1 });
    await expect(card.getByRole('region', { name: 'Retained draft' })).toHaveText('中');
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const scenario of ['light', 'dark', 'dispatch then reload'] as const) {
  test(`LOCAL ${scenario}: preserve a conflicting queued edit through reload and original-key recovery`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
    );
    const edits: { key: string | undefined; body: unknown }[] = [];
    const text = 'Revised instruction\n保留原文';
    let conflict = true;
    let needsReview = false;
    /** The Agent has taken the message. Its turn begins as soon as the running one has ended. */
    const inReview = () => {
      const started = fixture.items.find((item) => item.response_binding?.command_id === 'cmd_1');
      return {
        ...commandStatus(fixture.started),
        turn_sequence: started?.response_binding?.turn_sequence ?? fixture.items.length + 2,
        observed_cursor: started ? fixture.items.length : null,
        delivery: 'recovery_required',
        review_required: true,
      };
    };
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/command-reviews*', (route) =>
        needsReview
          ? route.fulfill({
              json: {
                object: 'cma.agent.command_reviews',
                agent_id: 'agt_contract',
                data: [
                  {
                    command_id: 'cmd_1',
                    response_id: 'resp_1',
                    status: 'in_progress',
                    delivery: 'recovery_required',
                    review_required: true,
                  },
                ],
                next_after: null,
              },
            })
          : route.fallback(),
      );
      // The server reads this from the same record as the list of the reviews.
      await page.route('**/api/v2/commands/cmd_1', (route) =>
        needsReview ? route.fulfill({ json: inReview() }) : route.fallback(),
      );
      await page.route('**/responses/resp_1/queued-input', async (route) => {
        const body = route.request().postDataJSON() as {
          text: string;
          source_command_id: string;
          expected_command_revision: number;
        };
        edits.push({ key: route.request().headers()['idempotency-key'], body });
        if (conflict)
          return route.fulfill({
            status: 409,
            json: {
              error: {
                type: 'invalid_request_error',
                code: 'queued_input_conflict',
                message: 'The source command or current authority changed.',
                param: null,
              },
            },
          });
        // It had arrived before the Agent took the message, and this key keeps its first answer.
        await route.fulfill({
          json: {
            object: 'cma.response.queued_input',
            edit: {
              ...commandStatus(fixture.started, true),
              turn_sequence: null,
              observed_cursor: null,
              delivery: null,
            },
            response: inReview(),
            target: {
              response_id: 'resp_1',
              source_command_id: body.source_command_id,
              expected_command_revision: body.expected_command_revision,
            },
            command_revision: body.expected_command_revision + 1,
            text: body.text,
          },
        });
      });
      await page.goto('/agents/agt_contract');
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await composer.fill('Original queued message');
      await page.getByRole('button', { name: 'Queue message', exact: true }).click();
      await composer.fill('Keep my separate draft');
      await page.getByRole('button', { name: 'Edit queued message content' }).click();
      await page.getByRole('textbox', { name: 'Queued message', exact: true }).fill(text);
      await page.getByRole('button', { name: 'Save', exact: true }).click();
      const saved = page.getByRole('textbox', { name: 'Edit awaiting confirmation' });
      await expect(saved).toHaveValue(text);
      await page.reload();
      await expect(saved).toHaveValue(text);
      await expect(saved).toHaveAttribute('readonly', '');
      await expect(composer).toHaveValue('Keep my separate draft');
      if (scenario !== 'dispatch then reload')
        await expect(page.getByRole('button', { name: 'Remove queued message 1' })).toHaveCount(0);
      needsReview = true;
      // The list names only what the Agent has not taken.
      fixture.queued.enabled = false;
      await page.reload();
      const recovery = page.getByRole('article', { name: 'Queued message 1', exact: true });
      await expect(recovery.getByText('Needs review', { exact: true })).toBeVisible();
      await expect(page.getByRole('region', { name: 'Message status', exact: true })).toHaveCount(
        0,
      );
      await expect(recovery.getByRole('button', { name: 'Refresh status' })).toBeEnabled();
      await expect(saved).toHaveValue(text);
      await expect(page.getByText('Original queued message', { exact: true })).toHaveCount(1);
      expect(edits).toHaveLength(1);
      if (scenario === 'dispatch then reload') {
        const original = 'Original queued message';
        const transcript = page.locator('.message--user').getByText(original, { exact: true });
        const status = page.getByRole('region', { name: 'Message status', exact: true });
        const unapplied = page.getByRole('region', { name: 'Unapplied queued edits' });
        const edit = unapplied.getByRole('textbox', { name: 'Unapplied edit', exact: true });
        startQueuedTurn(fixture);
        await expect(recovery.getByText(original, { exact: true })).toBeVisible();
        await expect(transcript).toHaveCount(0);
        fixture.append({ type: 'message', role: 'user', content: original });
        // The conversation shows which text the Agent got, so the edit can only be refused now.
        for (const phase of ['live', 'reloaded']) {
          if (phase === 'reloaded') await page.reload();
          await expect(transcript).toBeVisible();
          await expect(status.getByText('Needs review', { exact: true })).toBeVisible();
          await expect(recovery).toHaveCount(0);
          await expect(edit).toHaveValue(text);
          await expect(edit).toHaveAttribute('readonly', '');
          await expect(unapplied.getByRole('button', { name: 'Copy edit' })).toBeEnabled();
        }
        await expect(composer).toHaveValue('Keep my separate draft');
        // Nothing that can still be pressed sends the edit or the message again.
        await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
        await expect(unapplied.getByRole('button')).toHaveText(['Copy edit', 'Dismiss draft']);
        await unapplied.getByRole('button', { name: 'Copy edit' }).click();
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(text);
        const buttons = ['Refresh status', 'Copy message', 'Dismiss'];
        await expect(status.getByRole('button')).toHaveText(buttons);
        const checked = page.waitForResponse('**/api/v2/commands/cmd_1');
        await status.getByRole('button', { name: 'Refresh status' }).click();
        await (await checked).finished();
        await expect(edit).toHaveValue(text);
        await unapplied.getByRole('button', { name: 'Dismiss draft' }).click();
        await expect(unapplied).toHaveCount(0);
        await expect(composer).toHaveValue('Keep my separate draft');
        expect(edits).toHaveLength(1);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
        return;
      }
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        scenario === 'dark',
      );
      const copy = recovery.getByRole('button', { name: 'Copy edit', exact: true });
      const recover = recovery.getByRole('button', { name: 'Retry edit', exact: true });
      for (const [width, height] of [
        [1440, 900],
        [390, 844],
        [320, 568],
      ] as const) {
        await page.setViewportSize({ width, height });
        const queue = page.getByRole('region', { name: 'Queued messages', exact: true });
        expect(await queue.evaluate((container) => container.scrollTop)).toBe(0);
        for (const button of [copy, recover]) {
          await expect(button).toBeInViewport({ ratio: 1 });
          await expect
            .poll(() =>
              button.evaluate((target) => {
                const { left, top, width, height } = target.getBoundingClientRect();
                return target.contains(
                  document.elementFromPoint(left + width / 2, top + height / 2),
                );
              }),
            )
            .toBe(true);
        }
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
        ).toBe(true);
        await page.screenshot({
          path: info.outputPath(`pending-edit-${scenario}-${width}.png`),
          animations: 'disabled',
        });
      }
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
      await copy.click();
      await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(text);
      await recover.click();
      await expect.poll(() => edits.length).toBe(2);
      await expect(saved).toHaveValue(text);
      await expect(recover).toBeEnabled();
      conflict = false;
      await recover.click();
      await expect(saved).toHaveCount(0);
      expect(edits).toHaveLength(3);
      expect(edits[0]!.body).toEqual({
        source_command_id: 'cmd_1',
        expected_command_revision: 7,
        text,
      });
      expect(edits[0]!.key).toBeTruthy();
      expect(edits[1]).toEqual(edits[0]);
      expect(edits[2]).toEqual(edits[0]);
      await expect(composer).toHaveValue('Keep my separate draft');
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL an edit whose answer was lost has arrived when the conversation shows its text', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const original = 'Review the handoff notes.';
  const revised = 'Review the handoff notes and list the open points.';
  fixture.queued.enabled = true;
  fixture.queued.admit(original);
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  let edits = 0;
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/responses/resp_1/queued-input', (route) => {
      edits += 1;
      fixture.queued.admit(revised);
      fixture.queued.revision += 1;
      return route.abort('connectionreset');
    });
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: 'Edit queued message content' }).click();
    await page.getByRole('textbox', { name: 'Queued message', exact: true }).fill(revised);
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect.poll(() => edits).toBe(1);
    fixture.queued.enabled = false;
    dispatchQueuedMessage(fixture, revised);
    const transcript = page.locator('.message--user').getByText(revised, { exact: true });
    for (const phase of ['live', 'reloaded']) {
      if (phase === 'reloaded') await page.reload();
      await expect(transcript, phase).toBeVisible();
      await expect(page.getByRole('textbox', { name: 'Unapplied edit' }), phase).toHaveCount(0);
      await expect(
        page.getByRole('textbox', { name: 'Edit awaiting confirmation' }),
        phase,
      ).toHaveCount(0);
      await expect(page.getByText(revised, { exact: true }), phase).toHaveCount(1);
      await expect(page.getByText(original, { exact: true }), phase).toHaveCount(0);
    }
    expect(edits).toBe(1);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const theme of ['light', 'dark'] as const) {
  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 390, height: 844 },
    { width: 390, height: 440 },
    { width: 195, height: 422 },
  ]) {
    test(`LOCAL ${theme}: retained queued draft keeps its status and actions visible at ${viewport.width}×${viewport.height}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const original = 'Review the handoff notes.';
      const revised = Array(20).fill('Include the next steps in the summary.').join('\n');
      fixture.queued.enabled = true;
      fixture.queued.admit(original);
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
      );
      try {
        await page.setViewportSize(viewport);
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript(
          ({ appearance, compact }) => {
            localStorage.setItem('cma:appearance', appearance);
            if (compact) localStorage.setItem('cma:system-text-size', 'large');
          },
          { appearance: theme, compact: viewport.height <= 440 },
        );
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        await page.getByRole('button', { name: 'Edit queued message content' }).press('Enter');
        await page.getByRole('textbox', { name: 'Queued message', exact: true }).fill(revised);
        await expect.poll(() => fixture.streams.size).toBe(1);
        dispatchQueuedMessage(fixture, original);

        const card = page.getByRole('article', { name: 'Retained message draft 1' });
        const cardFocus = card.getByRole('region', { name: 'Retained message draft', exact: true });
        const text = card.getByRole('region', { name: 'Retained draft', exact: true });
        const status = card.getByText('Draft retained', { exact: true });
        const copy = card.getByRole('button', { name: 'Copy draft', exact: true });
        const dismiss = card.getByRole('button', { name: 'Dismiss', exact: true });
        await expect(card).toBeVisible();
        await expect(text).toHaveText(revised);
        await expect(card.getByRole('textbox')).toHaveCount(0);
        await expect(cardFocus).toBeFocused();
        await page.screenshot({
          path: info.outputPath(`retained-${theme}-${viewport.width}x${viewport.height}.png`),
        });

        await expect(card.getByRole('button')).toHaveCount(2);
        await expect(card.getByRole('button', { name: 'Attach files' })).toHaveCount(0);
        await expect(status).toBeInViewport({ ratio: 1 });
        await expect(copy).toBeInViewport({ ratio: 1 });
        await expect(dismiss).toBeInViewport({ ratio: 1 });
        expect(await text.evaluate((field) => field.scrollHeight > field.clientHeight)).toBe(true);
        await text.evaluate((field) => {
          field.scrollTop = field.scrollHeight;
        });
        await expect(copy).toBeInViewport({ ratio: 1 });
        await expect(dismiss).toBeInViewport({ ratio: 1 });
        for (const [key, stop] of [
          ['Tab', copy],
          ['Tab', dismiss],
          ['Tab', text],
          ['Shift+Tab', dismiss],
          ['Shift+Tab', copy],
          ['Shift+Tab', cardFocus],
        ] as const) {
          await page.keyboard.press(key);
          await expect(stop).toBeFocused();
          await expect(stop).toBeInViewport({ ratio: 1 });
          await expect(status).toBeInViewport({ ratio: 1 });
          await expect(copy).toBeInViewport({ ratio: 1 });
          await expect(dismiss).toBeInViewport({ ratio: 1 });
        }
        await text.press('Escape');
        await expect(card).toBeVisible();
        await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
        await copy.click();
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(revised);
        await expect(card).toBeVisible();
        await dismiss.click();
        await expect(card).toHaveCount(0);
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeFocused();
        expect(fixture.writes).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [1440, 390]) {
    test(`LOCAL ${theme}: first and last queued editors keep a complete keyboard ring and one action row at ${width}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      fixture.queued.enabled = true;
      fixture.queued.admit('Review the handoff notes.');
      const queued = fixture.queued.items()[0]!;
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
      );
      try {
        await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        await fixture.route(page, baseURL!);
        await page.route('**/api/v2/agents/agt_contract/queued-inputs', (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.queued_inputs',
              agent_id: 'agt_contract',
              data: [1, 2, 3].map((position) => ({
                ...queued,
                response: {
                  ...queued.response,
                  receipt: {
                    ...queued.response.receipt,
                    command_id: `cmd_${position}`,
                    response_id: `resp_${position}`,
                    agent_order: position,
                  },
                },
                text: `Review the handoff notes, message ${position}.\nInclude the next steps in the summary.`,
              })),
              next_after: null,
            },
          }),
        );
        await page.goto('/agents/agt_contract');
        const queue = page.getByRole('region', { name: 'Queued messages', exact: true });
        for (const position of [1, 3]) {
          const card = queue.getByRole('article', {
            name: `Queued message ${position}`,
            exact: true,
          });
          const opener = card.getByRole('button', { name: 'Edit queued message content' });
          await opener.press('Enter');
          const editor = card.getByRole('textbox', { name: 'Queued message', exact: true });
          await expect(editor).toBeFocused();
          await expect(
            card.getByRole('button', { name: `Remove queued message ${position}` }),
          ).toHaveCount(0);
          const panel = editor.locator('..');
          await expect(panel).toBeInViewport({ ratio: 1 });
          await expect(panel).toHaveCSS('box-shadow', 'none');
          const ring = () =>
            panel.evaluate((node) => {
              const style = getComputedStyle(node, '::after');
              return {
                content: style.content,
                inset: style.top,
                shadow: style.boxShadow,
                outline: style.outlineStyle,
                width: style.outlineWidth,
                offset: style.outlineOffset,
              };
            });
          await expect.poll(ring).toMatchObject({ content: '""', inset: '4px' });
          expect((await ring()).shadow).not.toBe('none');

          const attach = card.getByRole('button', { name: 'Attach files', exact: true });
          const cancel = card.getByRole('button', { name: 'Cancel', exact: true });
          const save = card.getByRole('button', { name: 'Save', exact: true });
          await expect(attach).toBeInViewport({ ratio: 1 });
          await expect(cancel).toBeInViewport({ ratio: 1 });
          await expect(save).toBeInViewport({ ratio: 1 });
          const attachBox = (await attach.boundingBox())!;
          const cancelBox = (await cancel.boundingBox())!;
          const saveBox = (await save.boundingBox())!;
          expect(cancelBox.y).toBe(attachBox.y);
          expect(saveBox.y).toBe(attachBox.y);
          expect(cancelBox.x - (attachBox.x + attachBox.width)).toBeGreaterThan(8);
          expect(saveBox.x).toBeGreaterThan(cancelBox.x);
          await page.screenshot({
            path: info.outputPath(`${width}-${theme}-card-${position}.png`),
          });
          await page.emulateMedia({ forcedColors: 'active' });
          await expect
            .poll(ring)
            .toMatchObject({ shadow: 'none', outline: 'solid', width: '2px', offset: '2px' });
          await page.screenshot({
            path: info.outputPath(`${width}-${theme}-card-${position}-forced-colors.png`),
          });
          await page.emulateMedia({ forcedColors: 'none' });
          await editor.press('Escape');
          await expect(opener).toBeFocused();
        }
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
