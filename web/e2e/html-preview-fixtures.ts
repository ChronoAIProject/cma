import type { Page } from '@playwright/test';
import { previewBoundary } from './deliverable-preview-fixtures';

export const htmlPreviewHostCsp =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'";

export function previewFileListing(path: string, sizeBytes: number) {
  return [
    'synthetic-rendered-report-with-a-filename-long-enough-to-wrap.HTML',
    'clean.html',
    'empty.html',
    'notes.txt',
  ].map((name) => ({
    name,
    path: path ? path + '/' + name : name,
    kind: 'file',
    size_bytes: sizeBytes,
    hidden: false,
  }));
}

export async function setupHtmlPreview(
  page: Page,
  baseURL: string,
  deliveries?: Parameters<typeof previewBoundary>[2],
) {
  const fixture = await previewBoundary(page, baseURL, deliveries);
  await page.route(
    (url) => url.pathname === '/agents/agt_contract',
    async (route) =>
      route.fulfill({
        response: await route.fetch(),
        headers: {
          'content-security-policy': htmlPreviewHostCsp,
          'content-type': 'text/html; charset=utf-8',
        },
      }),
  );
  return fixture;
}

export async function openDelivery(page: Page, name = 'unsafe.html') {
  const back = page.getByRole('button', { name: 'Back to conversation' });
  if (await back.isVisible()) await back.click();
  await page.getByText('Verified deliveries.', { exact: true }).scrollIntoViewIfNeeded();
  const card = page.getByRole('button', { name: `Preview ${name}`, exact: true });
  await card.click();
  return card;
}
