import { expect, test, type Page } from '@playwright/test';
import { documentId, LocalDocuments } from './documents.fixture';

const documentUrl = `/artifacts/${documentId}`;
const documentRequest = new RegExp(`/api/v1/documents/${documentId}$`);
const diagnostic = 'Synthetic service diagnostic';

async function expectErrorLayout(page: Page, theme: 'light' | 'dark') {
  await expect(page.getByRole('alert')).toBeInViewport();
  await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
    .toBeLessThanOrEqual(page.viewportSize()!.width);
}

test.describe.configure({ mode: 'parallel' });

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('a missing document offers link guidance and a way back', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalDocuments();
        await fixture.route(page, baseURL!);
        await page.route(documentRequest, (route) =>
          route.fulfill({ status: 404, json: { detail: diagnostic } }),
        );
        await page.goto(documentUrl);

        const heading = page.getByRole('heading', { name: 'Document unavailable' });
        const alert = page.getByRole('alert');
        await expect(heading).toBeVisible();
        await expect(page).toHaveTitle('Document unavailable · CMA');
        await expect(alert).toContainText('Check the link or ask the sender for access.');
        await expect(alert).not.toContainText(diagnostic);
        await expect(page.getByRole('button', { name: 'Comments', exact: true })).toHaveCount(0);
        await page.getByRole('button', { name: 'Reload latest' }).click();
        await expect(heading).toBeVisible();
        await expect(page).toHaveTitle('Document unavailable · CMA');
        await expectErrorLayout(page, theme);
        await page.screenshot({
          path: info.outputPath(`${width}-${theme}-missing.png`),
          animations: 'disabled',
        });

        await page.getByRole('button', { name: 'Back to artifacts' }).click();
        await expect(page.getByRole('heading', { name: 'Artifacts', exact: true })).toBeVisible();
        await expect(page).toHaveTitle('Artifacts · CMA');
        await page.goBack();
        await expect(page).toHaveTitle('Document unavailable · CMA');
        await page.goForward();
        await expect(page).toHaveTitle('Artifacts · CMA');
        expect(fixture.writes).toEqual([]);
      });

      test('a temporary read failure recovers the document and comments', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '# Product brief';
        await fixture.route(page, baseURL!);
        await page.route(
          documentRequest,
          (route) => route.fulfill({ status: 503, json: { detail: diagnostic } }),
          { times: 1 },
        );
        await page.goto(documentUrl);

        const alert = page.getByRole('alert');
        const comments = page.getByRole('button', { name: 'Comments', exact: true });
        await expect(page.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
        await expect(page).toHaveTitle('Document unavailable · CMA');
        await expect(alert).toContainText('Try again in a moment.');
        await expect(alert).not.toContainText(diagnostic);
        await expect(comments).toHaveCount(0);
        await expectErrorLayout(page, theme);
        await page.screenshot({
          path: info.outputPath(`${width}-${theme}-temporary.png`),
          animations: 'disabled',
        });

        await page.getByRole('button', { name: 'Reload latest' }).click();
        await expect(page.getByRole('textbox', { name: 'Document title' })).toHaveValue(
          'Product brief',
        );
        await expect(page.getByRole('textbox', { name: 'Document content' })).toContainText(
          'Product brief',
        );
        await expect(page).toHaveTitle('Product brief · CMA');
        await expect(alert).toHaveCount(0);
        await comments.click();
        await expect(page.getByRole('region', { name: 'Document comments' })).toBeVisible();
        expect(fixture.writes).toEqual([]);
      });

      test('an interrupted Artifacts list restores the list on Retry', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalDocuments();
        await fixture.route(page, baseURL!);
        await page.route(/\/api\/v1\/documents\?/, (route) => route.abort('failed'), { times: 1 });
        await page.goto('/artifacts');

        const alert = page.getByRole('alert');
        await expect(alert).toContainText(
          'Couldn’t load Artifacts. Check your connection and try again.',
        );
        await expect(page.getByRole('link', { name: /Product brief/ })).toHaveCount(0);
        await expectErrorLayout(page, theme);
        await page.screenshot({
          path: info.outputPath(`${width}-${theme}-artifacts.png`),
          animations: 'disabled',
        });

        await page.getByRole('button', { name: 'Retry', exact: true }).click();
        await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
        await expect(alert).toHaveCount(0);
        expect(fixture.writes).toEqual([]);
      });
    });
  }
}
