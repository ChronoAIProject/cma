import { test, expect, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { LocalDocuments, documentId } from './documents.fixture';
import {
  deleteSpareDocument,
  documentCapacityAppearance,
  routeDocumentCapacity,
} from './documents-capacity.fixture';

async function start(page: Page) {
  await page.goto('/artifacts');
  await page.getByRole('button', { name: 'New document', exact: true }).click();
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('Original private title');
  await page.getByRole('button', { name: 'Create document', exact: true }).click();
}
type Attempt = { key: string | undefined; body: unknown };

test('LOCAL document quota reflects recovery after deleting an owned document', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  let deleted = false;
  let released = false;
  let refusalKey: string | undefined;
  await page.route('**/api/v1/documents/quota**', async (route) => {
    const id = new URL(route.request().url()).searchParams.get('deleted_document_id');
    await route.fulfill({
      json: {
        state: 'ready',
        max_document_bytes: 1048576,
        deletion_available: true,
        document_count: { used: released ? 0 : 1, limit: 1 },
        retained_bytes: { used: released ? 0 : 100, limit: 500 },
        retained_objects: { used: released ? 0 : 1, limit: 10 },
        reclaim_state:
          id === documentId && deleted ? (released ? 'released' : 'pending') : undefined,
      },
    });
  });
  await page.route(`**/api/v1/documents/${documentId}`, async (route) => {
    const request = route.request();
    if (request.method() !== 'DELETE') return route.fallback();
    expect(request.postDataJSON()).toEqual({ expected_revision: fixture.document.revision });
    expect(request.headers()['idempotency-key']).toBeTruthy();
    deleted = true;
    fixture.exists = false;
    await route.fulfill({
      json: { id: documentId, revision: 4, deleted_at: fixture.document.created_at },
    });
  });
  await page.route('**/api/v1/documents', async (route) => {
    const request = route.request();
    if (request.method() !== 'POST') return route.fallback();
    if (!released) {
      refusalKey = request.headers()['idempotency-key'];
      await route.fulfill({
        status: 429,
        json: { code: 'document_capacity', limit_reasons: ['document_count'] },
      });
      return;
    }
    expect(request.headers()['idempotency-key']).toBe(refusalKey);
    await route.fallback();
  });
  await start(page);
  const creation = page.getByRole('dialog', { name: 'New document' });
  await expect(creation.getByText('Limits reached: document count.')).toBeVisible();
  await creation.getByRole('button', { name: 'Cancel' }).click();
  await page.getByRole('button', { name: `Delete ${fixture.document.title}` }).click();
  await page
    .getByRole('dialog', { name: 'Delete document?' })
    .getByRole('button', { name: 'Delete document', exact: true })
    .click();
  await expect(
    page.getByText('Document deleted. Quota release has yet to be confirmed.'),
  ).toBeVisible();
  await expect(page.getByText(/Document slots: 1 of 1/)).toBeVisible();
  released = true;
  await page.getByRole('button', { name: 'Refresh document usage' }).click();
  await expect(page.getByText('Quota for the deleted document was released.')).toBeVisible();
  await expect(page.getByText(/Document slots: 0 of 1/)).toBeVisible();
  await page.getByRole('button', { name: 'Resume creation' }).click();
  await expect(creation.getByRole('textbox', { name: 'Title' })).toHaveValue(
    'Original private title',
  );
  await creation.getByRole('button', { name: 'Retry creation' }).click();
  await expect(page).toHaveURL(`/artifacts/${documentId}`);
  expect(fixture.boundary.unexpected).toEqual([]);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL document count refusal keeps the creation draft at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await documentCapacityAppearance(page, width, theme);
      const { attempts, fixture, holdRefusal } = await routeDocumentCapacity(page, baseURL!, {
        count: 2,
      });
      await start(page);
      await expect(page).toHaveURL(`/artifacts/${documentId}`);
      expect(attempts[0]?.projected).toBe(2);
      await page.getByRole('button', { name: 'Back to artifacts' }).click();
      await page.getByRole('button', { name: 'New document', exact: true }).click();
      const dialog = page.getByRole('dialog', { name: 'New document' });
      const title = dialog.getByRole('textbox', { name: 'Title', exact: true });
      await title.fill('Draft at capacity');
      const release = holdRefusal();
      await dialog.getByRole('button', { name: 'Create document', exact: true }).focus();
      await page.keyboard.press('Enter');
      const creating = dialog.getByRole('button', { name: 'Creating…', exact: true });
      await expect(creating).toBeFocused();
      await expect(creating).toBeDisabled();
      await page.keyboard.press('Enter');
      release();
      const notice = dialog
        .getByRole('alert')
        .filter({ hasText: 'document count or storage limit' });
      await expect(notice).toContainText('Download your draft title');
      await expect(dialog.getByRole('button', { name: 'Retry creation' })).toBeFocused();
      await expect(title).toHaveValue('Draft at capacity');
      await expect(title).toBeDisabled();
      expect(attempts[1]?.projected).toBe(3);
      expect(attempts).toHaveLength(2);
      expect(fixture.writes).toHaveLength(1);
      const exported = page.waitForEvent('download');
      await notice.getByRole('button', { name: 'Download draft' }).click();
      const file = await exported;
      expect(file.suggestedFilename()).toBe('document-title.txt');
      expect(await readFile((await file.path())!, 'utf8')).toBe('Draft at capacity');
      await expect
        .poll(() => notice.evaluate((node) => node.scrollWidth <= node.clientWidth))
        .toBe(true);

      await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
      await page.reload();
      await page.getByRole('button', { name: 'Resume creation' }).click();
      await expect(notice).toBeVisible();
      await expect(title).toHaveValue('Draft at capacity');
      await deleteSpareDocument(page);
      await dialog.getByRole('button', { name: 'Retry creation', exact: true }).click();
      await expect(page).toHaveURL(`/artifacts/doc_${'c'.repeat(32)}`);
      await expect(page.getByRole('textbox', { name: 'Document title' })).toHaveValue(
        'Draft at capacity',
      );
      expect(attempts[1]?.key).toBeTruthy();
      expect(attempts[2]).toEqual({ ...attempts[1], projected: 2 });
      expect(fixture.writes).toHaveLength(2);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    });
  }
}

