import assert from 'node:assert/strict';
import { test, expect, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { LocalDocuments, documentId } from './documents.fixture';
import {
  deleteSpareDocument,
  documentCapacityAppearance,
  routeDocumentCapacity,
} from './documents-capacity.fixture';
import { emulateHidden } from './fe-auth-reads.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { registerDocumentCommentDraftCases } from './documents-comment-drafts.cases';
import { registerDocumentRedesignCases } from './redesign-document.cases';
import './documents.link-checklist';

registerDocumentRedesignCases();
registerDocumentCommentDraftCases();

test('LOCAL unsaved title uses native refresh and tab-close confirmation after user input', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto(`/artifacts/${documentId}`);
  const title = page.getByRole('textbox', { name: 'Document title' });
  await title.fill('Unsaved title');
  await expect(page.locator('.document-workspace__save-status')).toHaveText('Unsaved changes');
  const refreshDialog = page.waitForEvent('dialog');
  const refresh = page.reload({ timeout: 2_000 }).catch(() => undefined);
  const dialog = await refreshDialog;
  expect(dialog.type()).toBe('beforeunload');
  await dialog.dismiss();
  await refresh;
  await expect(title).toHaveValue('Unsaved title');
  const closeDialog = page.waitForEvent('dialog');
  await page.close({ runBeforeUnload: true });
  const closing = await closeDialog;
  expect(closing.type()).toBe('beforeunload');
  await closing.dismiss();
  await expect(title).toHaveValue('Unsaved title');
  expect(page.isClosed()).toBe(false);
  expect(fixture.writes).toEqual([]);
  expect(fixture.boundary.errors).toEqual([]);
  const closed = page.waitForEvent('close');
  const finalDialog = page.waitForEvent('dialog');
  await page.close({ runBeforeUnload: true });
  await (await finalDialog).accept();
  await closed;
});

async function openDocument(page: Page, baseURL: string) {
  const fixture = new LocalDocuments();
  fixture.markdown = '# Saved body';
  await fixture.route(page, baseURL);
  await page.goto('/artifacts');
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(page.getByRole('textbox', { name: 'Document content', exact: true })).toBeVisible();
  return fixture;
}
const titleOf = (page: Page) => page.getByRole('textbox', { name: 'Document title' });
const editorOf = (page: Page) =>
  page.getByRole('textbox', { name: 'Document content', exact: true });
const confirm = (page: Page) => page.getByRole('dialog', { name: 'Leave without saving?' });
const stay = (page: Page) =>
  confirm(page).getByRole('button', { name: 'Stay', exact: true }).click();
const leave = (page: Page) =>
  confirm(page).getByRole('button', { name: 'Leave without saving', exact: true }).click();

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL retained byte refusal keeps the save draft at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await documentCapacityAppearance(page, width, theme);
      const { attempts, fixture, holdRefusal } = await routeDocumentCapacity(page, baseURL!, {
        bytes: 21,
      });
      await page.goto(`/artifacts/${documentId}`);
      const editor = editorOf(page);
      const save = page.getByRole('button', { name: 'Save', exact: true });
      const saveStatus = page.locator('.document-workspace__save-status');
      await editor.fill('First');
      await save.click();
      await expect(saveStatus).toHaveText('Saved');
      expect(attempts[0]?.projected).toBe(21);
      expect(fixture.writes).toHaveLength(1);

      await titleOf(page).fill('Retained draft');
      await editor.fill('x');
      const release = holdRefusal();
      await save.focus();
      await page.keyboard.press('Enter');
      await expect(saveStatus).toHaveText('Saving…');
      await expect(save).toBeFocused();
      await expect(save).toBeDisabled();
      await page.keyboard.press('Enter');
      release();
      const notice = page
        .getByRole('alert')
        .filter({ hasText: 'document storage or version limit' });
      await expect(notice).toContainText('Download a copy of your draft');
      await expect(save).toBeFocused();
      expect(attempts[1]?.projected).toBe(22);
      expect(attempts).toHaveLength(2);
      expect(fixture.writes).toHaveLength(1);
      await expect(saveStatus).toHaveText('Unsaved changes');
      await expect(titleOf(page)).toHaveValue('Retained draft');
      await expect(editor).toHaveText('x');
      const exported = page.waitForEvent('download');
      await notice.getByRole('button', { name: 'Download draft' }).click();
      const file = await exported;
      expect(file.suggestedFilename()).toBe('Retained draft.md');
      expect(await readFile((await file.path())!, 'utf8')).toBe('x');
      await expect
        .poll(() => notice.evaluate((node) => node.scrollWidth <= node.clientWidth))
        .toBe(true);

      await page.getByRole('button', { name: 'Back to artifacts' }).click();
      await leave(page);
      await deleteSpareDocument(page);
      await page.getByRole('link', { name: /Product brief/ }).click();
      await expect(notice).toBeVisible();
      await expect(titleOf(page)).toHaveValue('Retained draft');
      await expect(editor).toHaveText('x');
      await save.click();
      await expect(saveStatus).toHaveText('Saved');
      await expect(notice).toHaveCount(0);
      expect(attempts[2]?.body).toEqual(attempts[1]?.body);
      expect(attempts[2]?.projected).toBe(14);
      expect(fixture.writes).toHaveLength(2);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    });
  }
}

