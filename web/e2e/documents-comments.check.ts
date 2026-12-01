import { expect, test } from '@playwright/test';
import { documentCapacityAppearance } from './documents-capacity.fixture';
import { LocalDocuments, documentId } from './documents.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL document comment draft and focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalDocuments();
      fixture.markdown = '# Local test document';
      await documentCapacityAppearance(page, width, theme);
      await fixture.route(page, baseURL!);
      let responseGate: Promise<void> | undefined;
      await page.route(`**/api/v1/documents/${documentId}/comments`, async (route) => {
        if (route.request().method() === 'POST') await responseGate;
        await route.fallback();
      });
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);

      const toggle = page.getByRole('button', { name: 'Comments', exact: true });
      const panel = page.getByRole('complementary', { name: 'Document comments' });
      const composer = panel.getByRole('textbox', { name: 'Add a comment' });
      const close = panel.getByRole('button', { name: 'Close comments' });
      const submit = panel.getByRole('button', { name: 'Comment', exact: true });
      await toggle.click();
      await expect(panel.getByText('No comments yet.')).toBeVisible();
      await composer.fill('First synthetic comment');
      await close.focus();
      await page.keyboard.press('Enter');
      await expect(toggle).toBeFocused();
      await expect(page.locator('.document-comments')).toHaveCount(0);
      await page.keyboard.press('Enter');
      await expect(composer).toHaveValue('First synthetic comment');
      expect(fixture.writes).toEqual([]);

      for (const [index, message] of [
        'First synthetic comment',
        'Second synthetic comment',
      ].entries()) {
        let release!: () => void;
        responseGate = new Promise<void>((resolve) => {
          release = resolve;
        });
        try {
          await composer.fill(message);
          if (index === 0) {
            await page.keyboard.press('Tab');
            await expect(submit).toBeFocused();
            await page.keyboard.press('Enter');
          } else {
            await submit.click();
          }
          const pending = panel.getByRole('button', { name: 'Posting…' });
          await expect(pending).toBeFocused();
          await expect(pending).toHaveAttribute('aria-disabled', 'true');
          await page.keyboard.press('Enter');
        } finally {
          release();
        }
        await expect(panel.getByText(message, { exact: true })).toBeVisible();
        await expect(composer).toBeFocused();
        await expect(composer).toHaveValue('');
        await expect(submit).toHaveAttribute('aria-disabled', 'true');
        expect(fixture.writes).toHaveLength(index + 1);
      }
      expect(fixture.comments.map(({ body }) => body)).toEqual([
        'First synthetic comment',
        'Second synthetic comment',
      ]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      await expect(composer).toBeInViewport();
      await panel.screenshot({ path: info.outputPath('comment-composer.png') });
    });
  }
}
