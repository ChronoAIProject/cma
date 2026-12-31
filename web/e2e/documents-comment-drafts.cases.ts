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
        const panel = page.getByRole('region', { name: 'Document comments' });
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
          await expect(page.getByRole('region', { name: 'Document comments' })).toHaveCount(0);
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

      test(`LOCAL comment retry retains feedback and the original key at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '# Local test document';
        await documentCapacityAppearance(page, width, theme);
        await fixture.route(page, baseURL!);
        const commentPath = `/api/v1/documents/${documentId}/comments`;
        const writes: { key: string | undefined; body: unknown }[] = [];
        const failure = 'Comment could not be confirmed.';
        await page.route(`**${commentPath}*`, async (route) => {
          const request = route.request();
          if (request.method() === 'POST') {
            writes.push({
              key: request.headers()['idempotency-key'],
              body: request.postDataJSON(),
            });
            if (writes.length === 1) {
              await route.fulfill({ status: 503, json: { detail: failure } });
              return;
            }
          }
          await route.fallback();
        });
        await page.goto(`/artifacts/${documentId}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const toggle = page.getByRole('button', { name: 'Comments', exact: true });
        const panel = page.getByRole('region', { name: 'Document comments' });
        const composer = panel.getByRole('textbox', { name: 'Add a comment' });
        const retry = panel.getByRole('button', { name: 'Retry comment' });
        const draft = 'Retain this comment.';
        await toggle.click();
        await expect(panel.getByText('No comments yet.')).toBeVisible();
        await composer.fill(draft);
        await panel.getByRole('button', { name: 'Comment', exact: true }).click();
        await expect(panel.getByRole('alert')).toHaveText(failure);
        await panel.getByRole('button', { name: 'Close comments' }).click();
        await expect(toggle).toBeFocused();
        await expect(panel).toHaveCount(0);
        await toggle.press('Enter');
        await expect
          .poll(() => fixture.reads.filter(({ path }) => path === commentPath).length)
          .toBe(2);
        await expect(panel.getByText('No comments yet.')).toBeVisible();
        await expect(panel.getByRole('alert')).toHaveText(failure);
        await expect(panel.getByRole('alert')).toBeInViewport();
        await expect(composer).toHaveValue(draft);
        await expect(composer).toBeDisabled();
        await expect(retry).toBeEnabled();
        await retry.click();
        await expect(panel.getByText(draft, { exact: true })).toBeVisible();
        await expect(panel.getByRole('alert')).toHaveCount(0);
        await expect(composer).toBeEnabled();
        await expect(composer).toHaveValue('');
        expect(writes).toEqual([
          { key: expect.any(String), body: { body: draft, document_revision: 1 } },
          { key: writes[0]?.key, body: { body: draft, document_revision: 1 } },
        ]);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      });
    }
  }
}
