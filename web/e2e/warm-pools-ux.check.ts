import { test, expect, type Page } from '@playwright/test';
import type { WarmPoolList, WarmPoolView } from '@cma/client';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';

const currentImage = `registry.example/cma-runtime@sha256:${'a'.repeat(64)}`;
const previousImage = `registry.example/cma-runtime@sha256:${'b'.repeat(64)}`;
const observedAtMs = Date.UTC(2026, 8, 6, 1, 15, 0);
const retryAfterMs = Date.UTC(2026, 8, 6, 1, 20, 0);

const currentDefaultPool: WarmPoolView = {
  id: 'wp_current_default',
  revision: 3,
  image: currentImage,
  config_sha256: 'a'.repeat(64),
  cpu_millis: 1000,
  memory_mib: 4096,
  target_replicas: 3,
  provider_target_replicas: 3,
  ready_replicas: 2,
  observed: true,
  status: 'pending',
  resource_name: 'cma-wp-current-default',
  error: null,
  current_runtime: true,
};

const currentUnavailablePool: WarmPoolView = {
  id: 'wp_current_unavail',
  revision: 2,
  image: currentImage,
  config_sha256: 'c'.repeat(64),
  cpu_millis: 2000,
  memory_mib: 8192,
  target_replicas: 2,
  ready_replicas: null,
  observed: false,
  status: 'unavailable',
  resource_name: 'cma-wp-current-unavail',
  error: null,
  current_runtime: true,
};

const previousBarrierPool: WarmPoolView = {
  id: 'wp_prev_barrier',
  revision: 4,
  image: previousImage,
  config_sha256: 'd'.repeat(64),
  cpu_millis: 1000,
  memory_mib: 2048,
  target_replicas: 0,
  ready_replicas: null,
  observed: false,
  status: 'unavailable',
  retirement_status: 'pending',
  resource_name: 'cma-wp-prev-barrier',
  error: 'Provider barrier prevented template removal.',
  reconciliation_failure: {
    phase: 'retirement',
    reason: 'provider_barrier',
    observed_at_ms: observedAtMs,
    retry_after_ms: retryAfterMs,
  },
  current_runtime: false,
};

const previousPendingPool: WarmPoolView = {
  id: 'wp_prev_pending',
  revision: 5,
  image: previousImage,
  config_sha256: 'e'.repeat(64),
  cpu_millis: 2000,
  memory_mib: 4096,
  target_replicas: 0,
  provider_target_replicas: 0,
  ready_replicas: 0,
  observed: true,
  status: 'pending',
  retirement_status: 'pending',
  resource_name: 'cma-wp-prev-pending',
  error: null,
  current_runtime: false,
};

const previousDrainedPool: WarmPoolView = {
  id: 'wp_prev_drained',
  revision: 6,
  image: previousImage,
  config_sha256: 'f'.repeat(64),
  cpu_millis: 500,
  memory_mib: 1024,
  target_replicas: 0,
  provider_target_replicas: 0,
  ready_replicas: 0,
  observed: true,
  status: 'disabled',
  retirement_status: 'drained',
  resource_name: 'cma-wp-prev-drained',
  error: null,
  current_runtime: false,
};

function warmPoolPayload(items: readonly WarmPoolView[]): WarmPoolList {
  return {
    items: [...items],
    default_image: currentImage,
    default_cpu_millis: 1000,
    default_memory_mib: 4096,
    default_config_sha256: 'a'.repeat(64),
    default_claim_pool_id: currentDefaultPool.id,
    default_capacity_pool_id: currentDefaultPool.id,
    runtime_versions: [
      { image: currentImage, version: '1.4.0' },
      { image: previousImage, version: '1.3.9' },
    ],
    available: true,
  };
}

async function openWarmPools(
  page: Page,
  baseURL: string,
  items: readonly WarmPoolView[],
  viewport: { readonly width: number; readonly height: number },
  theme: 'light' | 'dark' = 'light',
) {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [metricRow];
  await boundary.route(page, baseURL);
  await metrics.route(page);
  await metrics.session(page, [
    'use_own_sandboxes',
    'read_all_sandboxes',
    'control_any_sandbox',
    'configure_platform',
  ]);
  await page.route('**/api/v1/admin/warm-pools', (route) =>
    route.fulfill({ json: warmPoolPayload(items) }),
  );
  await page.setViewportSize(viewport);
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript(
    (appearance) => localStorage.setItem('cma:appearance', appearance),
    theme,
  );
  await page.goto('/operations?tab=warm_pools');
  await expect(page.getByRole('table', { name: 'Current runtime pools' })).toBeVisible();
  return boundary;
}

