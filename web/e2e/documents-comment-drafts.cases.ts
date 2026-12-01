import { expect, test } from '@playwright/test';
import { documentCapacityAppearance } from './documents-capacity.fixture';
import { LocalDocuments, documentId } from './documents.fixture';

export function registerDocumentCommentDraftCases() {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL closing document comments retains its draft at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '# Local test document';
        await documentCapacityAppearance(page, width, theme);
        await fixture.route(page, baseURL!);
        await page.goto(`/artifacts/${documentId}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);

        const toggle = page.getByRole('button', { name: 'Comments', exact: true });
        const panel = page.getByRole('complementary', { name: 'Document comments' });
        const composer = panel.getByRole('textbox', { name: 'Add a comment' });
        const close = panel.getByRole('button', { name: 'Close comments' });
        await toggle.click();
        for (const [index, draft] of [
          'First synthetic draft',
          'Second synthetic draft',
        ].entries()) {
          await expect(panel.getByText('No comments yet.')).toBeVisible();
          await composer.fill(draft);
          if (index === 0) {
            await close.focus();
            await page.keyboard.press('Enter');
          } else {
            await close.click();
          }
          await expect(toggle).toBeFocused();
          await expect(page.locator('.document-comments')).toHaveCount(0);
          await page.keyboard.press('Enter');
          await expect(composer).toHaveValue(draft);
        }
        const commentPath = `/api/v1/documents/${documentId}/comments`;
        await expect
          .poll(() => fixture.reads.filter(({ path }) => path === commentPath).length)
          .toBe(3);
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        await expect(composer).toBeInViewport();
        await panel.screenshot({ path: info.outputPath('retained-comment-draft.png') });
      });
    }
  }
}
