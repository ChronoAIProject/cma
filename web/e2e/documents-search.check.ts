import { test, expect, type Page } from '@playwright/test';
import { LocalDocuments } from './documents.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

test('restores Artifact ownership and exact search text on Back', async ({ page, baseURL }) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  const yours = page.getByRole('button', { name: 'Yours', exact: true });
  const search = page.getByRole('searchbox', { name: 'Search artifacts' });
  await yours.click();
  await search.fill('  Product  ');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('Product');
  await page.getByRole('link', { name: /Product brief/ }).click();
  await expect(page).toHaveURL(/\/artifacts\/doc_/);
  await page.goBack();
  await expect(yours).toHaveAttribute('aria-pressed', 'true');
  await expect(search).toHaveValue('  Product  ');
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  await expect(page).toHaveURL(/\/artifacts$/);
});

test('announces the document title after a delayed open from Artifacts', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  let releaseSource!: () => void;
  const sourceRead = new Promise<void>((resolve) => {
    releaseSource = resolve;
  });
  await page.route('**/api/v1/documents/*/source**', async (route) => {
    await sourceRead;
    await route.fallback();
  });
  await page.goto('/artifacts');
  await page.getByRole('link', { name: /Product brief/ }).click();
  try {
    await expect(page.getByRole('heading', { name: 'Opening document' })).toBeVisible();
  } finally {
    releaseSource();
  }
  await expect(page.getByRole('textbox', { name: 'Document title' })).toHaveValue('Product brief');
  await expect(page.locator('[data-route-announcement]')).toHaveText('Product brief');
});

test('LOCAL Artifact ownership has separate selection and focus and an attached empty well', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await new LocalDocuments().route(page, baseURL!);
  await page.goto('/artifacts');
  const filters = page.getByRole('group', { name: 'Artifact ownership' });
  const all = filters.getByRole('button', { name: 'All', exact: true });
  const yours = filters.getByRole('button', { name: 'Yours', exact: true });
  await all.focus();
  await page.keyboard.press('Tab');
  await expect(yours).toBeFocused();
  await expect(yours).not.toHaveCSS('box-shadow', 'none');
  await expect(all).toHaveAttribute('aria-pressed', 'true');
  await expect(all).toHaveCSS('border-bottom-width', '2px');
  await yours.press('Enter');
  await expect(yours).toHaveAttribute('aria-pressed', 'true');
  await expect(yours).toBeFocused();

  await page.getByRole('searchbox', { name: 'Search artifacts' }).fill('missing');
  const title = page.getByText('No matching documents', { exact: true });
  await expect(title).toBeVisible();
  // The count is only spoken; the empty well says it on the page.
  const spoken = page.getByRole('status').filter({ hasText: '0 documents found' });
  expect(await spoken.boundingBox()).toMatchObject({ width: 1, height: 1 });
  const well = title.locator('..');
  await expect(well).toHaveCSS('border-radius', '14px');
  const heading = page.getByRole('heading', { name: 'Search results' });
  const headingBounds = (await heading.boundingBox())!;
  expect(
    (await well.boundingBox())!.y - headingBounds.y - headingBounds.height,
  ).toBeLessThanOrEqual(16);
});

test('restores the filtered library on Forward before opening a document', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/');
  const library = page.getByRole('link', { name: 'Artifacts', exact: true });
  await library.click();
  const yours = page.getByRole('button', { name: 'Yours', exact: true });
  const search = page.getByRole('searchbox', { name: 'Search artifacts' });
  await expect(search).toBeVisible();
  const entries = await page.evaluate(() => history.length);
  await yours.click();
  await search.fill('  Product  ');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('Product');
  expect(await page.evaluate(() => history.length)).toBe(entries);
  await page.goBack();
  await expect(search).toHaveCount(0);
  await page.goForward();
  await expect(page).toHaveURL(/\/artifacts$/);
  await expect(yours).toHaveAttribute('aria-pressed', 'true');
  await expect(search).toHaveValue('  Product  ');
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  expect(lastQuery(fixture).get('scope')).toBe('owned');

  await page.goBack();
  await library.click();
  await expect(page.getByRole('button', { name: 'All', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(search).toHaveValue('');
  safe(fixture);
});

test('keeps the filtered library behind the Usage dialog', async ({ page, baseURL }) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await new LocalUsageMetrics().route(page);
  await page.goto('/artifacts');
  const yours = page.getByRole('button', { name: 'Yours', exact: true });
  const search = page.getByRole('searchbox', { name: 'Search artifacts' });
  await yours.click();
  await search.fill('  Product  ');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('Product');
  const readsBeforeUsage = reads(fixture).length;

  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage).toBeVisible();
  await usage.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(yours).toHaveAttribute('aria-pressed', 'true');
  await expect(search).toHaveValue('  Product  ');
  expect(reads(fixture)).toHaveLength(readsBeforeUsage);
  safe(fixture);
});

