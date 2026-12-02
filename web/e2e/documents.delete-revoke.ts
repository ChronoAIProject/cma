import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const documentPath = `/api/v1/documents/${documentId}`;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL document deletion recovers at ${width}px ${theme}`, async ({ page, baseURL }) => {
      const fixture = new LocalDocuments();
      fixture.exists = false;
      fixture.deleteFailures = 1;
      await page.setViewportSize({ width, height: 1000 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/artifacts');
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      await page.getByRole('button', { name: 'New document', exact: true }).click();
      await page.getByRole('textbox', { name: 'Title', exact: true }).fill('Synthetic deletion');
      await page.getByRole('button', { name: 'Create document', exact: true }).click();
      await expect(page).toHaveURL(`/artifacts/${documentId}`);
      const content = page.getByRole('textbox', { name: 'Document content' });
      await expect(content).toBeVisible();
      const title = page.getByRole('textbox', { name: 'Document title' });
      await expect(title).toHaveValue('Synthetic deletion');
      const original = fixture.markdown;
      const read = async (suffix: string) =>
        page.evaluate(async (path) => {
          const response = await fetch(path, { cache: 'no-store' });
          return { status: response.status, body: await response.json() };
        }, documentPath + suffix);
      expect(await read('/source')).toMatchObject({ status: 200, body: { markdown: original } });
      const trigger = page.getByRole('button', { name: 'Delete document', exact: true });
      await trigger.focus();
      await page.keyboard.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Delete document?' });
      await expect(dialog).toContainText('Synthetic deletion');
      const confirm = dialog.getByRole('button', { name: 'Delete document' });
      await confirm.focus();
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('alert')).toContainText('Deletion has not been confirmed');
      await expect(dialog).toContainText('Synthetic deletion');
      expect(await read('/source')).toMatchObject({ status: 200, body: { markdown: original } });
      expect(await read('')).toMatchObject({ status: 200, body: { id: documentId } });
      await expect(page).toHaveURL(`/artifacts/${documentId}`);
      await page.screenshot({
        path: test.info().outputPath('delete-recovery.png'),
        animations: 'disabled',
      });
      await expect
        .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1))
        .toBe(true);
      const retry = dialog.getByRole('button', { name: 'Retry deletion' });
      await retry.focus();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL('/artifacts');
      await expect(page.getByRole('heading', { name: 'Artifacts', exact: true })).toBeVisible();
      await expect(page.getByRole('link', { name: /Synthetic deletion/ })).toHaveCount(0);
      expect(await read('')).toMatchObject({ status: 404 });
      expect(await read('/source')).toMatchObject({ status: 404 });
      const attempts = fixture.writes.filter((write) => write.method === 'DELETE');
      expect(attempts).toHaveLength(2);
      expect(attempts[0]?.key).toBeTruthy();
      expect(attempts[0]).toEqual(attempts[1]);
      expect(fixture.boundary.errors).toEqual([]);
    });

    test(`LOCAL share revocation reconciles server state at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalDocuments();
      fixture.markdown = '# Product brief';
      fixture.recipientNames.delete('Reviewer-A');
      fixture.shares.push({ subject: 'Reviewer-A', permission: 'read' });
      fixture.links.push({
        id: 'link_1',
        permission: 'comment',
        created_at: fixture.document.created_at,
      });
      fixture.revokeFailures = 1;
      await page.setViewportSize({ width, height: 1000 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto(`/artifacts/${documentId}`);
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      await page.getByRole('button', { name: 'Share', exact: true }).click();
      const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
      const people = dialog.getByRole('list', { name: 'People with access' });
      const links = dialog.getByRole('list', { name: 'Active share links' });
      const remove = people.getByRole('button', { name: 'Remove' });
      await expect(remove).toBeEnabled();
      const linkPermission = links.getByText(/^Can comment ·/);
      await expect(linkPermission).toBeVisible();
      await expect
        .poll(() =>
          linkPermission.evaluate((element) => element.scrollWidth <= element.clientWidth),
        )
        .toBe(true);
      await remove.focus();
      await page.keyboard.press('Enter');
      await expect(dialog.getByRole('alert')).toContainText('Revocation has not been confirmed');
      await expect(people).toContainText('Name unavailable (…ewer-A)');
      expect(fixture.shares).toEqual([{ subject: 'Reviewer-A', permission: 'read' }]);
      await expect(remove).toBeDisabled();
      await page.screenshot({
        path: test.info().outputPath('revoke-recovery.png'),
        animations: 'disabled',
      });
      const retry = dialog.getByRole('button', { name: 'Retry change' });
      await retry.focus();
      await page.keyboard.press('Enter');
      await expect(people.getByRole('listitem')).toHaveCount(0);
      expect(fixture.shares).toEqual([]);
      const revoke = links.getByRole('button', { name: 'Revoke' });
      await expect(revoke).toBeEnabled();
      // The server has already revoked this link, but the dialog still has its previous read.
      fixture.links = [];
      fixture.document.revision++;
      await revoke.focus();
      await page.keyboard.press('Enter');
      await expect(dialog.getByText('This share is no longer active.')).toBeVisible();
      await expect(links.getByRole('listitem')).toHaveCount(0);
      const attempts = fixture.writes.filter((write) => write.method === 'DELETE');
      expect(attempts).toHaveLength(3);
      expect(attempts[0]?.key).toBeTruthy();
      expect(attempts[0]).toEqual(attempts[1]);
      expect(attempts[2]?.path).toBe(`${documentPath}/share-links/link_1`);
      await expect
        .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1))
        .toBe(true);
      expect(fixture.boundary.errors).toEqual([]);
    });
  }
}
