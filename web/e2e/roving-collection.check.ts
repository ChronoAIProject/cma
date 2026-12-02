import { expect, test } from '@playwright/test';
import { expectReadOnly, openCollections } from './roving-collection.fixture';
import { activeOption, expectSingleTreeEntry } from './helpers/roving-collection';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const motion of ['no-preference', 'reduce'] as const) {
      const appearance = { width, theme, motion };
      const suffix = `${width}px ${theme} ${motion}`;

      test(`collection-tree-tab-stop ${suffix}`, async ({ page, baseURL }) => {
        const boundary = await openCollections(page, baseURL!, appearance, 18);
        const tree = page.getByRole('tree', { name: 'Personal Agents', exact: true });
        await expectSingleTreeEntry(tree, 18);
        const rows = tree.getByRole('treeitem');
        const first = rows.first();
        const last = rows.last();
        await first.press('ArrowUp');
        await expect(first).toBeFocused();
        await first.press('End');
        await expect(last).toBeFocused();
        await expect(last).toHaveAttribute('aria-selected', 'false');
        await last.press('ArrowDown');
        await expect(last).toBeFocused();
        for (const shortcut of ['Shift+F10', 'ContextMenu']) {
          await last.press(shortcut);
          const menu = page.getByRole('menu', { name: /^Actions for Collection task/ });
          await expect(menu).toBeVisible();
          await expect(menu.getByRole('menuitem').first()).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(menu).toHaveCount(0);
          await expect(last).toBeFocused();
        }
        await page.keyboard.press('Tab');
        const next = page.locator(':focus');
        await expect(next).toBeVisible();
        await expect(tree.locator(':focus')).toHaveCount(0);
        await page.keyboard.press('Shift+Tab');
        await expect(last).toBeFocused();
        expectReadOnly(boundary);
      });

      test(`collection-tree-collapse ${suffix}`, async ({ page, baseURL }) => {
        const boundary = await openCollections(page, baseURL!, appearance, 1);
        await expectSingleTreeEntry(
          page.getByRole('tree', { name: 'Personal Agents', exact: true }),
          1,
        );
        await page.getByRole('button', { name: 'Environments', exact: true }).click();
        const tree = page.getByRole('tree', { name: 'Live sandboxes', exact: true });
        await expectSingleTreeEntry(tree, 3);
        const sandbox = tree.locator('[role="treeitem"][aria-level="1"]');
        const workspace = tree.locator('[role="treeitem"][aria-level="2"]');
        const agent = tree.locator('[role="treeitem"][aria-level="3"]');
        await sandbox.press('ArrowRight');
        await expect(workspace).toBeFocused();
        await page.keyboard.press('ArrowRight');
        await expect(agent).toBeFocused();
        await page.keyboard.press('ArrowLeft');
        await expect(workspace).toBeFocused();
        await page.keyboard.press('ArrowLeft');
        await expect(workspace).toHaveAttribute('aria-expanded', 'false');
        await expect(agent).toHaveCount(0);
        await expect(workspace).toBeFocused();
        await expectSingleTreeEntry(tree, 2);
        await page.keyboard.press('Tab');
        await expect(
          page.getByRole('button', { name: 'Collapse Changing sandboxes' }),
        ).toBeFocused();
        expectReadOnly(boundary);
      });

      test(`collection-search-editing ${suffix}`, async ({ page, baseURL }) => {
        const boundary = await openCollections(page, baseURL!, appearance, 0);
        const tree = page.getByRole('tree', { name: 'Personal Agents', exact: true });
        await expect(tree.getByRole('treeitem')).toHaveCount(0);
        await expect(tree).toHaveAttribute('tabindex', '-1');
        await expect(tree.getByText('No agents to show.', { exact: true })).toBeVisible();
        const opener = page.getByRole('button', { name: 'Search', exact: true });
        await opener.press('Enter');
        const field = page.getByRole('combobox', { name: 'Search commands' });
        await expect(field).toBeFocused();
        await field.fill('sandbox');
        await expect.poll(() => activeOption(field)).toBe('option');
        const first = await field.getAttribute('aria-activedescendant');
        await field.press('ArrowDown');
        expect(await field.getAttribute('aria-activedescendant')).not.toBe(first);
        const current = await field.getAttribute('aria-activedescendant');
        await field.press('Shift+Home');
        expect(
          await field.evaluate((input: HTMLInputElement) => [
            input.selectionStart,
            input.selectionEnd,
          ]),
        ).toEqual([0, 7]);
        for (const key of ['Home', 'End']) {
          expect(
            await field.evaluate(
              (input, key) =>
                input.dispatchEvent(
                  new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
                ),
              key,
            ),
          ).toBe(true);
        }
        await field.evaluate((input: HTMLInputElement) => input.setSelectionRange(6, 6));
        await field.press('Shift+End');
        expect(
          await field.evaluate((input: HTMLInputElement) => [
            input.selectionStart,
            input.selectionEnd,
          ]),
        ).toEqual([6, 7]);
        expect(await field.getAttribute('aria-activedescendant')).toBe(current);
        const composing = await field.evaluate((input) =>
          input.dispatchEvent(
            new KeyboardEvent('keydown', {
              key: 'Enter',
              bubbles: true,
              cancelable: true,
              isComposing: true,
            }),
          ),
        );
        expect(composing).toBe(true);
        await expect(field).toBeFocused();
        await field.fill('no-matching-command-here');
        await expect(page.getByText('No results.', { exact: true })).toBeVisible();
        await field.press('Enter');
        await expect(field).toBeFocused();
        expect(await activeOption(field)).toBeNull();
        await field.fill('sandbox');
        await expect.poll(() => activeOption(field)).toBe('option');
        await field.press('Tab');
        await expect(field).toBeFocused();
        await field.press('Escape');
        await expect(opener).toBeFocused();
        expectReadOnly(boundary);
      });
    }
  }
}
