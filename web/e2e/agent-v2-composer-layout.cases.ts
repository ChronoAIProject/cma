import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

export function registerAgentComposerLayoutCases() {
  for (const { theme, textSize } of [
    { theme: 'light', textSize: 'medium' },
    { theme: 'dark', textSize: 'medium' },
    { theme: 'light', textSize: 'large' },
    { theme: 'dark', textSize: 'large' },
  ]) {
    const larger = textSize === 'large';
    test(`LOCAL ${theme}${larger ? ' Larger text' : ''}: long draft grows to its cap without moving its controls or covering history`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      try {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript(
          (size) => localStorage.setItem('cma:system-text-size', size),
          textSize,
        );
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const send = page.getByRole('button', { name: 'Send message', exact: true });
        await expect(page.locator('html')).toHaveAttribute('data-system-text-size', textSize);
        await expect(field).toBeEnabled();
        await expect(page.getByRole('button', { name: 'Attach files' })).toBeEnabled();
        await page.evaluate(() => document.fonts.ready.then(() => undefined));
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        for (const width of [1440, 390, 320]) {
          await page.setViewportSize({ width, height: 900 });
          await field.fill('');
          // The frame measures its columns in ResizeObserver; finish that layout
          // before comparing bounds for the empty and populated draft.
          await page.evaluate(
            () =>
              new Promise<void>((resolve) => {
                requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
              }),
          );
          const initial = await field.boundingBox();
          const control = await send.boundingBox();
          const box = page.locator('.agent-composer__box');
          const seat = await box.boundingBox();
          if (larger && width <= 390) expect(initial?.height).toBeGreaterThan(72);
          else expect(initial?.height).toBe(72);
          expect(control?.height).toBe(width > 480 ? 34 : 44);
          const padding = await field.evaluate((element) => {
            const style = getComputedStyle(element);
            return [style.paddingTop, style.paddingBottom];
          });
          expect(padding).toEqual(['12px', '6px']);
          const text = Array.from(
            { length: 25 },
            (_, index) => `Line ${index + 1}: keep my draft.`,
          ).join('\n');
          await field.fill(text);
          await expect(field).toHaveCSS('height', '240px');
          const expandedField = await field.boundingBox();
          const expandedBox = await box.boundingBox();
          expect(expandedField).toMatchObject({ x: initial!.x, width: initial!.width });
          expect(expandedBox!.y + expandedBox!.height).toBeCloseTo(seat!.y + seat!.height);
          expect(await send.boundingBox()).toEqual(control);
          expect(
            await field.evaluate((element: HTMLTextAreaElement) => {
              element.scrollTop = element.scrollHeight;
              return element.scrollTop;
            }),
          ).toBeGreaterThan(0);
          const conversation = await page.locator('.agent-surface__conversation').boundingBox();
          expect(conversation!.y + conversation!.height).toBeLessThanOrEqual(seat!.y);
          await field.evaluate((element: HTMLTextAreaElement) => {
            element.setSelectionRange(8, 12);
            element.blur();
          });
          await page.mouse.move(0, 0);
          expect(await field.boundingBox()).toEqual(expandedField);
          expect(
            await field.evaluate((element: HTMLTextAreaElement) => [
              element.selectionStart,
              element.selectionEnd,
            ]),
          ).toEqual([8, 12]);
          await expect(field).toHaveValue(text);
          expect(await send.boundingBox()).toEqual(control);
          expect(
            await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
          ).toBe(true);
          await page.screenshot({
            path: info.outputPath(`compact-draft-${theme}-${width}.png`),
            animations: 'disabled',
          });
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
}