test('LOCAL oversized save request keeps the draft and offers a size-specific recovery', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.markdown = 'Original';
  await fixture.route(page, baseURL!);
  await page.route(`**/api/v1/documents/${documentId}`, async (route) => {
    if (route.request().method() !== 'PATCH') return route.fallback();
    await route.fulfill({
      status: 413,
      contentType: 'application/problem+json',
      json: { code: 'invalid_json', detail: 'Request body too large' },
    });
  });
  await page.goto(`/artifacts/${documentId}`);
  const editor = editorOf(page);
  await expect(editor).toHaveText('Original');
  await editor.fill('Text to keep');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const notice = page.getByRole('alert').filter({ hasText: 'The save request is too large' });
  await expect(notice).toContainText('Shorten the content or remove embedded images');
  await expect(notice.getByRole('button', { name: 'Download draft' })).toBeEnabled();
  await expect(editor).toHaveText('Text to keep');
  expect(fixture.writes).toEqual([]);
});

for (const change of ['title', 'body', 'both']) {
  test(`LOCAL unsaved ${change} cancels Back and sidebar navigation without replacing the editor`, async ({
    page,
    baseURL,
  }) => {
    const fixture = await openDocument(page, baseURL!);
    const editor = editorOf(page);
    const original = await editor.elementHandle();
    if (change !== 'body') await titleOf(page).fill('Retained title');
    if (change !== 'title') {
      await editor.click();
      await editor.press('ControlOrMeta+End');
      await page.keyboard.type(' retained body');
    }
    const expectedTitle = await titleOf(page).inputValue();
    const expectedBody = await editor.textContent();
    const url = page.url();
    const history = await page.evaluate(() => ({
      state: window.history.state,
      length: window.history.length,
    }));
    await page.getByRole('button', { name: 'Back to artifacts' }).click();
    await stay(page);
    await expect(titleOf(page)).toHaveValue(expectedTitle);
    await expect(editor).toHaveText(expectedBody!);
    expect(await editor.evaluate((node, original) => node === original, original)).toBe(true);
    expect(page.url()).toBe(url);
    expect(
      await page.evaluate(() => ({ state: window.history.state, length: window.history.length })),
    ).toEqual(history);
    await page.getByRole('button', { name: 'Preview', exact: true }).click();
    await expect(page.locator('header').getByRole('heading', { level: 1 })).toHaveText(
      expectedTitle,
    );
    await expect(titleOf(page)).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
    await page.getByRole('link', { name: 'Artifacts', exact: true }).click();
    await stay(page);
    expect(await editor.evaluate((node, original) => node === original, original)).toBe(true);
    expect(fixture.writes).toEqual([]);
    await page.getByRole('button', { name: 'Back to artifacts' }).click();
    await leave(page);
    await expect(page).toHaveURL(/\/artifacts$/);
    expect(await page.evaluate(() => window.history.length)).toBe(history.length + 1);
    expect(fixture.writes).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  });
}

test('LOCAL unsaved browser Back and Forward restore the same history entry on Stay', async ({
  page,
  baseURL,
}) => {
  const fixture = await openDocument(page, baseURL!);
  await titleOf(page).fill('History draft');
  const original = await editorOf(page).elementHandle();
  const source = await page.evaluate(() => window.history.state);
  await page.evaluate(() => window.history.back());
  await expect(confirm(page)).toBeVisible();
  await expect(page).toHaveURL(new RegExp(`/artifacts/${documentId}$`));
  expect(await page.evaluate(() => window.history.state)).toEqual(source);
  await stay(page);
  expect(await editorOf(page).evaluate((node, original) => node === original, original)).toBe(true);
  await page.evaluate(() => window.history.back());
  await leave(page);
  await expect(page).toHaveURL(/\/artifacts$/);
  await page.evaluate(() => window.history.forward());
  await expect(titleOf(page)).toHaveValue('History draft');
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await leave(page);
  await page.evaluate(() => window.history.back());
  await expect(titleOf(page)).toHaveValue('History draft');
  await page.evaluate(() => window.history.forward());
  await expect(confirm(page)).toBeVisible();
  await stay(page);
  await expect(page).toHaveURL(new RegExp(`/artifacts/${documentId}$`));
  await page.evaluate(() => window.history.forward());
  await leave(page);
  await expect(page).toHaveURL(/\/artifacts$/);
  expect(fixture.writes).toEqual([]);
});