for (const [width, height, theme] of [
  [1280, 800, 'light'],
  [1440, 900, 'dark'],
] as const) {
  test(`LOCAL Warm pools desktop layout and history separation ${width}x${height} ${theme}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = await openWarmPools(
      page,
      baseURL!,
      [
        currentDefaultPool,
        currentUnavailablePool,
        previousBarrierPool,
        previousPendingPool,
        previousDrainedPool,
      ],
      { width, height },
      theme,
    );

    const sidebar = page.locator('.sidebar');
    await expect(sidebar).toBeVisible();
    expect(await sidebar.evaluate((el) => !el.classList.contains('sidebar--collapsed'))).toBe(true);

    const activeRegion = page.getByRole('region', { name: 'Current runtime pools' });
    const overflow = await activeRegion.evaluate((el) => ({
      scrollWidth: el.scrollWidth,
      clientWidth: el.clientWidth,
    }));
    expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.clientWidth);

    const regionBox = (await activeRegion.boundingBox())!;
    const disableButtons = activeRegion.getByRole('button', { name: 'Disable pool' });
    await expect(disableButtons).toHaveCount(2);
    for (let index = 0; index < 2; index += 1) {
      const button = disableButtons.nth(index);
      await expect(button).toBeVisible();
      const box = (await button.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(regionBox.x);
      expect(box.x + box.width).toBeLessThanOrEqual(regionBox.x + regionBox.width + 0.5);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
    }

    await expect(
      page.getByText(/Previous runtime pools still have spare capacity or need attention/),
    ).toBeVisible();

    const previousTable = page.getByRole('table', { name: 'Standard runtime previous pools' });
    await expect(previousTable).toBeVisible();
    await expect(previousTable.getByRole('button', { name: 'Disable pool' })).toHaveCount(0);

    const barrierRow = previousTable.getByRole('row', {
      name: 'Warm pool 1000 millicores / 2048 MiB',
    });
    await expect(barrierRow).toBeVisible();
    await expect(barrierRow).toContainText('Retiring');

    const barrierNote = barrierRow.locator('+ tr');
    await expect(barrierNote).toContainText('Pool diagnostics');
    await expect(barrierNote).toContainText('cma-wp-prev-barrier');
    await expect(barrierNote).toContainText('retirement');
    await expect(barrierNote).toContainText('provider_barrier');
    await expect(barrierNote).toContainText('Next retry');
    const times = barrierNote.locator('time');
    await expect(times).toHaveCount(2);
    await expect(times.nth(0)).toHaveAttribute('datetime', new Date(observedAtMs).toISOString());
    await expect(times.nth(1)).toHaveAttribute('datetime', new Date(retryAfterMs).toISOString());

    const pendingRow = previousTable.getByRole('row', {
      name: 'Warm pool 2000 millicores / 4096 MiB',
    });
    await expect(pendingRow).toBeVisible();
    await expect(pendingRow).toContainText('Retiring');

    const retainedSummary = page.getByText('Retained previous templates (1)', { exact: true });
    await expect(retainedSummary).toBeVisible();
    const retainedTable = page.getByRole('table', {
      name: 'Standard runtime retained previous templates',
    });
    await expect(retainedTable).toBeHidden();

    await retainedSummary.click();
    await expect(retainedTable).toBeVisible();
    await expect(
      page.getByText(/Spare capacity is at 0\. These templates remain retained/),
    ).toBeVisible();
    const drainedRow = retainedTable.getByRole('row', {
      name: 'Warm pool 500 millicores / 1024 MiB',
    });
    await expect(drainedRow.getByRole('button', { name: 'Disable pool' })).toHaveCount(0);
    await expect(drainedRow).toContainText('Drained');

    expect(boundary.errors).toEqual([]);
  });
}

test('LOCAL Warm pools suppresses warning banner when only drained 0/0/0/0 history exists', async ({
  page,
  baseURL,
}) => {
  const boundary = await openWarmPools(
    page,
    baseURL!,
    [currentDefaultPool, previousDrainedPool],
    { width: 1440, height: 900 },
    'light',
  );

  await expect(
    page.getByText(/Previous runtime pools still have spare capacity or need attention/),
  ).toHaveCount(0);
  await expect(page.getByText(/Previous runtime pools \(/)).toHaveCount(0);

  const retainedSummary = page.getByText('Retained previous templates (1)', { exact: true });
  await expect(retainedSummary).toBeVisible();
  const retainedTable = page.getByRole('table', {
    name: 'Standard runtime retained previous templates',
  });
  await expect(retainedTable).toBeHidden();

  await retainedSummary.click();
  await expect(retainedTable).toBeVisible();
  expect(boundary.errors).toEqual([]);
});

test('LOCAL Warm pools keeps narrow mobile viewports scrollable without page overflow', async ({
  page,
  baseURL,
}) => {
  const boundary = await openWarmPools(
    page,
    baseURL!,
    [currentDefaultPool, previousBarrierPool, previousDrainedPool],
    { width: 390, height: 844 },
    'light',
  );

  const pageOverflow = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
  expect(pageOverflow.scrollWidth).toBeLessThanOrEqual(pageOverflow.innerWidth);
  expect(boundary.errors).toEqual([]);
});
