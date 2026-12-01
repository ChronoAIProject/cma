import { expect } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';
import { operationsAccessibilityTest } from './operations-a11y-matrix';

operationsAccessibilityTest(
  'LOCAL posting a comment keeps focus in the discussion',
  async ({ page, baseURL }) => {
    if (page.viewportSize()?.width === 390) await page.setViewportSize({ width: 390, height: 844 });
    const fixture = new LocalDocuments();
    await fixture.route(page, baseURL!);
    let releasePost!: () => void;
    const pendingPost = new Promise<void>((resolve) => {
      releasePost = resolve;
    });
    let attempts = 0;
    await page.route(`**/api/v1/documents/${documentId}/comments`, async (route) => {
      if (route.request().method() !== 'POST') return route.fallback();
      if (++attempts === 1) {
        await pendingPost;
        return route.fulfill({ status: 503, json: { code: 'document_unavailable' } });
      }
      return route.fallback();
    });
    await page.goto(`/artifacts/${documentId}`);
    await page.getByRole('button', { name: 'Comments', exact: true }).click();
    const panel = page.getByRole('complementary', { name: 'Document comments' });
    const composer = panel.getByRole('textbox', { name: 'Add a comment' });
    const submit = panel.getByRole('button', { name: 'Comment', exact: true });
    await composer.fill('A follow-up for the document.');
    await page.keyboard.press('Tab');
    await expect(submit).toBeFocused();
    try {
      await page.keyboard.press('Enter');
      await expect(panel.getByRole('button', { name: 'Posting…' })).toBeDisabled();
      await expect(composer).toBeFocused();
      await expect(composer).toHaveAttribute('readonly', '');
    } finally {
      releasePost();
    }
    const retry = panel.getByRole('button', { name: 'Retry comment' });
    await expect(retry).toBeEnabled();
    await expect(composer).toBeFocused();
    await expect(
      panel.getByRole('status').filter({ hasText: 'Retry the same comment.' }),
    ).toBeAttached();
    await expect(composer).toHaveValue('A follow-up for the document.');
    await page.keyboard.press('Tab');
    await expect(retry).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(panel.getByText('A follow-up for the document.', { exact: true })).toBeVisible();
    await expect(composer).toBeFocused();
    await expect(composer).toBeEditable();
    await expect(composer).toHaveValue('');
    await expect(submit).toBeDisabled();
    await expect(panel.getByText('Comment posted.')).toHaveAttribute('aria-live', 'polite');

    await composer.fill('A second comment sent by pointer.');
    await submit.click();
    await expect(
      panel.getByText('A second comment sent by pointer.', { exact: true }),
    ).toBeVisible();
    await expect(composer).toBeFocused();
    await expect(composer).toBeInViewport({ ratio: 1 });
    await expect(submit).toBeDisabled();
    expect(attempts).toBe(3);
    expect(fixture.boundary.errors).toEqual([]);
  },
);