const scopes = [
  {
    value: 'all',
    label: 'All',
    heading: 'Your library',
    emptyTitle: 'A place for your next idea',
    emptyDescription: 'Create a document, or save something your Agent makes.',
  },
  {
    value: 'owned',
    label: 'Yours',
    heading: 'Your library',
    emptyTitle: 'A place for your next idea',
    emptyDescription: 'Create a document, or save something your Agent makes.',
  },
  {
    value: 'shared',
    label: 'Shared with you',
    heading: 'Shared documents',
    emptyTitle: 'No documents have been shared with you yet',
    emptyDescription: 'When another owner shares a document with your account, it appears here.',
  },
] as const;
const reads = (fixture: LocalDocuments) =>
  fixture.reads.filter((read) => read.path === '/api/v1/documents');
const lastQuery = (fixture: LocalDocuments) => new URLSearchParams(reads(fixture).at(-1)?.query);
const settled = async (page: Page) => {
  await expect(page.getByTestId('document-gallery')).toHaveAttribute('aria-busy', 'false');
};
const safe = (fixture: LocalDocuments) => {
  expect(fixture.writes).toEqual([]);
  expect(fixture.boundary.writes).toEqual([]);
  expect(fixture.boundary.errors).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
};

for (const populated of [false, true]) {
  for (const scope of scopes) {
    test(`LOCAL ${scope.value} treats Unicode whitespace as no query (populated=${String(populated)})`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalDocuments();
      fixture.registryDocuments = populated
        ? [{ ...fixture.document, access: scope.value === 'shared' ? 'read' : 'owner' }]
        : [];
      await fixture.route(page, baseURL!);
      await page.goto('/artifacts');
      await settled(page);
      await page.getByRole('button', { name: scope.label, exact: true }).click();
      await settled(page);
      const search = page.getByRole('searchbox', { name: 'Search artifacts' });
      for (const value of ['', ' ', '   ', '\u3000', '\u00a0', '\t', '\r\n', ' \u3000\u00a0\t ']) {
        await search.fill(value);
        await expect(page.getByRole('heading', { level: 2 })).toHaveText(scope.heading);
        await expect(page.getByText('No matching documents')).toHaveCount(0);
        if (populated)
          await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
        else {
          await expect(page.getByText(scope.emptyTitle)).toBeVisible();
          await expect(page.getByText(scope.emptyDescription)).toBeVisible();
        }
      }
      await settled(page);
      expect(lastQuery(fixture).get('scope')).toBe(scope.value);
      expect(lastQuery(fixture).has('q')).toBe(false);
      await page.screenshot({
        path: info.outputPath(`${scope.value}-${String(populated)}.png`),
        animations: 'disabled',
      });
      safe(fixture);
    });
  }
}

