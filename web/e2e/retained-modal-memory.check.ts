import { expect, test } from '@playwright/test';
import type {
  PlaywrightTestArgs,
  PlaywrightTestOptions,
  PlaywrightWorkerOptions,
} from '@playwright/test';
import { LocalDocuments } from './documents.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';

test.use({ headless: true });

async function checkUsageCollection({
  page,
  browserName,
  baseURL,
}: Pick<
  PlaywrightTestArgs & PlaywrightTestOptions & PlaywrightWorkerOptions,
  'page' | 'browserName' | 'baseURL'
>) {
  test.skip(browserName !== 'chromium', 'Forced collection requires Chromium CDP.');
  const documents = new LocalDocuments();
  await documents.route(page, baseURL!);
  const metrics = new LocalUsageMetrics();
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes', 'configure_platform']);
  await new LocalUsageFilterOptions().route(page);
  await page.route('**/api/v1/agents/provenance**', (route) =>
    route.fulfill({ json: { items: [] } }),
  );
  await page.goto('/operations');
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  const retained: { firstCollection: number[]; settled: number[] }[] = [];
  const counters = [];
  const operationsReport = page.locator('.operator .usage-metrics');
  const waitForBrowserTask = () =>
    page.evaluate(() => new Promise<void>((resolve) => setTimeout(resolve, 0)));
  const collectOpeners = async () => {
    await waitForBrowserTask();
    await cdp.send('HeapProfiler.collectGarbage');
    return page.evaluate(() => {
      const state = window as unknown as { oldOpeners: WeakRef<Element>[] };
      return state.oldOpeners.flatMap((ref, index) => (ref.deref() ? [index] : []));
    });
  };
  const collectionExpect = expect.configure({ soft: true });
  await expect(operationsReport).toHaveAttribute('data-usage-state', 'committed');
  for (let visit = 0; visit < 10; visit++) {
    await page.evaluate(() => {
      const heading = document.querySelector<HTMLElement>('.operator h1')!;
      heading.focus();
      if (document.activeElement !== heading) throw new Error('Expected Operations opener focus');
      const state = window as unknown as { oldOpeners?: WeakRef<Element>[] };
      (state.oldOpeners ??= []).push(new WeakRef(heading));
      history.pushState({ usageBackground: '/operations' }, '', '/usage');
      dispatchEvent(new PopStateEvent('popstate', { state: { usageBackground: '/operations' } }));
    });
    await expect(page.getByRole('dialog', { name: 'Your usage' })).toBeVisible();
    await page.evaluate(() => {
      history.pushState(null, '', '/agents');
      dispatchEvent(new PopStateEvent('popstate'));
    });
    await expect(page.getByRole('heading', { name: 'Agents', exact: true }).first()).toBeVisible();
    await expect(page.getByRole('dialog')).toBeHidden();
    // Let the close commit and its focus-return frame settle before sampling.
    await page.evaluate(
      () =>
        new Promise<void>((resolve) => {
          requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
        }),
    );
    const firstCollection = await collectOpeners();
    // Commit a fresh background route before judging the disposed opener.
    await page.evaluate(() => {
      history.pushState(null, '', '/operations');
      dispatchEvent(new PopStateEvent('popstate'));
    });
    await expect(operationsReport).toHaveAttribute('data-usage-state', 'committed');
    let settled: number[] = [];
    await collectionExpect
      .poll(
        async () => {
          settled = await collectOpeners();
          return settled.filter((index) => index !== 0);
        },
        { message: `Removed Usage openers after ${visit + 1} visits`, timeout: 1_500 },
      )
      .toEqual([]);
    counters.push(await cdp.send('Memory.getDOMCounters'));
    retained.push({ firstCollection, settled });
  }
  await test.info().attach('route-collection', {
    body: JSON.stringify({ retained, counters }, null, 2),
    contentType: 'application/json',
  });
  console.info('Usage opener collection', JSON.stringify(retained));
  await cdp.detach();
  // The retained overlay's FocusScope can still hold its first opener.
  for (const { settled } of retained) expect([[], [0]]).toContainEqual(settled);
  expect(documents.boundary.errors).toEqual([]);
  expect(documents.boundary.unexpected).toEqual([]);
  expect(documents.boundary.writes).toEqual([]);
}

const retentionTitle = 'closed Usage retains at most its first removed Operations opener';
test(retentionTitle, checkUsageCollection);
for (let repeat = 2; repeat <= 5; repeat++) {
  test(`${retentionTitle} (repeat ${repeat})`, checkUsageCollection);
}

test('Usage returns focus to connected openers and preserves unapplied filter drafts', async ({
  page,
  baseURL,
  browserName,
}) => {
  const cdp = browserName === 'chromium' ? await page.context().newCDPSession(page) : undefined;
  await cdp?.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  const documents = new LocalDocuments();
  await documents.route(page, baseURL!);
  const metrics = new LocalUsageMetrics();
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes', 'configure_platform']);
  await new LocalUsageFilterOptions().route(page);
  await page.goto('/operations');
  const opener = page.locator('.operator h1');
  await expect(page.locator('.operator .usage-metrics')).toHaveAttribute(
    'data-usage-state',
    'committed',
  );
  const openUsage = () =>
    page.evaluate(() => {
      document.querySelector<HTMLElement>('.operator h1')!.focus();
      history.pushState({ usageBackground: '/operations' }, '', '/usage');
      dispatchEvent(new PopStateEvent('popstate', { state: { usageBackground: '/operations' } }));
    });
  await openUsage();
  const dialog = page.getByRole('dialog', { name: 'Your usage' });
  const form = dialog.getByRole('form', { name: 'Usage filters' });
  await form.getByRole('button', { name: 'Usage time range' }).click();
  await page.getByRole('option', { name: 'Custom (up to 30 days)', exact: true }).click();
  const from = form.getByLabel('Usage range from');
  await from.fill('2020-03-02T00:00');
  await from.evaluate((element) => element.setAttribute('data-draft-identity', 'preserved'));
  const requests = metrics.creates.length;
  for (const close of ['escape', 'button'] as const) {
    if (close === 'escape') await page.keyboard.press('Escape');
    else await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(opener).toBeFocused();
    await openUsage();
    await expect(from).toHaveValue('2020-03-02T00:00');
    await expect(from).toHaveAttribute('data-draft-identity', 'preserved');
    expect(metrics.creates).toHaveLength(requests);
  }
  expect(documents.boundary.errors).toEqual([]);
  expect(documents.boundary.unexpected).toEqual([]);
  expect(documents.boundary.writes).toEqual([]);
  await cdp?.detach();
});
