import { expect, test } from '@playwright/test';
import { LocalDocuments } from './documents.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';

// This runs the production page with synthetic public API responses. A WeakRef
// records collectability without the test itself keeping the old route alive.
test('closed Usage releases removed Operations openers across repeated navigation', async ({
  page,
  browserName,
}) => {
  test.skip(browserName !== 'chromium', 'Forced collection requires Chromium CDP.');
  const documents = new LocalDocuments();
  await documents.route(page, new URL(test.info().project.use.baseURL as string).origin);
  const metrics = new LocalUsageMetrics();
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes', 'configure_platform']);
  await new LocalUsageFilterOptions().route(page);
  await page.route('**/api/v1/agents/provenance**', (route) =>
    route.fulfill({ json: { items: [] } }),
  );
  await page.goto('/operations');
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('HeapProfiler.enable');
  const retained: number[] = [];
  const counters = [];
  for (let visit = 0; visit < 5; visit++) {
    if (visit > 0)
      await page.evaluate(() => {
        history.pushState(null, '', '/operations');
        dispatchEvent(new PopStateEvent('popstate'));
      });
    await expect(page.locator('.operator .usage-metrics')).toHaveAttribute(
      'data-usage-state',
      'committed',
    );
    await page.evaluate(() => {
      const heading = document.querySelector<HTMLElement>('.operator h1')!;
      heading.focus();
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
    // Allow React's passive cleanup and the single focus-return frame to finish.
    await page.waitForTimeout(250);
    await cdp.send('HeapProfiler.collectGarbage');
    counters.push(await cdp.send('Memory.getDOMCounters'));
    retained.push(
      await page.evaluate(() => {
        const state = window as unknown as { oldOpeners: WeakRef<Element>[] };
        return state.oldOpeners.filter((ref) => ref.deref() !== undefined).length;
      }),
    );
  }
  await test.info().attach('route-collection', {
    body: JSON.stringify({ retained, counters }, null, 2),
    contentType: 'application/json',
  });
  await cdp.detach();
  expect(retained).toEqual([0, 0, 0, 0, 0]);
  expect(documents.boundary.errors).toEqual([]);
  expect(documents.boundary.unexpected).toEqual([]);
  expect(documents.boundary.writes).toEqual([]);
});

test('Usage returns focus to connected openers and preserves unapplied filter drafts', async ({
  page,
  baseURL,
}) => {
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
});
