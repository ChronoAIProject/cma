import { expect, test, type Locator } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const fourLineDraft = 'Line one\nLine two\nLine three\nLine four';

async function editorHeight(field: Locator) {
  return field.evaluate((node) => {
    const panel = node.parentElement!;
    return node.getBoundingClientRect().height + parseFloat(getComputedStyle(panel).paddingTop);
  });
}

function startTool(fixture: LocalAgentV2, bound = false) {
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    bound ? { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 } : null,
  );
  fixture.append({ type: 'message', role: 'user', content: 'Prepare the project.' });
  fixture.append({ type: 'message', role: 'assistant', content: 'The project is ready.' });
  fixture.append({
    type: 'tool_started',
    call_id: 'draft_tool',
    title: 'Check the project',
    kind: 'execute',
    status: 'in_progress',
  });
}

const viewports = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
  { width: 390, height: 600 },
  { width: 390, height: 440 },
  { width: 320, height: 900 },
];

async function bounds(locator: Locator) {
  const box = await locator.boundingBox();
  if (!box) throw new Error('Composer or transcript is missing');
  return box;
}

for (const theme of ['light', 'dark'] as const) {
  for (const viewport of viewports) {
    test(`LOCAL Composer grows without moving history at ${viewport.width}×${viewport.height} in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      if (!baseURL) throw new Error('Composer check requires a loopback preview');
      const fixture = new LocalAgentV2();
      for (let index = 1; index <= 12; index++) {
        const sequence = fixture.items.length + 1;
        fixture.append({ type: 'turn_started', turn_sequence: sequence });
        fixture.append({ type: 'message', role: 'user', content: `Request ${index}` });
        fixture.append({
          type: 'message',
          role: 'assistant',
          content: Array(4).fill('Review the export and confirm the result.').join('\n\n'),
        });
        fixture.append({ type: 'turn_completed', turn_sequence: sequence });
      }

      try {
        await page.setViewportSize(viewport);
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL);
        await page.goto('/agents/agt_contract');
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const send = page.getByRole('button', { name: 'Send message', exact: true });
        const toolbar = page.locator('.agent-composer__controls');
        if (viewport.height > 440) {
          await expect(field.locator('..')).toHaveCSS('padding-top', '12px');
          await expect(field).toHaveCSS('padding-top', '0px');
          await expect(field).toHaveCSS('padding-bottom', '12px');
          await expect(field).toHaveCSS('scroll-padding-bottom', '12px');
        }
        if (viewport.width === 390) await expect(toolbar).toHaveCSS('column-gap', '4px');
        const scroller = page.locator('.agent-surface__conversation');
        const anchor = scroller.getByText('Request 6', { exact: true });
        await expect(field).toBeEnabled();
        await expect(anchor).toBeAttached();
        await expect.poll(() => fixture.streams.size).toBe(1);
        await page.evaluate(async () => {
          await document.fonts.ready;
          await new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          );
        });
        await anchor.evaluate((node) => {
          const scrollport = node.closest('.agent-surface__conversation');
          if (!scrollport) throw new Error('Missing conversation scrollport');
          scrollport.scrollTop +=
            node.getBoundingClientRect().top - scrollport.getBoundingClientRect().top - 8;
        });
        await expect(anchor).toBeInViewport();
        const initialAnchor = await bounds(anchor);
        const initialToolbar = await bounds(toolbar);
        const initialSend = await bounds(send);
        expect(initialSend.height).toBe(viewport.width > 480 ? 34 : 44);
        const compact = viewport.height <= 440;
        const label = `${viewport.width}x${viewport.height}-${theme}`;
        const checkLayout = async (height: number, scrolls: boolean) => {
          const draft = await bounds(field);
          const actions = await bounds(toolbar);
          const history = await bounds(scroller);
          expect(await editorHeight(field)).toBe(height);
          expect(actions.y - (draft.y + draft.height)).toBe(4);
          expect(actions).toEqual(initialToolbar);
          expect(await bounds(send)).toEqual(initialSend);
          expect(history.y + history.height).toBeLessThanOrEqual(draft.y);
          expect((await bounds(anchor)).y).toBe(initialAnchor.y);
          const scrollable = await field.evaluate(
            (node: HTMLTextAreaElement) => node.scrollHeight > node.clientHeight,
          );
          expect(scrollable).toBe(scrolls);
          return { height, gap: actions.y - draft.y - draft.height, scrollable };
        };
        const measurements = [];
        for (const [count, height] of [
          [1, 72],
          [4, 120],
          [10, 240],
          [30, 240],
        ] as const) {
          await field.fill(
            Array.from(
              { length: count },
              (_, index) => `Line ${index + 1}: check the export.`,
            ).join('\n'),
          );
          measurements.push({
            lines: count,
            ...(await checkLayout(
              compact ? 44 : Math.min(height, viewport.height * 0.32),
              compact ? count > 1 : count >= 10,
            )),
          });
          await page.screenshot({
            path: info.outputPath(`${label}-${count}-lines.png`),
            animations: 'disabled',
          });
        }
        await field.evaluate((node: HTMLTextAreaElement) => {
          node.scrollTop = node.scrollHeight;
        });
        expect(await field.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
        await field.evaluate((node: HTMLTextAreaElement) => {
          node.setSelectionRange(8, 12);
          node.blur();
        });
        expect(
          await field.evaluate((node: HTMLTextAreaElement) => [
            node.selectionStart,
            node.selectionEnd,
          ]),
        ).toEqual([8, 12]);
        await checkLayout(compact ? 44 : Math.min(240, viewport.height * 0.32), true);
        await field.fill('Short draft');
        await checkLayout(compact ? 44 : 72, false);
        const outgoing = Array(30).fill('Review the export.').join('\n');
        await field.fill(outgoing);
        await field.press('Enter');
        await expect.poll(() => fixture.writes.length).toBe(1);
        expect(fixture.writes[0]?.body.input).toBe(outgoing);
        await expect(field).toHaveValue('');
        await checkLayout(compact ? 44 : 72, false);
        expect(await field.evaluate((node) => node.scrollTop)).toBe(0);
        if (compact) {
          await field.press('Shift+Tab');
          await page.keyboard.press('Tab');
          await expect(field).toBeFocused();
          expect(await field.evaluate((node) => node.matches(':focus-visible'))).toBe(true);
          const clearance = await field.evaluate((node) => {
            const panel = node.parentElement!;
            let scrollport = panel.parentElement;
            while (scrollport && getComputedStyle(scrollport).overflowY !== 'auto') {
              scrollport = scrollport.parentElement;
            }
            if (!scrollport) throw new Error('Composer scrollport is missing');
            return panel.getBoundingClientRect().top - scrollport.getBoundingClientRect().top;
          });
          expect(clearance).toBeGreaterThanOrEqual(4);
          await page.screenshot({ path: info.outputPath(`${label}-keyboard-focus.png`) });
        }
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await info.attach(`${label}-measurements`, {
          contentType: 'application/json',
          body: JSON.stringify(measurements),
        });
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL Composer preserves the Larger text minimum in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    if (!baseURL) throw new Error('Composer check requires a loopback preview');
    const fixture = new LocalAgentV2();
    try {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((appearance) => {
        localStorage.setItem('cma:appearance', appearance);
        localStorage.setItem('cma:system-text-size', 'large');
      }, theme);
      await fixture.route(page, baseURL);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await expect(page.locator('html')).toHaveAttribute('data-system-text-size', 'large');
      await expect(field).toBeEnabled();
      const draft = Array(30).fill('Check the export.').join('\n');
      for (const width of [1440, 390, 320]) {
        await page.setViewportSize({ width, height: 900 });
        await page.evaluate(
          () =>
            new Promise<void>((resolve) =>
              requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
            ),
        );
        await field.fill('');
        const initial = await editorHeight(field);
        if (width > 390) expect(initial).toBe(72);
        else expect(initial).toBeGreaterThan(72);
        const action = await bounds(send);
        expect(action.height).toBe(width > 480 ? 34 : 44);
        await field.fill(draft);
        await expect.poll(() => editorHeight(field)).toBe(240);
        expect(await bounds(send)).toEqual(action);
        expect(await field.evaluate((editor) => editor.scrollHeight > editor.clientHeight)).toBe(
          true,
        );
        await field.blur();
        await expect(field).toHaveValue(draft);
        await expect.poll(() => editorHeight(field)).toBe(240);
        await field.fill('');
        expect(await editorHeight(field)).toBe(initial);
      }
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const viewport of ['layout', 'visual'] as const) {
  test(`LOCAL Composer refits a draft when only the ${viewport} viewport height changes`, async ({
    page,
    baseURL,
  }) => {
    if (!baseURL) throw new Error('Composer check requires a loopback preview');
    const fixture = new LocalAgentV2();
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await fixture.route(page, baseURL);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(field).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      await field.focus();
      const { width } = await bounds(field);
      const setHeight = async (height: number) => {
        if (viewport === 'layout') {
          await page.setViewportSize({ width: 390, height });
        } else {
          await page.evaluate((height) => {
            const viewport = window.visualViewport;
            if (!viewport) throw new Error('The visual viewport is unavailable');
            if (height === innerHeight) Reflect.deleteProperty(viewport, 'height');
            else Object.defineProperty(viewport, 'height', { configurable: true, value: height });
            viewport.dispatchEvent(new Event('resize'));
          }, height);
        }
      };

      await setHeight(440);
      await expect.poll(() => editorHeight(field)).toBe(44);
      const draft = 'Line one\nLine two\nLine three\nLine four';
      await field.fill(draft);
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await expect.soft(field).toHaveCSS('--composer-draft-height', '108px');
      for (const [viewportHeight, expectedHeight] of [
        [844, 120],
        [440, 44],
        [844, 120],
      ] as const) {
        await setHeight(viewportHeight);
        await expect.poll(() => editorHeight(field)).toBe(expectedHeight);
        expect((await bounds(field)).width).toBe(width);
        await expect(field).toHaveValue(draft);
        await expect(field).toBeFocused();
      }
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL Composer keeps Queue message fully visible while an active short viewport fills', async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error('Composer check requires a loopback preview');
  const fixture = new LocalAgentV2();
  fixture.queued.enabled = true;
  startTool(fixture);
  try {
    await page.setViewportSize({ width: 390, height: 480 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.addInitScript(() => localStorage.setItem('cma:system-text-size', 'large'));
    await fixture.route(page, baseURL);
    await page.goto('/agents/agt_contract');
    await expect(page.getByRole('button', { name: 'View activity' })).toBeVisible();
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    const queue = page.getByRole('button', { name: 'Queue message', exact: true });
    await field.fill('Short draft');
    await expect(queue).toBeEnabled();
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    const initial = await bounds(queue);
    await expect(queue).toBeInViewport({ ratio: 1 });
    await field.fill(Array(8).fill('Check the export.').join('\n'));
    const final = await bounds(queue);
    expect.soft(final.y).toBeCloseTo(initial.y, 0);
    await expect(queue).toBeInViewport({ ratio: 1 });
    expect(await field.evaluate((editor) => editor.scrollHeight > editor.clientHeight)).toBe(true);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const theme of ['light', 'dark'] as const) {
  test(
    'LOCAL Composer keeps the compact action fully visible while editing in ' + theme,
    async ({ page, baseURL }) => {
      if (!baseURL) throw new Error('Composer check requires a loopback preview');
      const fixture = new LocalAgentV2();
      fixture.queued.enabled = true;
      startTool(fixture, true);
      try {
        await page.setViewportSize({ width: 195, height: 422 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((appearance) => {
          localStorage.setItem('cma:appearance', appearance);
          localStorage.setItem('cma:system-text-size', 'large');
        }, theme);
        await fixture.route(page, baseURL);
        await page.goto('/agents/agt_contract');
        await expect(page.getByRole('button', { name: 'View activity' })).toBeVisible();
        const editor = page.getByRole('textbox', { name: 'Message', exact: true });
        const actions = page.locator('.agent-composer__controls');
        const stop = page.getByRole('button', { name: 'Stop response', exact: true });
        const queue = page.getByRole('button', { name: 'Queue message', exact: true });
        await expect(page.locator('html')).toHaveAttribute('data-system-text-size', 'large');
        await expect(stop).toBeEnabled();
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        const draft = await bounds(editor);
        expect((await bounds(actions)).y - draft.y - draft.height).toBe(0);

        const initial = await bounds(stop);
        expect(initial.height).toBe(44);
        await expect.soft(stop).toBeInViewport({ ratio: 1 });
        await editor.fill('x');
        expect.soft(await bounds(queue)).toEqual(initial);
        await expect.soft(queue).toBeInViewport({ ratio: 1 });
        await editor.fill('');
        expect.soft(await bounds(stop)).toEqual(initial);
        await expect.soft(stop).toBeInViewport({ ratio: 1 });
        expect(fixture.writes).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    },
  );
}

test('LOCAL Composer remeasures a four-line draft when the text-size preference changes', async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error('Composer check requires a loopback preview');
  const fixture = new LocalAgentV2();
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await fixture.route(page, baseURL);
    await page.goto('/agents/agt_contract');
    const editor = page.getByRole('textbox', { name: 'Message', exact: true });
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    await editor.fill(fourLineDraft);
    await expect.poll(() => editorHeight(editor)).toBe(120);
    const { width } = await bounds(editor);
    for (const [preference, height] of [
      ['large', 134],
      ['medium', 120],
    ] as const) {
      await page.evaluate((value) => {
        const key = 'cma:system-text-size';
        localStorage.setItem(key, value);
        window.dispatchEvent(
          new StorageEvent('storage', { key, newValue: value, storageArea: localStorage }),
        );
      }, preference);
      await expect(page.locator('html')).toHaveAttribute('data-system-text-size', preference);
      await expect.poll(() => editorHeight(editor)).toBe(height);
      expect((await bounds(editor)).width).toBe(width);
      await expect(editor).toBeFocused();
      await expect(editor).toHaveValue(fourLineDraft);
    }
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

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