for (const status of [503, 408, 409]) {
  test(`LOCAL creation HTTP ${status} followed by refusal cannot unlock the original request`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalDocuments();
    await fixture.route(page, baseURL!);
    const attempts: Attempt[] = [];
    await page.route('**/api/v1/documents', async (route) => {
      const request = route.request();
      if (request.method() !== 'POST') return route.fallback();
      attempts.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
      if (attempts.length <= 2)
        return route.fulfill({
          status: attempts.length === 1 ? status : 403,
          json: { detail: 'Synthetic creation refusal' },
        });
      return route.fallback();
    });
    await start(page);
    const dialog = page.getByRole('dialog', { name: 'New document' });
    const retry = dialog.getByRole('button', { name: 'Retry creation', exact: true });
    await expect(retry).toBeEnabled();
    await expect(dialog.getByRole('button', { name: 'Edit as a new request' })).toHaveCount(0);
    await dialog.getByText('Get help with this request', { exact: true }).click();
    const details = dialog.getByLabel('Request help details');
    const identity = (await details.innerText()).split('\n').slice(0, 4).join('\n');
    expect(attempts[0]!.key).toBeTruthy();
    expect(identity).toContain(`Creation request reference: ${attempts[0]!.key}`);
    await retry.click();
    await expect(dialog.getByText('The original creation is still unconfirmed.')).toBeVisible();
    await expect(dialog.getByRole('textbox', { name: 'Title', exact: true })).toBeDisabled();
    await expect(dialog.getByRole('button', { name: 'Edit as a new request' })).toHaveCount(0);
    await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(dialog).toBeHidden();
    await page.getByRole('button', { name: 'Resume creation', exact: true }).click();
    await expect(dialog.getByText('The original creation is still unconfirmed.')).toBeVisible();
    await expect(dialog.getByRole('textbox', { name: 'Title', exact: true })).toHaveValue(
      'Original private title',
    );
    await expect(dialog.getByRole('textbox', { name: 'Title', exact: true })).toBeDisabled();
    await expect(dialog.getByRole('button', { name: 'Edit as a new request' })).toHaveCount(0);
    await dialog.getByText('Get help with this request', { exact: true }).click();
    await expect(details).toContainText(identity);
    await expect(details).toContainText('Last attempt: Refused\nHTTP status: 403');
    expect(attempts).toHaveLength(2);
    expect(fixture.writes).toEqual([]);
    await retry.click();
    await expect(page).toHaveURL(`/artifacts/${documentId}`);
    expect(attempts).toEqual([attempts[0], attempts[0], attempts[0]]);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.boundary.writes).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
  });
}

