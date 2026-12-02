import { expect, type Page, type Route } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';
import { operationsAccessibilityTest } from './operations-a11y-matrix';

async function openDocument(page: Page, baseURL: string, fixture = new LocalDocuments()) {
  fixture.markdown = 'A paragraph with no body headings.';
  await fixture.route(page, baseURL);
  await page.goto(`/artifacts/${documentId}`);
  await expect(page.getByRole('textbox', { name: 'Document content' })).toHaveText(
    fixture.markdown,
  );
  return fixture;
}

operationsAccessibilityTest(
  'Saving an Artifact returns focus to its title',
  async ({ page, baseURL }) => {
    const fixture = await openDocument(page, baseURL!);
    const title = page.getByRole('textbox', { name: 'Document title' });
    await title.fill('Updated brief');
    await page.getByRole('button', { name: 'Save', exact: true }).press('Enter');
    await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
    await expect(title).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('button', { name: 'Edit', exact: true })).toBeFocused();
    expect(fixture.writes).toHaveLength(1);
  },
);

operationsAccessibilityTest(
  'Reading view exposes read-only document content',
  async ({ page, baseURL }) => {
    await openDocument(page, baseURL!);
    const content = page.getByRole('textbox', { name: 'Document content' });
    await page.getByRole('button', { name: 'Preview', exact: true }).press('Enter');
    await expect(content).toHaveAttribute('contenteditable', 'false');
    await expect(content).toHaveAttribute('aria-readonly', 'true');
    await page.getByRole('button', { name: 'Edit', exact: true }).press('Enter');
    await expect(content).toHaveAttribute('contenteditable', 'true');
    await expect(content).toHaveAttribute('aria-readonly', 'false');
  },
);

operationsAccessibilityTest(
  'Reading view exposes the Artifact title as a heading',
  async ({ page, baseURL }) => {
    const fixture = await openDocument(page, baseURL!);
    const preview = page.getByRole('button', { name: 'Preview', exact: true });
    await preview.press('Enter');
    await expect(
      page.getByRole('heading', { level: 1, name: fixture.document.title }),
    ).toBeVisible();
    await expect(preview).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('button', { name: 'Comments', exact: true })).toBeFocused();
    expect(fixture.writes).toEqual([]);
  },
);

operationsAccessibilityTest(
  'Creating a share link focuses its copy control',
  async ({ page, baseURL }) => {
    const fixture = await openDocument(page, baseURL!);
    const share = page.getByRole('button', { name: 'Share', exact: true });
    await share.press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
    const create = dialog.getByRole('button', { name: 'Create view link' });
    await expect(create).toBeEnabled();
    let release!: () => void;
    const settled = new Promise<void>((resolve) => {
      release = resolve;
    });
    const holdRefresh = async (route: Route) => {
      if (route.request().method() === 'GET') await settled;
      await route.fallback();
    };
    await page.route('**/share-links', holdRefresh);
    await create.press('Enter');
    try {
      await expect(dialog.getByText('Refreshing access…')).toBeVisible();
      await expect(create).toBeFocused();
      await expect(create).toBeDisabled();
      await page.keyboard.press('Enter');
      expect(fixture.writes).toHaveLength(1);
    } finally {
      release();
    }
    await expect(dialog.getByRole('button', { name: 'Copy link' })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(dialog.getByRole('button', { name: 'Revoke' })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(share).toBeFocused();
  },
);

operationsAccessibilityTest(
  'Revoking share links keeps focus at the links list',
  async ({ page, baseURL }) => {
    const fixture = new LocalDocuments();
    fixture.links = ['first', 'second'].map((id) => ({
      id,
      permission: 'read',
      created_at: fixture.document.created_at,
    }));
    await openDocument(page, baseURL!, fixture);
    await page.getByRole('button', { name: 'Share', exact: true }).press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Share Product brief' });
    const revoke = dialog.getByRole('button', { name: 'Revoke' });
    const done = dialog.getByRole('button', { name: 'Done', exact: true });
    await expect(revoke.first()).toBeEnabled();
    await revoke.first().press('Enter');
    await expect(revoke).toHaveCount(1);
    await expect(revoke).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(done).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(revoke).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(revoke).toHaveCount(0);
    await expect(dialog.getByRole('button', { name: 'Create view link' })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(done).toBeFocused();
  },
);
