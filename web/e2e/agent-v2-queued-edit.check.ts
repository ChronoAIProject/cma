import { test, expect } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

function dispatchQueuedMessage(fixture: LocalAgentV2, message: string) {
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  const turnSequence = fixture.items.length + 1;
  const dispatched = { ...binding, turn_sequence: turnSequence };
  fixture.append({ type: 'turn_started', turn_sequence: turnSequence }, dispatched);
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

for (const theme of ['light', 'dark']) {
  test(`LOCAL ${theme}: preserve a conflicting queued edit through reload and original-key recovery`, async ({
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
        fixture.queued.admit(body.text);
        fixture.queued.revision = body.expected_command_revision + 1;
        await route.fulfill({
          json: {
            object: 'cma.response.queued_input',
            edit: {
              ...commandStatus(fixture.started, true),
              turn_sequence: null,
              observed_cursor: null,
              delivery: null,
            },
            response: fixture.queued.items()[0]!.response,
            target: {
              response_id: 'resp_1',
              source_command_id: body.source_command_id,
              expected_command_revision: body.expected_command_revision,
            },
            command_revision: fixture.queued.revision,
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
      await expect(page.getByRole('button', { name: 'Remove queued message 1' })).toBeDisabled();
      needsReview = true;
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
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      const recover = recovery.getByRole('button', { name: 'Retry edit', exact: true });
      for (const width of [1440, 390, 320]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await expect(recover).toBeInViewport({ ratio: 1 });
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
        ).toBe(true);
        await page.screenshot({
          path: info.outputPath(`pending-edit-${theme}-${width}.png`),
          animations: 'disabled',
        });
      }
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
      await recovery.getByRole('button', { name: 'Copy edit', exact: true }).click();
      await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(text);
      await recover.click();
      await expect.poll(() => edits.length).toBe(2);
      await expect(saved).toHaveValue(text);
      await expect(recover).toBeEnabled();
      conflict = false;
      needsReview = false;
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

for (const viewport of [
  { width: 195, height: 422 },
  { width: 390, height: 440 },
  { width: 390, height: 844 },
]) {
  test(`LOCAL queued editor keeps focus rings visible at every stop at ${viewport.width}×${viewport.height}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    fixture.queued.admit('Review the handoff notes.\nInclude the next steps in the summary.');
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
    );
    try {
      await page.setViewportSize(viewport);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      if (viewport.width === 195) {
        await page.addInitScript(() => localStorage.setItem('cma:system-text-size', 'large'));
      }
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const card = page.getByRole('article', { name: 'Queued message 1', exact: true });
      await card.getByRole('button', { name: 'Edit queued message content' }).press('Enter');
      const editor = card.getByRole('textbox', { name: 'Queued message', exact: true });
      const attach = card.getByRole('button', { name: 'Attach files', exact: true });
      const cancel = card.getByRole('button', { name: 'Cancel', exact: true });
      const save = card.getByRole('button', { name: 'Save', exact: true });
      const stops = [editor, attach, cancel, save, cancel, attach, editor];

      for (const [index, stop] of stops.entries()) {
        const direction = index < 4 ? 'Tab' : 'Shift+Tab';
        await test.step(`${index === 0 ? 'Open editor' : direction} at stop ${index + 1}`, async () => {
          if (index > 0) await page.keyboard.press(direction);
          await expect(stop).toBeFocused();
          const isEditor = stop === editor;
          const ring = isEditor ? editor.locator('..') : stop;
          await expect
            .poll(() =>
              ring.evaluate(
                (node, outset) => {
                  const bounds = node.getBoundingClientRect();
                  let top = 0;
                  let bottom = innerHeight;
                  for (let parent = node.parentElement; parent; parent = parent.parentElement) {
                    const { overflowY } = getComputedStyle(parent);
                    if (overflowY === 'visible') continue;
                    const edge = parent.getBoundingClientRect().top + parent.clientTop;
                    top = Math.max(top, edge);
                    bottom = Math.min(bottom, edge + parent.clientHeight);
                  }
                  return Math.min(bounds.top - outset - top, bottom - bounds.bottom - outset);
                },
                isEditor ? 0 : 4,
              ),
            )
            .toBeGreaterThanOrEqual(-0.5);
        });
      }
    } finally {
      await fixture.close(page);
    }
  });
}
