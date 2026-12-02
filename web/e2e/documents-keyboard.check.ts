import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`Artifact keyboard flow at ${width}px in ${theme}`, async ({ page, baseURL }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const fixture = new LocalDocuments();
      fixture.markdown = 'A paragraph without headings.';
      fixture.links.push({
        id: 'existing-link',
        permission: 'comment',
        created_at: fixture.document.created_at,
      });
      await fixture.route(page, baseURL!);
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const title = page.getByRole('textbox', { name: 'Document title' });
      const save = page.getByRole('button', { name: 'Save', exact: true });
      await title.fill('Revised document');
      await save.press('Enter');
      await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
      await expect(title).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(page.getByRole('button', { name: 'Edit', exact: true })).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(page.getByRole('button', { name: 'Preview', exact: true })).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page.getByRole('heading', { name: 'Revised document', level: 1 })).toBeVisible();
      await page.keyboard.press('Tab');
      await expect(page.getByRole('button', { name: 'Comments', exact: true })).toBeFocused();

      await page.getByRole('button', { name: 'Share', exact: true }).press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Share Revised document' });
      const create = dialog.getByRole('button', { name: 'Create view link' });
      const links = dialog.getByRole('list', { name: 'Active share links' });
      await expect(create).toBeEnabled();
      await create.press('Enter');
      const newLink = links.getByRole('listitem').filter({ hasText: 'Can view' });
      await expect(newLink.getByRole('button', { name: 'Copy link' })).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(newLink.getByRole('button', { name: 'Revoke' })).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(newLink).toHaveCount(0);
      const remaining = links.getByRole('button', { name: 'Revoke' });
      await expect(remaining).toBeFocused();
      await remaining.press('Enter');
      await expect(links.getByRole('button', { name: 'Revoke' })).toHaveCount(0);
      await expect(create).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(dialog.getByRole('button', { name: 'Done' })).toBeFocused();
    });
  }
}
