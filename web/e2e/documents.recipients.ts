import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL named grants stay identifiable after reopening Share at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalDocuments();
      fixture.shares = [
        { subject: 'Reviewer-A', display_name: 'Local Reviewer', permission: 'read' },
        { subject: 'Legacy-Reviewer', permission: 'comment' },
      ];
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);

      const share = page.getByRole('button', { name: 'Share', exact: true });
      const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
      const people = dialog.getByRole('list', { name: 'People with access' });
      for (const reload of [false, false, true]) {
        if (reload) await page.reload();
        await share.press('Enter');
        await expect(people.getByText('Local Reviewer', { exact: true })).toBeVisible();
        await expect(people.getByText('Legacy-Reviewer', { exact: true })).toBeVisible();
        await dialog.getByRole('button', { name: 'Done', exact: true }).press('Enter');
        await expect(dialog).toBeHidden();
        await expect(share).toBeFocused();
      }
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    });

    test(`LOCAL unresolved document recipients leave sharing unchanged at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalDocuments();
      fixture.markdown = '# Product brief';
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      const share = page.getByRole('button', { name: 'Share', exact: true });
      await share.focus();
      await page.keyboard.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
      const search = dialog.getByRole('combobox', { name: 'Find share recipients' });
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
      await expect(dialog.getByRole('listbox', { name: 'Matching people' })).toBeVisible();
      await search.press('Escape');
      await expect(dialog).toBeVisible();
      await expect(search).toHaveValue('reviewer');
      await expect(search).toHaveAttribute('aria-expanded', 'false');
      await search.fill('review');
      const select = dialog.getByRole('option', { name: /Local Reviewer.*Reviewer-A/ });
      await expect(select).toBeVisible();
      await page.keyboard.press('ArrowDown');
      await expect(search).toBeFocused();
      await expect(search).toHaveAttribute(
        'aria-activedescendant',
        (await select.getAttribute('id'))!,
      );
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('list', { name: 'Selected recipients' })).toContainText(
        'Reviewer-A',
      );
      await expect(search).toBeFocused();
      await expect(dialog.getByRole('listbox', { name: 'Matching people' })).toHaveCount(0);
      await search.press('Tab');
      const remove = dialog.getByRole('button', { name: 'Remove Local Reviewer' });
      await expect(remove).toBeFocused();
      await remove.press('Enter');
      await expect(search).toBeFocused();
      await expect(add).toBeDisabled();
      await search.fill('reviewer');
      await select.click();
      await expect(search).toBeFocused();
      await add.focus();
      await page.keyboard.press('Enter');
      await expect(grants).toHaveCount(1);
      await expect(grants.first().getByText('Reviewer-A', { exact: true })).toBeVisible();
      await expect(grants.first().getByText('Can view', { exact: true })).toBeVisible();
      expect(fixture.writes).toEqual([
        expect.objectContaining({
          method: 'PUT',
          path: `/api/v1/documents/${documentId}/shares/Reviewer-A`,
        }),
      ]);
      await page.keyboard.press('Escape');
      await expect(share).toBeFocused();
      await page.reload();
      await share.click();
      await expect(grants).toHaveCount(1);
      await expect(grants.first()).toContainText('Reviewer-A');
      expect(fixture.boundary.errors).toEqual([]);
    });
  }
}
