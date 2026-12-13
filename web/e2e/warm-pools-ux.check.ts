import { test, expect, type Page } from '@playwright/test';
import type { WarmPoolList, WarmPoolView } from '@cma/client';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';

const currentImage = `registry.example/cma-runtime@sha256:${'a'.repeat(64)}`;
const previousImage = `registry.example/cma-runtime@sha256:${'b'.repeat(64)}`;
const observedAtMs = Date.UTC(2026, 8, 6, 1, 15, 0);
const retryAfterMs = Date.UTC(2026, 8, 6, 1, 20, 0);
const queuedRetryAfterMs = Date.UTC(2026, 8, 6, 1, 21, 0);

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
  machine: true,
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
    subreason: 'finalizer_stuck',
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
    default_selectable_pool_id:
      items.find((pool) => !pool.machine && pool.current_runtime && pool.target_replicas > 0)?.id ??
      null,
    machine_selectable_pool_id:
      items.find((pool) => pool.machine && pool.target_replicas > 0)?.id ?? null,
    machine_image: items.find((pool) => pool.machine)?.image ?? null,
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

    const disableButtons = activeRegion.getByRole('button', { name: /^Disable pool/ });
    await expect(disableButtons).toHaveCount(1);
    for (const label of ['Current runtime pools', 'Shared desktop pool']) {
      const region = page.getByRole('region', { name: label, exact: true });
      const regionBox = (await region.boundingBox())!;
      const button = region.getByRole('button', { name: /^Disable pool/ });
      await expect(button).toBeVisible();
      const box = (await button.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(regionBox.x);
      expect(box.x + box.width).toBeLessThanOrEqual(regionBox.x + regionBox.width + 0.5);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
    }

    await expect(page.getByText(/Other pools have spare capacity or need attention/)).toBeVisible();

    const previousTable = page.getByRole('table', { name: 'Standard runtime previous pools' });
    await expect(previousTable).toBeVisible();
    await expect(previousTable.getByRole('button', { name: /^Disable pool/ })).toHaveCount(0);

    const barrierRow = previousTable.getByRole('row', {
      name: 'Warm pool 1000 millicores / 2048 MiB',
    });
    await expect(barrierRow).toBeVisible();
    await expect(barrierRow).toContainText('Retiring');
    await expect(barrierRow.getByRole('button', { name: /^Retry now/ })).toBeVisible();

    const barrierNote = barrierRow.locator('+ tr');
    await expect(barrierNote).toContainText('Pool diagnostics');
    await expect(barrierNote).toContainText('cma-wp-prev-barrier');
    await expect(barrierNote).toContainText('retirement');
    await expect(barrierNote).toContainText('provider_barrier');
    await expect(barrierNote).toContainText('finalizer_stuck');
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
    await expect(pendingRow.getByRole('button', { name: /^Retry now/ })).toBeVisible();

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
    await expect(drainedRow.getByRole('button', { name: /^Disable pool/ })).toHaveCount(0);
    await expect(drainedRow.getByRole('button', { name: /^Retry now/ })).toHaveCount(0);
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

  await expect(page.getByText(/Other pools have spare capacity or need attention/)).toHaveCount(0);
  await expect(page.getByText(/Pool history \(/)).toHaveCount(0);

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

test('LOCAL #4868 Warm pools Retry now and watermark drift confirmation cover known, same-value, and unknown live counts', async ({
  page,
  baseURL,
}, info) => {
  const knownDriftPool: WarmPoolView = {
    ...currentDefaultPool,
    id: 'wp_drift_known',
    revision: 4,
    target_replicas: 5,
    provider_target_replicas: 5,
    observed: false,
    status: 'unavailable',
    error: 'The provider target differs from its recorded capacity.',
    reconciliation_failure: {
      phase: 'reconciliation',
      reason: 'target_watermark_drift',
      observed_at_ms: observedAtMs,
      retry_after_ms: retryAfterMs,
    },
  };
  const unknownDriftPool: WarmPoolView = {
    ...currentUnavailablePool,
    id: 'wp_drift_unknown',
    revision: 2,
    target_replicas: 1,
    provider_target_replicas: undefined,
    observed: false,
    status: 'unavailable',
    error: 'The provider target differs from its recorded capacity.',
    reconciliation_failure: {
      phase: 'reconciliation',
      reason: 'target_watermark_drift',
      observed_at_ms: observedAtMs,
      retry_after_ms: retryAfterMs,
    },
  };

  let items: WarmPoolView[] = [knownDriftPool, unknownDriftPool, previousBarrierPool];
  const calls: { readonly kind: string; readonly id: string; readonly body: unknown }[] = [];

  const boundary = await openWarmPools(
    page,
    baseURL!,
    items,
    { width: 1280, height: 800 },
    'light',
  );
  await page.route('**/api/v1/admin/warm-pools', (route) =>
    route.fulfill({ json: warmPoolPayload(items) }),
  );
  await page.route('**/api/v1/admin/warm-pools/*/reconcile', async (route) => {
    const id = route.request().url().split('/').at(-2)!;
    const body = route.request().postDataJSON() as { expected_revision: number };
    calls.push({ kind: 'reconcile', id, body });
    const target = items.find((item) => item.id === id)!;
    const updated: WarmPoolView = {
      ...target,
      reconciliation_failure: target.reconciliation_failure
        ? { ...target.reconciliation_failure, retry_after_ms: queuedRetryAfterMs }
        : undefined,
    };
    items = items.map((item) => (item.id === id ? updated : item));
    await route.fulfill({ status: 202, json: updated });
  });
  await page.route('**/api/v1/admin/warm-pools/*', async (route) => {
    if (route.request().method() !== 'PUT') return route.fallback();
    const id = route.request().url().split('/').at(-1)!;
    const body = route.request().postDataJSON() as {
      expected_revision: number;
      target_replicas: number;
    };
    calls.push({ kind: 'resize', id, body });
    const target = items.find((item) => item.id === id)!;
    const updated: WarmPoolView = {
      ...target,
      revision: body.expected_revision + 1,
      target_replicas: body.target_replicas,
      error: null,
      reconciliation_failure: undefined,
      status: 'pending',
    };
    items = items.map((item) => (item.id === id ? updated : item));
    await route.fulfill({ status: 202, json: updated });
  });

  // 0. #4941: Verify every visible action button (Update target, Disable pool, Retry now,
  // Reconcile watermark) has a unique Label-in-Name accessible name in Chromium AXTree.
  if (info.project.name === 'chromium') {
    const cdp = await page.context().newCDPSession(page);
    try {
      const { nodes } = await cdp.send('Accessibility.getFullAXTree');
      const actionNames = nodes
        .filter((node) => !node.ignored && node.role?.value === 'button')
        .map((node) => String(node.name?.value ?? '').trim())
        .filter((name) =>
          /^(Update target|Disable pool|Retry now|Reconcile watermark)\b/.test(name),
        );
      expect(actionNames.length).toBeGreaterThanOrEqual(7);
      expect(new Set(actionNames).size).toBe(actionNames.length);
      for (const prefix of ['Update target', 'Disable pool', 'Retry now', 'Reconcile watermark']) {
        expect(actionNames.some((name) => name.startsWith(`${prefix} for `))).toBe(true);
      }
    } finally {
      await cdp.detach();
    }
  }

  // 1. Stuck previous pool Retry now invokes POST /reconcile and updates Next retry.
  const previousTable = page.getByRole('table', { name: 'Standard runtime previous pools' });
  const barrierRow = previousTable.getByRole('row', {
    name: 'Warm pool 1000 millicores / 2048 MiB',
  });
  await barrierRow.getByRole('button', { name: /^Retry now/ }).click();
  const barrierNote = barrierRow.locator('+ tr');
  await expect(barrierNote.getByText('Retry queued.')).toBeVisible();
  await expect(barrierNote.locator('time').nth(1)).toHaveAttribute(
    'datetime',
    new Date(queuedRetryAfterMs).toISOString(),
  );
  expect(calls[0]).toEqual({
    kind: 'reconcile',
    id: 'wp_prev_barrier',
    body: { expected_revision: 4 },
  });

  // 2. Known live count same-value Update target (5 === 5) routes through confirmation modal.
  const currentTable = page.getByRole('table', { name: 'Current runtime pools' });
  const knownRow = currentTable.getByRole('row', { name: 'Warm pool 1000 millicores / 4096 MiB' });
  await knownRow.getByRole('button', { name: /^Update target/ }).click();
  const modal = page.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
  await expect(modal).toBeVisible();
  await modal.getByRole('button', { name: 'Adopt live provider count (5)' }).click();
  await expect(knownRow.locator('+ tr').getByText('Target saved.')).toBeVisible();
  expect(calls[1]).toEqual({
    kind: 'resize',
    id: 'wp_drift_known',
    body: { expected_revision: 4, target_replicas: 5 },
  });

  // 3. Unknown live count: Read current target observes live count (3), then Confirm drain to zero.
  const unknownRow = page.getByRole('table', { name: 'Shared desktop pool' }).getByRole('row', {
    name: 'Warm pool 2000 millicores / 8192 MiB',
  });
  await unknownRow
    .locator('+ tr')
    .getByRole('button', { name: /^Reconcile watermark/ })
    .click();
  const unknownModal = page.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
  await expect(unknownModal.getByRole('button', { name: 'Read current target' })).toBeVisible();
  await expect(
    unknownModal.getByRole('button', { name: 'Confirm drain to zero (0)' }),
  ).toBeVisible();

  items = items.map((item) =>
    item.id === 'wp_drift_unknown' ? { ...item, provider_target_replicas: 3 } : item,
  );
  await unknownModal.getByRole('button', { name: 'Read current target' }).click();
  await expect(
    unknownModal.getByRole('radio', { name: 'Adopt live provider count (3)' }),
  ).toBeVisible();
  await unknownModal.getByRole('radio', { name: 'Drain to zero (0)' }).check();
  await unknownModal.getByRole('button', { name: 'Drain to zero (0)' }).click();
  await expect(unknownRow).toHaveCount(0);
  expect(calls[2]).toEqual({
    kind: 'resize',
    id: 'wp_drift_unknown',
    body: { expected_revision: 2, target_replicas: 0 },
  });

  // Desktop 1280x800 active region remains unclipped.
  const activeRegion = page.getByRole('region', { name: 'Current runtime pools' });
  const overflow = await activeRegion.evaluate((el) => ({
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.clientWidth);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL replaces a runtime pool with one confirmed command and shows the disable receipt in history', async ({
  page,
  baseURL,
}) => {
  const boundary = await openWarmPools(page, baseURL!, [currentDefaultPool], {
    width: 1280,
    height: 800,
  });
  const next = { ...currentDefaultPool, id: 'wp_next', cpu_millis: 2000, target_replicas: 2 };
  const old: WarmPoolView = {
    ...currentDefaultPool,
    target_replicas: 0,
    current_runtime: false,
    status: 'disabled',
    retirement_status: 'pending',
  };
  let replaced = false;
  const writes: string[] = [];
  await page.route('**/api/v1/admin/warm-pools**', async (route) => {
    const method = route.request().method();
    if (method === 'GET')
      return route.fulfill({
        json: warmPoolPayload(replaced ? [next, old] : [currentDefaultPool]),
      });
    writes.push(method);
    expect(route.request().postDataJSON()).toEqual({
      runtime: 'standard',
      cpu_millis: 2000,
      memory_mib: 4096,
      target_replicas: 2,
    });
    replaced = true;
    return route.fulfill({
      status: 202,
      json: {
        ...next,
        disabled_pool: {
          id: old.id,
          cpu_millis: 1000,
          memory_mib: 4096,
          target_replicas: 3,
          ready_replicas: 1,
        },
      },
    });
  });
  await page.getByText('Configure a warm pool', { exact: true }).click();
  await page.getByLabel('CPU (millicores)', { exact: true }).fill('2000');
  await expect(
    page.getByText(/Creating this pool disables wp_current_default.*target 3, Ready 2/),
  ).toBeVisible();
  await page.getByRole('button', { name: 'Create pool and disable wp_current_default' }).click();
  const active = page.getByRole('table', { name: 'Current runtime pools' });
  await expect(active.getByRole('row', { name: /2000 millicores/ })).toContainText('Default pool');
  const history = page.getByRole('table', { name: 'Standard runtime previous pools' });
  await expect(history.getByRole('row', { name: /1000 millicores/ })).toContainText(
    /Disabled wp_current_default.*target 3, Ready 1/,
  );
  expect(writes).toEqual(['POST']);
  expect(boundary.errors).toEqual([]);
});
