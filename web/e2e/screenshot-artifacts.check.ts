import { expect, type Page } from '@playwright/test';
import { LocalDocuments } from './documents.fixture';
import { test } from './screenshot-regression.fixture';

test.describe('Artifacts', () => {
  test.beforeEach(async ({ page, baseURL, appearance }) => {
    await new LocalDocuments().route(page, baseURL!);
    // The document load event can precede the lazy app and Artifacts modules on a cold server.
    const [list] = await Promise.all([
      page.waitForResponse((response) => {
        const url = new URL(response.url());
        return (
          url.origin === baseURL &&
          url.pathname === '/api/v1/documents' &&
          response.request().method() === 'GET'
        );
      }),
      page.goto('/artifacts'),
    ]);
    expect(list.status()).toBe(200);
    await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
      appearance === 'dark' ? 1 : 0,
    );
    await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  });

  test('search with no matches', async ({ page, capture }) => {
    await page.getByRole('searchbox', { name: 'Search artifacts' }).fill('missing');
    await expect(page.getByText('No matching documents', { exact: true })).toBeVisible();
    const reset = page.getByRole('button', { name: 'Clear search', exact: true });
    await reset.evaluate((button) => {
      const margin = button.style.scrollMarginBlockEnd;
      button.style.scrollMarginBlockEnd = '1px';
      button.scrollIntoView({ block: 'nearest', behavior: 'instant' });
      button.style.scrollMarginBlockEnd = margin;
    });
    await expect(reset).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole('heading', { name: 'Artifacts', exact: true })).toBeInViewport({
      ratio: 1,
    });
    await capture('artifacts-search-empty');
  });

  test('loaded editor', async ({ page, capture }) => {
    await openEditor(page);
    await capture('artifact-editor');
  });

  test('selected share recipient', async ({ page, capture }) => {
    await openEditor(page);
    await page.getByRole('button', { name: 'Share', exact: true }).click();
    const share = page.getByRole('dialog', { name: 'Share Product brief' });
    await share.getByRole('combobox', { name: 'Find share recipients' }).fill('reviewer');
    await share.getByRole('option', { name: /Local Reviewer.*Reviewer-A/ }).click();
    await expect(share.getByRole('list', { name: 'Selected recipients' })).toContainText(
      'Reviewer-A',
    );
    await capture('artifact-share');
  });
});

async function openEditor(page: Page) {
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(page.getByRole('toolbar', { name: 'Document formatting' })).toBeVisible();
  const content = page.getByRole('textbox', { name: 'Document content', exact: true });
  await expect(content.getByRole('table')).toBeVisible();
  const diagram = content.getByRole('img', { name: 'Mermaid diagram', exact: true });
  await expect(diagram).toBeVisible();
  await expect
    .poll(() =>
      diagram.evaluate((image: HTMLImageElement) => image.complete && image.naturalWidth > 0),
    )
    .toBe(true);
}
