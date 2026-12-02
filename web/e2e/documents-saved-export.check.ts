import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { expect, test, type Page } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const enabled = process.env.VITE_SAVED_DOCUMENT_EXPORT_ENABLED === 'true';
const actionName = 'Export saved document (JSON)';
const notice =
  'Includes the latest saved Markdown and its SHA-256 checksum. Keep a downloaded copy for access after deletion.';
const markdown = '# Product brief\n\nSaved content 文档.\n';
const sha256 = (value: string) => createHash('sha256').update(value, 'utf8').digest('hex');
const documentPath = `/api/v1/documents/${documentId}`;
const exportSourceUrl = new RegExp(`${documentPath}/source[?]revision=2$`);

function exportFixture() {
  const fixture = new LocalDocuments();
  fixture.markdown = markdown;
  fixture.document.source_revision = 2;
  fixture.document.size_bytes = Buffer.byteLength(markdown, 'utf8');
  fixture.document.sha256 = sha256(markdown);
  return fixture;
}

async function openFixture(page: Page, fixture: LocalDocuments, baseURL: string) {
  await fixture.route(page, baseURL);
  await page.goto('/artifacts');
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(page.getByRole('textbox', { name: 'Document content' })).toContainText(
    'Saved content 文档.',
  );
}

function exportStatus(page: Page) {
  return page.getByRole('status', { name: 'Saved document export', exact: true });
}

async function activatePendingExport(page: Page) {
  const status = exportStatus(page);
  await expect(status).toBeEmpty();
  await expect(status).toHaveAttribute('aria-live', 'polite');
  await expect(status).toHaveAttribute('aria-atomic', 'true');
  let release!: () => void;
  const pendingSource = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    exportSourceUrl,
    async (route) => {
      await pendingSource;
      await route.fallback();
    },
    { times: 1 },
  );
  try {
    const source = page.waitForRequest(exportSourceUrl);
    await page.getByRole('button', { name: actionName, exact: true }).focus();
    await page.keyboard.press('Enter');
    await source;
    const exporting = page.getByRole('button', { name: 'Exporting saved JSON…' });
    await expect(exporting).toBeFocused({ timeout: 2000 });
    await expect(exporting).toBeDisabled();
    await expect(status).toHaveText('Preparing saved document download.');
    await expect(page.getByRole('status').filter({ hasText: 'Unsaved changes' })).toHaveCount(1);
    await page.keyboard.press('Enter');
    await page.keyboard.press('Space');
    await expect(exporting).toBeFocused();
  } finally {
    release();
  }
}

