import { expect, type Locator, type Page } from '@playwright/test';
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

test('LOCAL account Usage restores the retained Artifact title', async ({ page, baseURL }) => {
  const fixture = new LocalDocuments();
  fixture.markdown = Array.from(
    { length: 40 },
    (_, index) => `Synthetic document paragraph ${index + 1}.`,
  ).join('\n\n');
  await fixture.route(page, baseURL!);
  await new LocalUsageMetrics().route(page);
  await page.goto('/artifacts');
  await page.getByRole('link', { name: /Product brief/ }).click();
  const title = 'Product brief · CMA';
  const content = page.getByRole('textbox', { name: 'Document content', exact: true });
  const canvas = page.getByTestId('document-canvas');
  await expect(page).toHaveTitle(title);
  await page.getByRole('button', { name: 'Preview', exact: true }).click();
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  for (const editable of [false, true]) {
    if (editable) {
      await page.goBack();
      await expect(page).toHaveTitle('Artifacts · CMA');
      await page.goForward();
      await expect(page).toHaveTitle(title);
      const edit = page.getByRole('button', { name: 'Edit', exact: true });
      if (await edit.isVisible()) await edit.click();
      await content.press('ControlOrMeta+End');
      await page.keyboard.insertText(' Unsaved edit.');
      await expect(content).toContainText('Unsaved edit.');
    }
    // The canvas mounts before the lazy editor makes it scrollable.
    await expect(content).toContainText('Synthetic document paragraph 40.');
    const scrollOffset = await canvas.evaluate((element) => {
      element.scrollTop = 360;
      return element.scrollTop;
    });
    expect(scrollOffset).toBeGreaterThan(0);
    const account = page.getByRole('button', { name: /Account menu for/ });
    const openedNavigation = !(await account.isVisible());
    if (openedNavigation)
      await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
    await account.click();
    await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
    await expect(page).toHaveTitle('Your usage · CMA');
    if (editable) await page.keyboard.press('Escape');
    else await usage.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(usage).not.toBeVisible();
    await expect(page).toHaveTitle(title);
    await expect(account).toBeFocused();
    if (openedNavigation) await page.keyboard.press('Escape');
    await expect(page).toHaveURL(new RegExp(`/artifacts/${documentId}$`));
    await expect(content).toContainText('Synthetic document paragraph 1.');
    if (editable) await expect(content).toContainText('Unsaved edit.');
    await expect(content).toHaveAttribute('contenteditable', String(editable));
    await expect.poll(() => canvas.evaluate((element) => element.scrollTop)).toBe(scrollOffset);
  }
  // Reflow a 390px viewport at 200% zoom.
  await page.setViewportSize({ width: 195, height: 422 });
  await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
  await page.getByRole('button', { name: /Account menu for/ }).press('Enter');
  const menu = page.getByRole('menu', { name: 'Account' });
  await expect(
    menu.getByRole('menuitemradio', { checked: true }).locator('> svg:last-child'),
  ).toHaveCount(2);
  for (const choice of await menu.getByRole('menuitemradio').all()) {
    const label = choice.locator('[slot="label"]').locator('..');
    expect(await label.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
    .toBeLessThanOrEqual(195);
  expect(fixture.writes).toEqual([]);
});

async function expectKeyboardFocus(control: Locator) {
  await expect(control.and(control.page().locator(':focus-visible'))).toBeFocused();
  await expect(control).toBeInViewport();
}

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
  await page.goto('/operations?tab=settings&section=service-configuration');
  const settings = page.getByRole('region', { name: 'Platform settings' });
  const heading = settings.getByRole('heading', {
    name: 'Service Configuration and Spend',
    exact: true,
  });
  const loading = settings.getByRole('status', { name: 'Loading settings' });
  const retry = settings.getByRole('button', { name: 'Retry settings' });
  const overview = settings
    .getByRole('navigation', { name: 'Settings overview' })
    .getByRole('button', { name: 'Settings overview', exact: true });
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
    await expectKeyboardFocus(attempt === 2 ? retry : overview);
  }
  await page.keyboard.press('Enter');
  const saved = page.getByRole('dialog', { name: 'Settings overview', exact: true });
  await expectKeyboardFocus(saved.getByRole('button', { name: 'Close Settings overview' }));
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(saved.getByRole('link', { name: 'Spend Controls', exact: true }));
  await page.keyboard.press('Escape');
  await expectKeyboardFocus(overview);
  await expect(
    settings.getByRole('region', { name: 'Platform period', exact: true }),
  ).toBeVisible();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

async function checkDeletionFocus({ page, baseURL }: { page: Page; baseURL: string | undefined }) {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  const library = page.getByRole('region', { name: 'Artifacts', exact: true });
  const remove = library.getByRole('button', { name: 'Delete Product brief' });
  const dialog = page.getByRole('dialog', { name: 'Delete document?' });
  const heading = dialog.getByRole('heading', { name: 'Delete document?' });
  const close = dialog.getByRole('button', { name: 'Close', exact: true }).first();
  const confirm = dialog.getByRole('button', { name: 'Delete document', exact: true });
  await remove.press('Enter');
  await expect(heading).toBeFocused();
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(close);
  await page.keyboard.press('Shift+Tab');
  await expectKeyboardFocus(confirm);
  await page.keyboard.press('Escape');
  await expect(remove).toBeFocused();
  await remove.press('Enter');
  await expect(heading).toBeFocused();
  await confirm.press('Enter');
  await expect(remove).toHaveCount(0);
  const search = library.getByRole('searchbox', { name: 'Search artifacts' });
  await expectKeyboardFocus(search);
  await page.keyboard.press('Tab');
  await expectKeyboardFocus(library.getByRole('button', { name: /Blank document/ }));
}

// The UI contract inventory uses the reduced-motion test's existing title.
test('LOCAL Artifacts deletion restores the library keyboard position', checkDeletionFocus);
test(
  'LOCAL Artifacts deletion restores the library keyboard position with motion',
  checkDeletionFocus,
  ['no-preference'],
);
