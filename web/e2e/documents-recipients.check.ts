import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL document recipient names persist after sharing and reopening at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalDocuments();
      fixture.markdown = '# Product brief';
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      const share = page.getByRole('button', { name: 'Share', exact: true });
      await share.focus();
      await page.keyboard.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
      const search = dialog.getByRole('textbox', { name: 'Find share recipients' });
      const add = dialog.getByRole('button', { name: 'Add person' });
      const grants = dialog.getByRole('list', { name: 'People with access' }).getByRole('listitem');
      await expect(search).toBeEnabled();
      const status = dialog.getByRole('status');
      await expect(status).toBeAttached();
      await expect(status).toHaveAttribute('aria-atomic', 'true');
      for (const subject of ['missing.recipient@example.test', 'definitely-not-a-nyxid-user']) {
        const lookup = page.waitForResponse((response) => {
          const url = new URL(response.url());
          return (
            url.pathname.endsWith('/share-recipients') && url.searchParams.get('q') === subject
          );
        });
        await search.fill(subject);
        const response = await lookup;
        expect(response.ok()).toBe(true);
        expect(await response.json()).toEqual([]);
        await expect(status).toHaveText('No matching people.');
        await expect(search).toHaveValue(subject);
        await expect(add).toBeDisabled();
        await page.keyboard.press('Enter');
        await expect(search).toBeFocused();
        await expect(grants).toHaveCount(0);
      }
      expect(fixture.writes).toEqual([]);

      await search.fill('reviewer');
      const select = dialog.getByRole('button', { name: 'Select Local Reviewer (Reviewer-A)' });
      await expect(select).toBeVisible();
      await page.keyboard.press('Tab');
      await expect(select).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('list', { name: 'Selected recipients' })).toContainText(
        'Reviewer-A',
      );
      await add.focus();
      await page.keyboard.press('Enter');
      await expect(grants).toHaveCount(1);
      await expect(grants.first().getByText('Local Reviewer', { exact: true })).toBeVisible();
      await expect(grants.first().getByText('Can view', { exact: true })).toBeVisible();
      expect(fixture.writes).toEqual([
        expect.objectContaining({
          method: 'PUT',
          path: `/api/v1/documents/${documentId}/shares/Reviewer-A`,
        }),
      ]);
      await expect(dialog.locator(':focus')).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(share).toBeFocused();
      fixture.reviewer.display_name = 'Renamed directory profile';
      fixture.shares.push({ subject: 'legacy-person-123456', permission: 'read' });
      for (const reload of [false, true]) {
        if (reload) await page.reload();
        await share.press('Enter');
        await expect(grants).toHaveCount(2);
        await expect(grants.first().getByText('Local Reviewer', { exact: true })).toBeVisible();
        await expect(grants.last()).toContainText('Name unavailable (…123456)');
        await expect(grants.last()).not.toContainText('legacy-person-123456');
        await expect(dialog.locator(':focus')).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(share).toBeFocused();
      }
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.boundary.errors).toEqual([]);
    });
  }
}