for (const mobile of [false, true]) {
  test(`LOCAL creation retains its request through help, cancel, reload and delayed retry (${mobile ? 'mobile' : 'desktop'})`, async ({
    page,
    baseURL,
  }) => {
    if (mobile) await page.setViewportSize({ width: 390, height: 844 });
    const fixture = new LocalDocuments();
    await fixture.route(page, baseURL!);
    const attempts: Attempt[] = [];
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    await page.route('**/api/v1/documents', async (route) => {
      const request = route.request();
      if (request.method() !== 'POST') return route.fallback();
      attempts.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
      if (attempts.length === 1)
        return route.fulfill({
          status: 503,
          json: {
            detail: 'Document storage is unavailable. synthetic-private-owner',
            code: 'synthetic-private-code',
          },
        });
      await gate;
      await route.fallback();
    });
    await start(page);
    const dialog = page.getByRole('dialog', { name: 'New document' });
    await expect(
      dialog.getByText('Creation has not been confirmed. Retry uses the same request.'),
    ).toBeVisible();
    const title = dialog.getByRole('textbox', { name: 'Title', exact: true });
    await expect(title).toHaveValue('Original private title');
    await expect(title).toBeDisabled();
    await expect(title).toHaveAccessibleDescription('The title stays with this request.');
    await expect(page).toHaveURL(/\/artifacts$/);
    await dialog.getByText('Get help with this request', { exact: true }).click();
    const details = dialog.getByLabel('Request help details');
    await expect(details).toBeVisible();
    const help = dialog.getByRole('link', { name: 'Open artifact help (new tab)' });
    await expect(help).toHaveAttribute('href', '/docs/find-your-outputs');
    const opened = page.waitForEvent('popup');
    await help.click();
    const helpPage = await opened;
    await expect(helpPage).toHaveURL(/\/docs\/find-your-outputs$/);
    await helpPage.close();
    await expect(title).toHaveValue('Original private title');
    expect(attempts).toHaveLength(1);
    await page.screenshot({ path: test.info().outputPath('creation-help.png') });
    const safeDetails = await details.innerText();
    expect(safeDetails).toContain(`Creation request reference: ${attempts[0]!.key}`);
    expect(safeDetails).toMatch(/Build: CMA .+\nRequest started \(UTC\): \d{4}-\d{2}-\d{2}T/);
    expect(safeDetails).toContain('HTTP status: 503');
    for (const excluded of [
      'Original private title',
      'synthetic-private-owner',
      'synthetic-private-code',
      'Document storage is unavailable',
      documentId,
      'local-owner',
    ])
      expect(safeDetails).not.toContain(excluded);
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await dialog.getByRole('button', { name: 'Copy request details' }).click();
    await expect(dialog.getByText('Request details copied.')).toBeVisible();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(safeDetails);
    await page.evaluate(() => {
      navigator.clipboard.writeText = async () => {
        throw new Error('Clipboard unavailable');
      };
    });
    await dialog.getByRole('button', { name: 'Copy request details' }).click();
    await expect(
      dialog.getByText('Could not copy. Select the details above and copy them manually.'),
    ).toBeVisible();
    await expect
      .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
      .toBe(true);
    expect(await details.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
    await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(page.getByText('Creation request: Original private title')).toBeVisible();
    expect(attempts).toHaveLength(1);
    await page.reload();
    await expect(page.getByText('Creation request: Original private title')).toBeVisible();
    await page.getByRole('button', { name: 'Resume creation', exact: true }).click();
    await expect(title).toHaveValue('Original private title');
    expect(attempts).toHaveLength(1);
    await dialog.getByRole('button', { name: 'Retry creation', exact: true }).click();
    await expect(dialog.getByRole('button', { name: 'Creating…' })).toBeDisabled();
    await expect(dialog.getByRole('button', { name: 'Cancel', exact: true })).toBeDisabled();
    await page.keyboard.press('Escape');
    await expect(dialog).toBeVisible();
    await expect(page).toHaveURL(/\/artifacts$/);
    await expect.poll(() => attempts.length).toBe(2);
    expect(attempts[1]).toEqual(attempts[0]);
    release();
    await expect(page).toHaveURL(`/artifacts/${documentId}`);
    await expect(page.getByRole('textbox', { name: 'Document title', exact: true })).toHaveValue(
      'Original private title',
    );
    expect(attempts).toHaveLength(2);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.boundary.errors).toEqual([]);
  });
}