for (const query of ['', 'report']) {
  test(`LOCAL equivalent whitespace retains loaded pages for ${query || 'normal listing'}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalDocuments();
    fixture.registryDocuments = ['a', 'b', 'c'].map((letter, index) => ({
      ...fixture.document,
      id: `doc_${letter.repeat(32)}`,
      title: `Report ${String(index + 1)}`,
    }));
    fixture.registryPageSize = 1;
    await page.clock.install();
    await fixture.route(page, baseURL!);
    await page.goto('/artifacts');
    await settled(page);
    const search = page.getByRole('searchbox', { name: 'Search artifacts' });
    if (query) {
      await search.fill(query);
      await expect.poll(() => lastQuery(fixture).get('q')).toBe(query);
      await settled(page);
    }
    await page.getByRole('button', { name: 'Load more' }).click();
    await expect(page.getByRole('link', { name: /Report 2/ })).toBeVisible();
    const count = reads(fixture).length;
    await search.fill(`  \u3000${query}\u00a0 `);
    await page.getByRole('button', { name: 'All', exact: true }).click();
    await page.clock.fastForward(250);
    await expect(page.getByRole('link', { name: /Report 1/ })).toBeVisible();
    await expect(page.getByRole('link', { name: /Report 2/ })).toBeVisible();
    await page.getByRole('button', { name: 'Load more' }).click();
    await expect(page.getByRole('link', { name: /Report 3/ })).toBeVisible();
    expect(reads(fixture)).toHaveLength(count + 1);
    expect(lastQuery(fixture).get('cursor')).toBe('2');
    expect(lastQuery(fixture).get('q')).toBe(query || null);

    await search.fill('  report  draft  ');
    await expect(page.getByText('No matching documents')).toBeVisible();
    expect(lastQuery(fixture).get('q')).toBe('report  draft');
    expect(lastQuery(fixture).has('cursor')).toBe(false);
    await search.fill('   ');
    await expect(page.getByRole('heading', { level: 2 })).toHaveText('Your library');
    await expect(page.getByRole('link', { name: /Report 1/ })).toBeVisible();
    expect(lastQuery(fixture).has('q')).toBe(false);
    expect(lastQuery(fixture).has('cursor')).toBe(false);
    safe(fixture);
  });
}

test('LOCAL blank-query errors remain errors and Retry recovers the current scope', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  await settled(page);
  await page.getByRole('searchbox').fill('missing');
  await expect(page.getByText('No matching documents')).toBeVisible();
  fixture.registryFailures = 1;
  await page.getByRole('searchbox').fill('   ');
  await expect(page.getByRole('alert')).toContainText(
    'Couldn’t load Artifacts. Check your connection and try again.',
  );
  await expect(page.getByText('A place for your next idea')).toHaveCount(0);
  await expect(page.getByText('No matching documents')).toHaveCount(0);
  await page.getByRole('searchbox').fill('\u3000\u00a0');
  await page.getByRole('button', { name: 'Retry' }).click();
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  await expect(page.getByRole('alert')).toHaveCount(0);
  expect(lastQuery(fixture).has('q')).toBe(false);
  safe(fixture);
});

test('LOCAL an obsolete search cannot replace a newly selected scope', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  let release!: () => void;
  fixture.registryGate = {
    query: 'old',
    wait: new Promise<void>((resolve) => {
      release = resolve;
    }),
  };
  fixture.registryDocuments = [
    { ...fixture.document, title: 'Old owned result' },
    {
      ...fixture.document,
      id: `doc_${'b'.repeat(32)}`,
      title: 'Old shared result',
      access: 'read',
    },
  ];
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  await settled(page);
  await page.getByRole('searchbox').fill('old');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('old');
  fixture.registryGate = undefined;
  await page.getByRole('button', { name: 'Shared with you' }).click();
  await expect(page.getByRole('link', { name: /Old shared result/ })).toBeVisible();
  release();
  await settled(page);
  await expect(page.getByRole('link', { name: /Old owned result/ })).toHaveCount(0);
  expect(lastQuery(fixture).get('scope')).toBe('shared');
  safe(fixture);
});

test('LOCAL actual multiline clipboard paste follows the browser search-input sanitization', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  await settled(page);
  await page.evaluate(() => {
    const source = document.createElement('textarea');
    source.id = 'local-clipboard-source';
    source.value = ' \t\n\u3000\r\n\u00a0 ';
    document.body.append(source);
    source.select();
  });
  await page.keyboard.press('ControlOrMeta+C');
  const search = page.getByRole('searchbox', { name: 'Search artifacts' });
  await search.focus();
  await page.keyboard.press('ControlOrMeta+V');
  await expect.poll(() => search.inputValue()).not.toBe('');
  expect((await search.inputValue()).trim()).toBe('');
  await expect(page.getByRole('heading', { level: 2 })).toHaveText('Your library');
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  expect(lastQuery(fixture).has('q')).toBe(false);
  await page.locator('#local-clipboard-source').evaluate((node) => node.remove());
  safe(fixture);
});

test('LOCAL announces settled search counts in the polite live region while keeping focus in Search artifacts', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.registryDocuments = [
    { ...fixture.document, id: `doc_${'a'.repeat(32)}`, title: 'Product brief' },
    { ...fixture.document, id: `doc_${'b'.repeat(32)}`, title: 'Release checklist' },
    { ...fixture.document, id: `doc_${'c'.repeat(32)}`, title: 'Release notes' },
  ];
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts');
  await settled(page);

  const artifacts = page.getByRole('region', { name: 'Artifacts' });
  const liveStatus = artifacts.locator('[role="status"][aria-live="polite"][aria-atomic="true"]');
  const search = page.getByRole('searchbox', { name: 'Search artifacts' });

  await expect(liveStatus).toHaveCount(1);
  await expect(liveStatus).toHaveAttribute('aria-atomic', 'true');
  await expect(liveStatus).toHaveText('');
  const liveStatusNode = await liveStatus.elementHandle();
  expect(liveStatusNode).not.toBeNull();

  // 1. Unmatched search populates visible empty copy and the polite live region without moving focus.
  await search.focus();
  await search.fill('zz-cma-no-match-20261130');
  await settled(page);
  await expect(search).toBeFocused();
  await expect(page.getByText('No matching documents')).toBeVisible();
  await expect(page.getByText('Try a different title or search term.')).toBeVisible();
  await expect(liveStatus).toHaveText('0 documents found');
  expect(await liveStatus.evaluate((node, initial) => node === initial, liveStatusNode)).toBe(true);

  // 2. Updating to a 1-match query clears the previous status while in-flight, then announces 1 match.
  let releaseSingle!: () => void;
  fixture.registryGate = {
    query: 'Product brief',
    wait: new Promise<void>((resolve) => {
      releaseSingle = resolve;
    }),
  };
  await search.fill('Product brief');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('Product brief');
  await expect(liveStatus).toHaveText('');
  await expect(search).toBeFocused();
  fixture.registryGate = undefined;
  releaseSingle();
  await settled(page);
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  await expect(liveStatus).toHaveText('1 document found');
  await expect(search).toBeFocused();

  // 3. Updating to multiple matches clears stale single-match text while in-flight, then announces 2.
  let releaseMulti!: () => void;
  fixture.registryGate = {
    query: 'Release',
    wait: new Promise<void>((resolve) => {
      releaseMulti = resolve;
    }),
  };
  await search.fill('Release');
  await expect.poll(() => lastQuery(fixture).get('q')).toBe('Release');
  await expect(liveStatus).toHaveText('');
  await expect(search).toBeFocused();
  fixture.registryGate = undefined;
  releaseMulti();
  await settled(page);
  await expect(page.getByRole('link', { name: /Release checklist/ })).toBeVisible();
  await expect(page.getByRole('link', { name: /Release notes/ })).toBeVisible();
  await expect(liveStatus).toHaveText('2 documents found');
  await expect(search).toBeFocused();

  // 4. Clearing the search restores the normal list without any stale status announcement.
  await search.fill('');
  await settled(page);
  await expect(page.getByRole('heading', { level: 2 })).toHaveText('Your library');
  await expect(page.getByText('No matching documents')).toHaveCount(0);
  await expect(page.getByRole('link', { name: /Product brief/ })).toBeVisible();
  await expect(liveStatus).toHaveText('');
  await expect(search).toBeFocused();

  // 5. Re-entering the same unmatched term reliably re-populates the live region.
  await search.fill('zz-cma-no-match-20261130');
  await settled(page);
  await expect(search).toBeFocused();
  await expect(page.getByText('No matching documents')).toBeVisible();
  await expect(liveStatus).toHaveText('0 documents found');
  expect(await liveStatus.evaluate((node, initial) => node === initial, liveStatusNode)).toBe(true);
  safe(fixture);
});
