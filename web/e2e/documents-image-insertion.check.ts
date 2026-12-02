import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const png =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVQIHWP4z8DwHwAFgAI/ScLbtAAAAABJRU5ErkJggg==';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test.beforeEach(async ({ page }) => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('LOCAL image URL validation and fresh image forms preserve keyboard focus', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = 'Example document.\n';
        await fixture.route(page, baseURL!);
        await page.goto(`/artifacts/${documentId}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const trigger = page.getByRole('button', { name: 'Insert content', exact: true });
        const dialog = page.getByRole('dialog', { name: 'Insert image' });
        const url = dialog.getByRole('textbox', { name: 'Image URL' });
        const description = dialog.getByRole('textbox', { name: 'Description' });
        const submit = dialog.getByRole('button', { name: 'Insert image', exact: true });
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });

        const openImage = async () => {
          await trigger.press('Enter');
          await page.getByRole('menuitem', { name: 'Image', exact: true }).press('Enter');
          await expect(url).toBeFocused();
          await expect(url).toBeEmpty();
          await expect(description).toBeEmpty();
          await expect(submit).toBeDisabled();
          await expect(url).not.toHaveAttribute('aria-invalid', 'true');
        };

        await openImage();
        for (const invalid of ['./image.png', 'not a URL', 'ftp://example.test/image.png']) {
          await url.fill(invalid);
          await expect(url).toHaveAttribute('aria-invalid', 'true');
          await expect(url).toHaveAccessibleDescription(/full HTTP or HTTPS URL/);
          await expect(dialog.getByRole('alert')).toContainText('full HTTP or HTTPS URL');
          await expect(submit).toBeDisabled();
        }
        await url.press('Tab');
        await expect(description).toBeFocused();
        await url.fill('https://example.test/image.png');
        await expect(url).not.toHaveAttribute('aria-invalid', 'true');
        await expect(dialog.getByText(/full HTTP or HTTPS URL/)).toHaveCount(0);
        await expect(submit).toBeEnabled();

        await url.fill(png);
        await description.fill('First illustration');
        await submit.press('Enter');
        await expect(dialog).toBeHidden();
        await expect(trigger).toBeFocused();
        await expect(content.getByRole('img', { name: 'First illustration' })).toBeVisible();

        await openImage();
        await url.fill('./another-invalid.png');
        await description.fill('Cancelled illustration');
        await description.press('Escape');
        await expect(dialog).toBeHidden();
        await expect(trigger).toBeFocused();

        await openImage();
        await url.fill(png);
        await description.fill('Second illustration');
        await submit.press('Enter');
        await expect(dialog).toBeHidden();
        await expect(trigger).toBeFocused();
        await expect(content.getByRole('img', { name: 'First illustration' })).toBeVisible();
        await expect(content.getByRole('img', { name: 'Second illustration' })).toBeVisible();
        await expect(content.getByRole('img')).toHaveCount(2);
        expect(fixture.writes).toEqual([]);
      });
    });
  }
}
