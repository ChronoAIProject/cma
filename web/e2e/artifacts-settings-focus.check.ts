import { expect, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { documentId, LocalDocuments } from './documents.fixture';
import { ADMIN_CAPABILITIES, initialStoredSettings } from './operations-a11y-copy.fixture';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { LocalUsageMetrics } from './usage-metrics.fixture';

function readGate() {
  let release!: () => void;
  const wait = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { wait, release };
}

async function expectKeyboardFocus(control: Locator) {
  await expect(control.and(control.page().locator(':focus-visible'))).toBeFocused();
  await expect(control).toBeInViewport();
}

test('LOCAL Artifacts announces a settled empty shared library without moving keyboard focus', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  const library = page.getByRole('region', { name: 'Artifacts', exact: true });
  const shared = library.getByRole('button', { name: 'Shared with you' });
  const status = library.locator('[role="status"][aria-live="polite"][aria-atomic="true"]');
  const ownedDocument = library.getByRole('link', { name: /Product brief/ });
  await expect(ownedDocument).toBeVisible();
  await expect(status).toHaveText('');
  const initialStatus = await status.elementHandle();

  const gate = readGate();
  fixture.registryGate = { query: '', wait: gate.wait };
  const yours = library.getByRole('button', { name: 'Yours' });
  await yours.focus();
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(shared);
  await page.keyboard.press('Enter');
  await expect(library.getByRole('status', { name: 'Loading artifacts' })).toBeVisible();
  await expect(status).toHaveText('');
  await expectKeyboardFocus(shared);
  gate.release();

  await expect(library.getByText('No documents have been shared with you yet')).toBeVisible();
  await expect(status).toHaveText('No shared documents found.');
  expect(await status.evaluate((node, initial) => node === initial, initialStatus)).toBe(true);
  await expectKeyboardFocus(shared);
  await page.keyboard.press('Shift+Tab');
  await expectKeyboardFocus(yours);
  await page.keyboard.press('Enter');
  await expect(ownedDocument).toBeVisible();
  await expect(status).toHaveText('');
  expect(fixture.writes).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
});

test('LOCAL Artifacts retry keeps focus in the library for empty and matching searches', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  const library = page.getByRole('region', { name: 'Artifacts', exact: true });
  const search = library.getByRole('searchbox', { name: 'Search artifacts' });
  const result = library.getByRole('link', { name: /Product brief/ });
  const retry = library.getByRole('button', { name: 'Retry', exact: true });
  const loading = library.getByRole('status', { name: 'Loading artifacts' });
  await expect(result).toBeVisible();

  for (const query of ['Missing title', 'Product brief', 'Product']) {
    fixture.registryFailures = 1;
    await search.fill(query);
    await expect(retry).toBeVisible();
    const gate = readGate();
    fixture.registryGate = { query, wait: gate.wait };
    await retry.press('Enter');
    await expect(loading).toBeVisible();
    await expectKeyboardFocus(search);
    await expect(search).toHaveValue(query);
    const scope = library.getByRole('button', { name: 'Shared with you' });
    if (query === 'Product') {
      await page.keyboard.press('Shift+Tab');
      await expectKeyboardFocus(scope);
    }
    gate.release();
    await expect(loading).toHaveCount(0);
    fixture.registryGate = undefined;

    if (query === 'Missing title') {
      await expect(library.getByText('No matching documents')).toBeVisible();
      await expectKeyboardFocus(search);
      await page.keyboard.press('Tab');
      const blank = library.getByRole('button', { name: /Blank document/ });
      await expectKeyboardFocus(blank);
      const clear = library.getByRole('button', { name: 'Clear search' });
      await clear.press('Enter');
      await expectKeyboardFocus(search);
      await expect(search).toHaveValue('');
      await expect(result).toBeVisible();
    } else {
      await expect(result).toBeVisible();
      await expectKeyboardFocus(query === 'Product' ? scope : search);
    }
  }
  expect(fixture.writes).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
});

test('LOCAL document Comments returns focus to its opener and retains the composer draft', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.markdown = '# Product brief';
  await fixture.route(page, baseURL!);
  await page.goto(`/artifacts/${documentId}`);
  const document = page.getByRole('region', { name: 'Document', exact: true });
  const opener = document.getByRole('button', { name: 'Comments', exact: true });
  const panel = document.getByRole('region', { name: 'Document comments' });
  const close = panel.getByRole('button', { name: 'Close comments' });
  const composer = panel.getByRole('textbox', { name: 'Add a comment' });
  await opener.press('Enter');
  await expect(composer).toHaveValue('');
  await close.press('Enter');
  await expect(panel).toHaveCount(0);
  await expectKeyboardFocus(opener);
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(document.getByRole('button', { name: 'Share', exact: true }));

  await opener.press('Enter');
  for (const draft of ['First draft', 'Second draft']) {
    await composer.fill(draft);
    await (draft === 'First draft' ? close : opener).press('Enter');
    await expect(panel).toHaveCount(0);
    await expectKeyboardFocus(opener);
    await page.keyboard.press('Enter');
    await expect(composer).toHaveValue(draft);
  }
  expect(fixture.writes).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
});

test('LOCAL Platform settings retry keeps loading and recovered controls in keyboard order', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);
  const stored = initialStoredSettings();
  let readCount = 0;
  let gate = readGate();
  await page.route('**/api/v1/admin/settings', async (route) => {
    expect(route.request().method()).toBe('GET');
    const attempt = ++readCount;
    await gate.wait;
    if (attempt < 3) return route.abort('failed');
    return route.fulfill({ json: stored });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({ json: { metering_enabled: false, settings_revision: stored.revision } }),
  );
  await page.goto('/operations?tab=settings');
  const settings = page.getByRole('region', { name: 'Platform settings' });
  const heading = settings.getByRole('heading', { name: 'Platform settings', exact: true });
  const loading = settings.getByRole('status', { name: 'Loading settings' });
  const retry = settings.getByRole('button', { name: 'Retry settings' });
  await expect(loading).toBeVisible();
  gate.release();

  for (const attempt of [2, 3]) {
    await expect(retry).toBeVisible();
    gate = readGate();
    await retry.press('Enter');
    await expect(loading).toBeVisible();
    await expectKeyboardFocus(heading);
    await expect.poll(() => readCount).toBe(attempt);
    gate.release();
    await expect(loading).toHaveCount(0);
    await expectKeyboardFocus(heading);
    await page.keyboard.press('Tab');
    await expectKeyboardFocus(
      attempt === 2 ? retry : settings.getByRole('link', { name: 'Spend controls', exact: true }),
    );
  }
  await expect(
    settings.getByRole('region', { name: 'Platform period', exact: true }),
  ).toBeVisible();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

test('LOCAL Artifacts deletion restores the library keyboard position', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  const library = page.getByRole('region', { name: 'Artifacts', exact: true });
  const remove = library.getByRole('button', { name: 'Delete Product brief' });
  const dialog = page.getByRole('dialog', { name: 'Delete document?' });
  await remove.press('Enter');
  await dialog.getByRole('button', { name: 'Close', exact: true }).last().press('Enter');
  await expect(remove).toBeFocused();
  await remove.press('Enter');
  await dialog.getByRole('button', { name: 'Delete document', exact: true }).press('Enter');
  await expect(remove).toHaveCount(0);
  const search = library.getByRole('searchbox', { name: 'Search artifacts' });
  await expectKeyboardFocus(search);
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(library.getByRole('button', { name: /Blank document/ }));
});
