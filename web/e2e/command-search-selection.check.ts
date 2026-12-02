import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

for (const [width, height] of [
  [390, 900],
  [1600, 900],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL command search selects text at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      fixture.sandbox = { ...fixture.sandbox, name: 'Selection sandbox' };
      await page.setViewportSize({ width, height });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/agent-manager');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
      const opener = page.getByRole('button', { name: 'Search', exact: true });
      await opener.press('Enter');
      const field = page.getByRole('combobox', { name: 'Search commands' });
      const options = page.getByRole('option');
      await expect(field).toBeFocused();

      for (const [query, matches] of [
        ['sandbox', true],
        ['zzz-no-match', false],
      ] as const) {
        await field.fill(query);
        if (matches) {
          await expect(options.filter({ hasText: 'Selection sandbox' }).first()).toBeVisible();
        } else {
          await expect(page.getByRole('status').filter({ hasText: 'No results.' })).toBeVisible();
        }
        const active = await field.getAttribute('aria-activedescendant');
        await field.press('Shift+Home');
        await expect(field).toBeFocused();
        expect(
          await field.evaluate((input: HTMLInputElement) => [
            input.selectionStart,
            input.selectionEnd,
          ]),
        ).toEqual([0, query.length]);
        expect(await field.getAttribute('aria-activedescendant')).toBe(active);
        await page.keyboard.insertText('x');
        await expect(field).toHaveValue('x');

        await field.fill(query);
        await field.press('ArrowLeft');
        await field.press('Shift+End');
        expect(
          await field.evaluate((input: HTMLInputElement) => [
            input.selectionStart,
            input.selectionEnd,
          ]),
        ).toEqual([query.length - 1, query.length]);
        expect(await field.getAttribute('aria-activedescendant')).toBe(active);
        await page.keyboard.insertText('x');
        await expect(field).toHaveValue(query.slice(0, -1) + 'x');
      }

      await field.fill('');
      await expect.poll(() => options.count()).toBeGreaterThan(1);
      await field.press('End');
      await expect(options.last()).toHaveAttribute('aria-selected', 'true');
      await field.press('Home');
      await expect(options.first()).toHaveAttribute('aria-selected', 'true');
      await field.press('ArrowUp');
      await expect(options.last()).toHaveAttribute('aria-selected', 'true');
      await field.press('ArrowDown');
      await expect(options.first()).toHaveAttribute('aria-selected', 'true');
      if (width === 1600) {
        await options.last().hover();
        await expect(options.last()).toHaveAttribute('aria-selected', 'true');
      }
      await expect(field).toBeFocused();
      await field.press('Escape');
      await expect(opener).toBeFocused();
      await opener.press('Enter');
      await expect(field).toBeFocused();
      await expect(field).toHaveValue('');
      await field.press('Escape');
      await expect(opener).toBeFocused();
      expect(fixture.writes).toEqual([]);
      expect(fixture.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
    });
  }
}