test('LOCAL malformed confirmation and a lost response keep the same creation request', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  const attempts: Attempt[] = [];
  await page.route('**/api/v1/documents', async (route) => {
    const request = route.request();
    if (request.method() !== 'POST') return route.fallback();
    attempts.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
    if (attempts.length === 1)
      return route.fulfill({ status: 201, json: { title: 'Invalid confirmation' } });
    if (attempts.length === 2) return route.abort('failed');
    return route.fallback();
  });
  await start(page);
  const retry = page.getByRole('button', { name: 'Retry creation', exact: true });
  for (let failure = 0; failure < 2; failure++) {
    await expect(
      page.getByText('Creation has not been confirmed. Retry uses the same request.'),
    ).toBeVisible();
    await expect(page).toHaveURL(/\/artifacts$/);
    await expect(page.getByRole('textbox', { name: 'Title', exact: true })).toBeDisabled();
    await retry.click();
  }
  await expect(page).toHaveURL(`/artifacts/${documentId}`);
  expect(attempts).toHaveLength(3);
  expect(attempts[1]).toEqual(attempts[0]);
  expect(attempts[2]).toEqual(attempts[0]);
  expect(fixture.boundary.errors).toEqual([]);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL named blank document saves without a placeholder heading at ${width}px ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await documentCapacityAppearance(page, width, theme);
      const fixture = new LocalDocuments();
      fixture.exists = false;
      await fixture.route(page, baseURL!);
      await start(page);
      const title = page.getByRole('textbox', { name: 'Document title' });
      const content = page.getByRole('textbox', { name: 'Document content' });
      const status = page.locator('.document-workspace__save-status');
      const preview = page.getByRole('button', { name: 'Preview', exact: true });
      const edit = page.getByRole('button', { name: 'Edit', exact: true });
      const outline = page.getByRole('navigation', { name: 'On this page' });
      await expect(title).toHaveValue('Original private title');
      await expect(content).toBeVisible();
      await expect(content).toHaveText('');
      await expect(status).toHaveText('Saved');
      expect(fixture.writes[0]?.body).toEqual({ title: 'Original private title', markdown: '\n' });
      await preview.press('Enter');
      await expect(preview).toBeFocused();
      await expect(content).toHaveAttribute('aria-readonly', 'true');
      await page.getByRole('button', { name: 'On this page' }).press('Enter');
      await expect(outline).toContainText('Add headings to navigate your document.');
      await expect(content.getByRole('heading')).toHaveCount(0);
      await edit.press('Enter');
      await expect(edit).toBeFocused();
      await expect(content).toHaveAttribute('aria-readonly', 'false');
      await title.fill('Renamed blank');
      await page.getByRole('button', { name: 'Save', exact: true }).click();
      await expect(status).toHaveText('Saved');
      await page.reload();
      await expect(title).toHaveValue('Renamed blank');
      await expect(content).toBeVisible();
      await expect(content).toHaveText('');
      await expect(content.getByRole('heading')).toHaveCount(0);
      expect(fixture.markdown).toBe('\n');
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    });
  }
}

test('LOCAL known refusal requires an explicit new request before editing its title', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  const attempts: Attempt[] = [];
  await page.route('**/api/v1/documents', async (route) => {
    const request = route.request();
    if (request.method() !== 'POST') return route.fallback();
    attempts.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
    if (attempts.length <= 2)
      return route.fulfill({ status: 400, json: { detail: 'Invalid document request' } });
    return route.fallback();
  });
  await start(page);
  await expect(
    page.getByText('This attempt was refused (HTTP 400). Retry uses the same request.'),
  ).toBeVisible();
  await expect(
    page.getByText('Creation has not been confirmed. Retry uses the same request.'),
  ).toBeHidden();
  await page.getByRole('button', { name: 'Retry creation', exact: true }).click();
  await expect(page.getByText('Creation request refused', { exact: true })).toBeVisible();
  expect(attempts[1]).toEqual(attempts[0]);
  await page.getByRole('button', { name: 'Edit as a new request' }).click();
  expect(attempts).toHaveLength(2);
  await page.getByRole('textbox', { name: 'Title', exact: true }).fill('Explicit new title');
  await page.getByRole('button', { name: 'Create document', exact: true }).click();
  await expect(page).toHaveURL(`/artifacts/${documentId}`);
  expect(attempts[2]!.key).not.toBe(attempts[0]!.key);
  expect(attempts[2]!.body).toEqual({ title: 'Explicit new title', markdown: '\n' });
  expect(fixture.boundary.errors).toEqual([]);
});
