import { expect, test, type Locator } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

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
          expect(draft.height).toBe(height);
          expect(actions.y - (draft.y + draft.height)).toBe(4);
          expect(actions).toEqual(initialToolbar);
          expect(await bounds(send)).toEqual(initialSend);
          expect(history.y + history.height).toBeLessThanOrEqual(draft.y);
          expect((await bounds(anchor)).y).toBe(initialAnchor.y);
          const scrollable = await field.evaluate(
            (node: HTMLTextAreaElement) => node.scrollHeight > node.clientHeight,
          );
          expect(scrollable).toBe(scrolls);
          return { height: draft.height, gap: actions.y - draft.y - draft.height, scrollable };
        };
        const measurements = [];
        for (const [count, height] of [
          [1, 72],
          [4, 114],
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
        await field.fill('');
        const initial = await bounds(field);
        if (width > 390) expect(initial.height).toBe(72);
        else expect(initial.height).toBeGreaterThan(72);
        const action = await bounds(send);
        expect(action.height).toBe(width > 480 ? 34 : 44);
        await field.fill(draft);
        await expect(field).toHaveCSS('height', '240px');
        expect(await bounds(send)).toEqual(action);
        expect(await field.evaluate((editor) => editor.scrollHeight > editor.clientHeight)).toBe(
          true,
        );
        await field.blur();
        await expect(field).toHaveValue(draft);
        await expect(field).toHaveCSS('height', '240px');
        await field.fill('');
        expect((await bounds(field)).height).toBe(initial.height);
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
      await expect(field).toHaveCSS('height', '44px');
      const draft = 'Line one\nLine two\nLine three\nLine four';
      await field.fill(draft);
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await expect.soft(field).toHaveCSS('--composer-draft-height', '114px');
      for (const [viewportHeight, editorHeight] of [
        [844, '114px'],
        [440, '44px'],
        [844, '114px'],
      ] as const) {
        await setHeight(viewportHeight);
        await expect(field).toHaveCSS('height', editorHeight);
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
