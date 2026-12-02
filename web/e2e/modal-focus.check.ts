import { expect, test } from '@playwright/test';
import { focusAndTab } from './helpers/modal-focus';
import { setupModalDocuments } from './modal-focus.fixture';
import { setupUsageRedesign } from './redesign-usage.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const motion of ['no-preference', 'reduce'] as const) {
      const suffix = ` at ${width}px in ${theme} with ${motion} motion`;
      test.describe(suffix.trim(), () => {
        test.beforeEach(async ({ page }) => {
          await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
          await page.emulateMedia({ colorScheme: theme, reducedMotion: motion });
          await page.addInitScript(
            (appearance) => localStorage.setItem('cma:appearance', appearance),
            theme,
          );
        });

        test(
          `LOCAL Artifacts creation keeps title focus and preserves a retry${suffix}`,
          {
            annotation: { type: 'ui-contract', description: 'modal-create-title' },
          },
          async ({ page, baseURL }) => {
            const { attempts, documents } = await setupModalDocuments(page, baseURL!);
            await page.getByRole('button', { name: 'New document', exact: true }).press('Enter');
            const dialog = page.getByRole('dialog', { name: 'New document' });
            const title = dialog.getByRole('textbox', { name: 'Title' });
            await expect(title).toBeFocused();
            await expect(title).toHaveValue('Untitled');
            await page.keyboard.type('Release notes');
            await expect(title).toHaveValue('Release notes');
            const cancel = dialog.getByRole('button', { name: 'Cancel' });
            await focusAndTab(page, title, cancel);
            const submit = dialog.getByRole('button', { name: 'Create document', exact: true });
            await focusAndTab(page, cancel, submit);
            await page.keyboard.press('Enter');
            await expect(
              dialog.getByText('Creation has not been confirmed. Retry uses the same request.'),
            ).toBeVisible();
            const retry = dialog.getByRole('button', { name: 'Retry creation' });
            await expect(retry).toBeFocused();
            await page.keyboard.press('Escape');
            const resume = page.getByRole('button', { name: 'Resume creation' });
            await expect(resume).toBeFocused();
            await page.keyboard.press('Enter');
            await expect(title).toHaveValue('Release notes');
            await expect(title).toBeDisabled();
            await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeFocused();
            await retry.press('Enter');
            await expect(page).toHaveURL(`/artifacts/${documents.document.id}`);
            expect(attempts).toHaveLength(2);
            expect(attempts[0]?.key).toBeTruthy();
            expect(attempts[0]).toEqual(attempts[1]);
            expect(documents.boundary.unexpected).toEqual([]);
          },
        );

        test(
          `LOCAL Artifacts deletion returns to the action or search${suffix}`,
          {
            annotation: { type: 'ui-contract', description: 'modal-delete-return' },
          },
          async ({ page, baseURL }) => {
            const { documents } = await setupModalDocuments(page, baseURL!);
            const opener = page.getByRole('button', { name: 'Delete Product brief' });
            const dialog = page.getByRole('dialog', { name: 'Delete document?' });
            const title = dialog.getByRole('heading', { name: 'Delete document?' });
            const close = dialog.getByRole('button', { name: 'Close', exact: true }).first();
            const remove = dialog.getByRole('button', { name: 'Delete document', exact: true });
            await opener.press('Enter');
            await focusAndTab(page, title, close);
            await focusAndTab(page, close, remove, true);
            await page.keyboard.press('Escape');
            await expect(opener).toBeFocused();
            expect(documents.writes).toEqual([]);

            await page.keyboard.press('Enter');
            await remove.press('Enter');
            await expect(dialog.getByText(/Deletion was refused/)).toBeVisible();
            await expect(remove).toBeFocused();
            await close.press('Enter');
            await expect(opener).toBeFocused();

            documents.deleteFailures = 1;
            await page.keyboard.press('Enter');
            await remove.press('Enter');
            const retry = dialog.getByRole('button', { name: 'Retry deletion' });
            await expect(dialog.getByText(/Deletion could not be confirmed/)).toBeVisible();
            await expect(retry).toBeFocused();
            await page.keyboard.press('Enter');
            await expect(dialog).toBeHidden();
            const search = page.getByRole('searchbox', { name: 'Search artifacts' });
            await focusAndTab(page, search, page.getByRole('button', { name: /Blank document/ }));
            await expect(opener).toHaveCount(0);
            expect(documents.writes).toHaveLength(2);
            expect(documents.writes[0]?.key).toBeTruthy();
            expect(documents.writes[0]).toEqual(documents.writes[1]);
            expect(documents.boundary.unexpected).toEqual([]);
          },
        );

        test(
          `LOCAL Usage dismisses inner overlays and continues keyboard navigation${suffix}`,
          {
            annotation: { type: 'ui-contract', description: 'modal-inner-escape' },
          },
          async ({ page, baseURL }) => {
            const { boundary } = await setupUsageRedesign(page, baseURL!, { theme });
            await page.goto('/usage');
            const dialog = page.getByRole('dialog', { name: 'Your usage' });
            const range = dialog.getByRole('button', { name: 'Usage time range' });
            const rangeMenu = page.getByRole('menu', { name: 'Usage time range' });

            await range.press('Enter');
            await expect(rangeMenu).toBeVisible();
            await page.keyboard.press('Escape');
            await expect(rangeMenu).toBeHidden();
            await expect(dialog).toBeVisible();
            await expect(range).toBeFocused();

            for (const backwards of [false, true]) {
              await range.focus();
              await page.keyboard.press(backwards ? 'Shift+Tab' : 'Tab');
              const expected = await page.evaluateHandle(() => document.activeElement);
              await range.press('Enter');
              await expect(rangeMenu).toBeVisible();
              await page.keyboard.press(backwards ? 'Shift+Tab' : 'Tab');
              await expect(rangeMenu).toBeHidden();
              await expect
                .poll(() => expected.evaluate((target) => document.activeElement === target))
                .toBe(true);
              await expected.dispose();
            }

            const row = dialog.getByRole('button', { name: 'Example environment', exact: true });
            await row.press('Enter');
            const detail = dialog.getByRole('region', { name: 'Sandbox usage details' });
            await expect(detail.getByRole('button', { name: 'Close usage details' })).toBeFocused();
            await page.keyboard.press('Escape');
            await expect(detail).toBeHidden();
            await expect(dialog).toBeVisible();
            await expect(row).toBeFocused();
            await page.keyboard.press('Escape');
            await expect(dialog).toBeHidden();
            expect(boundary.writes).toEqual([]);
            expect(boundary.unexpected).toEqual([]);
          },
        );
      });
    }
  }
}