if (!enabled) {
  test('LOCAL saved document export is absent in a default build', async ({ page, baseURL }) => {
    const fixture = exportFixture();
    await openFixture(page, fixture, baseURL!);
    await expect(page.getByRole('button', { name: /^Export saved/ })).toHaveCount(0);
    await expect(page.getByText(notice)).toHaveCount(0);
    await expect(exportStatus(page)).toHaveCount(0);
    expect(fixture.reads.filter(({ path }) => path === documentPath)).toHaveLength(1);
    expect(fixture.writes).toEqual([]);
  });
} else {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark']) {
      test(`LOCAL saved document export downloads verified owner content at ${width}px ${theme}`, async ({
        page,
        baseURL,
      }) => {
        const fixture = exportFixture();
        await page.setViewportSize({ width, height: 1000 });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await openFixture(page, fixture, baseURL!);
        await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
        const button = page.getByRole('button', { name: actionName, exact: true });
        const title = page.getByRole('textbox', { name: 'Document title' });
        await title.fill('Local unsaved title');
        await expect(button).toBeVisible();
        await expect(page.getByText(notice)).toBeVisible();
        await expect(button).toHaveAccessibleDescription(notice);
        await expect
          .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1))
          .toBe(true);
        const previousReads = fixture.reads.length;
        const pending = page.waitForEvent('download');
        await activatePendingExport(page);
        const download = await pending;
        await expect(exportStatus(page)).toHaveText('Saved document download started.');
        await expect(button).toBeFocused();
        expect(await download.failure()).toBeNull();
        expect(download.suggestedFilename()).toBe('document-Product-brief-r2.json');
        const saved = JSON.parse(await readFile((await download.path())!, 'utf8'));
        expect(saved).toEqual({
          format: 'cma.saved-document',
          version: 1,
          manifest: {
            title: 'Product brief',
            source_revision: 2,
            content_type: 'text/markdown;charset=utf-8',
            size_bytes: Buffer.byteLength(markdown, 'utf8'),
            sha256: sha256(markdown),
          },
          markdown,
        });
        expect(sha256(saved.markdown)).toBe(saved.manifest.sha256);
        expect(fixture.reads.slice(previousReads)).toEqual([
          { path: documentPath, query: '', token: undefined },
          { path: `${documentPath}/source`, query: '?revision=2', token: undefined },
        ]);
        await expect(exportStatus(page)).toBeEmpty();
        await expect(page.getByRole('status').filter({ hasText: 'Unsaved changes' })).toHaveCount(
          1,
        );
        await expect(title).toHaveValue('Local unsaved title');
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      });
    }
  }

  test('LOCAL saved document export keeps a shared reader outside the export scope', async ({
    page,
    baseURL,
  }) => {
    const fixture = exportFixture();
    fixture.document.owner_subject = 'another-owner';
    fixture.document.access = 'read';
    await openFixture(page, fixture, baseURL!);
    await expect(page.getByRole('button', { name: /^Export saved/ })).toHaveCount(0);
    await expect(page.getByText(notice)).toHaveCount(0);
    expect(fixture.reads.filter(({ path }) => path === documentPath)).toHaveLength(1);
    expect(fixture.writes).toEqual([]);
  });

  for (const { cause, width, theme } of [
    { cause: 'access loss', width: 390, theme: 'light' },
    { cause: 'access loss', width: 390, theme: 'dark' },
    { cause: 'access loss', width: 1600, theme: 'light' },
    { cause: 'access loss', width: 1600, theme: 'dark' },
    { cause: 'checksum mismatch', width: 390, theme: 'light' },
    { cause: 'checksum mismatch', width: 1600, theme: 'light' },
  ]) {
    test(`LOCAL saved document export denies download on ${cause} at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = exportFixture();
      await page.setViewportSize({ width, height: 1000 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await openFixture(page, fixture, baseURL!);
      await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
      const downloads: string[] = [];
      page.on('download', (download) => downloads.push(download.suggestedFilename()));
      const button = page.getByRole('button', { name: actionName });
      const previousReads = fixture.reads.length;
      if (cause === 'access loss') {
        await page.route(
          exportSourceUrl,
          (route) => route.fulfill({ status: 403, json: { code: 'document_forbidden' } }),
          { times: 1 },
        );
      } else {
        fixture.markdown = markdown.replace('Saved', 'Other');
      }
      await page.getByRole('textbox', { name: 'Document title' }).fill('Local unsaved title');
      await activatePendingExport(page);
      await expect(exportStatus(page)).toHaveText('Saved document export failed.');
      if (cause === 'access loss') {
        await expect(page.getByRole('alert')).toContainText('This document is no longer available');
        await expect(button).toHaveCount(0);
        await expect(page.getByText(notice)).toHaveCount(0);
        expect(fixture.reads.slice(previousReads)).toEqual([
          { path: documentPath, query: '', token: undefined },
        ]);
        await expect(page.getByRole('button', { name: 'Reload latest' })).toBeFocused({
          timeout: 2000,
        });
      } else {
        await expect(page.getByRole('alert')).toContainText(
          'The saved source failed its SHA-256 check',
        );
        await expect(button).toBeEnabled();
        await expect(button).toBeFocused();
        expect(fixture.reads.slice(previousReads)).toEqual([
          { path: documentPath, query: '', token: undefined },
          { path: `${documentPath}/source`, query: '?revision=2', token: undefined },
        ]);
      }
      await expect(exportStatus(page)).toBeEmpty();
      await expect(page.getByRole('alert')).toBeVisible();
      expect(downloads).toEqual([]);
      expect(fixture.writes).toEqual([]);
      if (cause === 'access loss') {
        await page.keyboard.press('Shift+Tab');
        await expect(page.getByRole('button', { name: 'Back to artifacts' })).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(page.getByRole('button', { name: 'Reload latest' })).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(page.getByRole('textbox', { name: 'Document title' })).toHaveValue(
          'Product brief',
        );
      }
    });
  }
}