test('LOCAL unsaved pending save survives Stay and clears protection only after acknowledgement', async ({
  page,
  baseURL,
}) => {
  const fixture = await openDocument(page, baseURL!);
  let finish!: () => void;
  fixture.saveGate = new Promise<void>((resolve) => {
    finish = resolve;
  });
  await titleOf(page).fill('Acknowledged title');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect.poll(() => fixture.writes.length).toBe(1);
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await expect(confirm(page)).toContainText('Your save has not been confirmed');
  await stay(page);
  await expect(titleOf(page)).toHaveValue('Acknowledged title');
  finish();
  await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await expect(page).toHaveURL(/\/artifacts$/);
  expect(fixture.writes).toHaveLength(1);
  expect(fixture.writes[0]?.key).toBeTruthy();
});

test('LOCAL unsaved drafts stay isolated between documents and a clean document leaves without confirmation', async ({
  page,
  baseURL,
}) => {
  const fixture = await openDocument(page, baseURL!);
  await titleOf(page).fill('First document draft');
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await leave(page);
  fixture.document = { ...fixture.document, id: `doc_${'b'.repeat(32)}`, title: 'Second document' };
  await page.getByRole('button', { name: 'Yours', exact: true }).click();
  await page.getByRole('link', { name: /Second document/ }).click();
  await expect(titleOf(page)).toHaveValue('Second document');
  await titleOf(page).fill('Second document draft');
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await stay(page);
  await expect(titleOf(page)).toHaveValue('Second document draft');
  await titleOf(page).fill('Second document');
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await expect(page).toHaveURL(/\/artifacts$/);
  fixture.document = { ...fixture.document, id: documentId, title: 'Product brief' };
  await page.getByRole('button', { name: 'Yours', exact: true }).click();
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(titleOf(page)).toHaveValue('First document draft');
  expect(fixture.writes).toEqual([]);
});

test('LOCAL unsaved document survives Usage and same-owner session renewal without prompting', async ({
  page,
  baseURL,
}) => {
  const fixture = await openDocument(page, baseURL!);
  const metrics = new LocalUsageMetrics();
  await metrics.route(page);
  await titleOf(page).fill('Usage draft');
  await editorOf(page).press('ControlOrMeta+a');
  await page.keyboard.insertText('Draft body');
  await expect(editorOf(page)).toHaveText('Draft body');
  await expect(page.locator('.document-workspace__save-status')).toHaveText('Unsaved changes');
  const editor = await editorOf(page).elementHandle();
  assert.ok(editor);
  let allowRecheck!: () => void;
  const recheck = new Promise<void>((resolve) => {
    allowRecheck = resolve;
  });
  await page.route('**/auth/session', async (route) => {
    await recheck;
    await route.fallback();
  });
  await emulateHidden(page, true);
  const renewal = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/auth/session',
  );
  try {
    await emulateHidden(page, false);
    await expect(editorOf(page)).toHaveCount(0);
    expect(await editor.evaluate((node) => node.isConnected)).toBe(true);
  } finally {
    allowRecheck();
  }
  await renewal;
  await expect(titleOf(page)).toHaveValue('Usage draft');
  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage).toBeVisible();
  expect(await page.evaluate(() => window.history.state.__tempLocation.href)).toBe(
    `/artifacts/${documentId}`,
  );
  await expect(confirm(page)).toHaveCount(0);
  await usage.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(titleOf(page)).toHaveValue('Usage draft');
  await expect(editorOf(page)).toHaveText('Draft body');
  expect(await editorOf(page).evaluate((node, original) => node === original, editor)).toBe(true);
  await page.getByRole('button', { name: 'Back to artifacts' }).click();
  await stay(page);
  expect(fixture.writes).toEqual([]);
});

test('LOCAL a session renewal discards the old editor after document access is refused', async ({
  page,
  baseURL,
}) => {
  const fixture = await openDocument(page, baseURL!);
  const editor = await editorOf(page).elementHandle();
  assert.ok(editor);
  await emulateHidden(page, true);
  fixture.exists = false;
  await emulateHidden(page, false);
  await expect(page.getByRole('heading', { name: 'Document unavailable' })).toBeVisible();
  await expect(editorOf(page)).toHaveCount(0);
  expect(await editor.evaluate((node) => node.isConnected)).toBe(false);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL unsaved Back restores an older entry without the app history marker at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const fixture = new LocalDocuments();
      fixture.markdown = '# Saved body';
      await fixture.route(page, baseURL!);
      await page.goto('/artifacts');
      await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
      await page.evaluate(() =>
        window.history.replaceState({ legacy: 'preserved' }, '', '/artifacts'),
      );
      await page.getByRole('link', { name: /Product brief/ }).click();
      await titleOf(page).fill('Legacy history draft');
      await page.evaluate(() => window.history.back());
      await expect(confirm(page)).toBeVisible();
      await expect(page).toHaveURL(new RegExp(`/artifacts/${documentId}$`));
      await stay(page);
      await expect(titleOf(page)).toHaveValue('Legacy history draft');
      await page.evaluate(() => window.history.back());
      await leave(page);
      await expect(page).toHaveURL(/\/artifacts$/);
      expect(await page.evaluate(() => window.history.state.legacy)).toBe('preserved');
      expect(fixture.writes).toEqual([]);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    });
  }
}
