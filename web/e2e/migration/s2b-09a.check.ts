import { expect, test } from '@playwright/test';
import { documentId, LocalDocuments } from '../documents.fixture';

for (const [width, appearance] of [
  [390, 'light'],
  [1600, 'dark'],
] as const) {
  test(`document retry and comments at ${width}px in ${appearance}`, async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The document fixture needs the development server URL.');
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), appearance);
    const fixture = new LocalDocuments();
    fixture.markdown = '# Product brief';
    await fixture.route(page, baseURL);
    let allowed = false;
    await page.route(new RegExp(`/api/v1/documents/${documentId}$`), (route) =>
      allowed
        ? route.fallback()
        : route.fulfill({ status: 404, json: { code: 'document_not_found' } }),
    );
    await page.goto(`/artifacts/${documentId}`);
    await expect(page.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Document content' })).toHaveCount(0);
    allowed = true;
    await page.getByRole('button', { name: 'Reload latest' }).press('Enter');
    await expect(page.getByRole('textbox', { name: 'Document content' })).toContainText(
      'Product brief',
    );
    const comments = page.getByRole('button', { name: 'Comments', exact: true });
    await comments.press('Enter');
    await expect(page.getByRole('region', { name: 'Document comments' })).toBeVisible();
    await page.getByRole('button', { name: 'Close comments' }).press('Enter');
    await expect(comments).toBeFocused();
    await expect(page.locator('html')).toHaveCSS('color-scheme', appearance);
    expect(fixture.writes).toEqual([]);
  });
}
