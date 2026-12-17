import { openSettingsSection, operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { expect, type Page } from '@playwright/test';
import { heldBindings } from '../src/operator/bindingHolds.test-support';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import {
  ADMIN_CAPABILITIES,
  initialStoredSettings,
  warmPoolList,
} from './operations-a11y-copy.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';

async function politeStatusTextsInAXTree(page: Page): Promise<readonly string[]> {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    const byId = new Map(nodes.map((node) => [node.nodeId, node]));
    const collectText = (id: string): string => {
      const node = byId.get(id);
      if (!node) return '';
      if (!node.ignored && node.role?.value === 'StaticText') return String(node.name?.value ?? '');
      return (node.childIds ?? []).map(collectText).join('');
    };
    return nodes
      .filter((node) => {
        if (node.ignored || node.role?.value !== 'status') return false;
        const live = node.properties?.find((prop) => prop.name === 'live')?.value?.value;
        return live === 'polite';
      })
      .map((node) => collectText(node.nodeId).replace(/\s+/g, ' ').trim());
  } finally {
    await cdp.detach();
  }
}

async function combinedAXText(page: Page): Promise<string> {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    return nodes
      .filter((node) => !node.ignored)
      .map((node) => String(node.name?.value ?? ''))
      .filter(Boolean)
      .join('\n');
  } finally {
    await cdp.detach();
  }
}

function gate() {
  let release!: () => void;
  const ready = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { ready, release };
}

test('LOCAL #4930 Sandboxes & usage refresh and retry controls preserve focus and announce status in Chromium AXTree', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [metricRow];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await new LocalUsageFilterOptions().route(page);
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: 'local-owner',
        display_name: 'Local operator',
        visitor: false,
        capabilities: ADMIN_CAPABILITIES,
        binding_diagnostics: true,
        usage_reporting: { measured_visible: false },
      },
    }),
  );

  // Control 1: Refresh binding observations
  const bindingGate = gate();
  let bindingCalls = 0;
  await page.route('**/api/v1/admin/runtime-binding-holds', async (route) => {
    bindingCalls += 1;
    if (bindingCalls === 1) {
      await route.fulfill({ json: heldBindings() });
      return;
    }
    await bindingGate.ready;
    await route.fulfill({
      json: {
        ...heldBindings(),
        observed_at: '2026-11-30T14:45:00Z',
        observed_sandboxes: 0,
        reports: [],
        unavailable_reporters: 3,
      },
    });
  });

  // Intercept POST usage report creation so we can hold both Refresh usage and Retry usage mid-flight.
  let usageGate: ReturnType<typeof gate> | undefined;
  let usageErrorStatus = 0;
  let usageCalls = 0;
  await page.route('**/api/v1/admin/usage/metrics/reports', async (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    usageCalls += 1;
    if (usageErrorStatus) {
      await route.fulfill({
        status: usageErrorStatus,
        json: {
          status: usageErrorStatus,
          title: 'Usage unavailable',
          detail: 'Fixture unavailable',
          code: 'usage_unavailable',
        },
      });
      return;
    }
    if (usageGate) await usageGate.ready;
    await route.fallback();
  });

  await page.goto('/operations?tab=sandboxes');

  await expect(page.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
  const diagnostics = page.getByRole('button', { name: 'Diagnostics', exact: true });
  const dialog = page.getByRole('dialog', { name: 'Runtime diagnostics', exact: true });
  await expect(dialog).toHaveCount(0);
  expect(bindingCalls).toBe(0);
  await diagnostics.click();
  const bindingsPanel = dialog.getByRole('region', { name: 'Deferred runtime bindings' });
  await expect(bindingsPanel.getByText('1 Sandbox with deferred bindings')).toBeVisible();
  expect(bindingCalls).toBe(1);

  const refreshBindings = bindingsPanel.getByRole('button', {
    name: 'Refresh binding observations',
  });
  await refreshBindings.focus();
  await expect(refreshBindings).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(bindingsPanel.getByRole('status')).toHaveText('Refreshing binding observations…');
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain('Refreshing binding observations…');
  }

  bindingGate.release();
  await expect(bindingsPanel.getByText('0 Sandboxes with deferred bindings')).toBeVisible();
  await expect(bindingsPanel.getByRole('status')).toContainText(
    /Binding observations updated: 0 held \(0 of 3 reporters, read at .+\)\./,
  );
  await expect(refreshBindings).toBeFocused();
  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(
      statuses.some((text) =>
        /Binding observations updated: 0 held \(0 of 3 reporters, read at .+\)\./.test(text),
      ),
    ).toBe(true);
  }

  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(diagnostics).toBeFocused();
  expect(bindingCalls).toBe(2);

  // Control 2: Refresh usage
  const usageRegion = page.locator('.usage-metrics');
  const usageStatus = usageRegion.locator('> [role="status"]');
  const refreshUsage = usageRegion.getByRole('button', { name: 'Refresh usage', exact: true });
  await expect(refreshUsage).toBeEnabled();
  const overviewGate = gate();
  let overviewCalls = 0;
  await page.route('**/api/v1/admin/sandboxes/overview', async (route) => {
    overviewCalls += 1;
    await overviewGate.ready;
    await route.fallback();
  });
  const initialUsageCalls = usageCalls;
  usageGate = gate();
  try {
    await refreshUsage.focus();
    await expect(refreshUsage).toBeFocused();
    await page.keyboard.press('Enter');

    await expect(usageStatus).toHaveText('Refreshing usage…');
    await expect.poll(() => overviewCalls).toBe(1);
    await expect.poll(() => usageCalls).toBe(initialUsageCalls + 1);
    await expect(refreshUsage).toBeDisabled();
    await expect(refreshUsage).toBeFocused();
    await page.keyboard.press('Enter');
    if (info.project.use.browserName === 'chromium') {
      expect(await politeStatusTextsInAXTree(page)).toContain('Refreshing usage…');
    }

    usageGate.release();
    usageGate = undefined;
    await expect(usageStatus).toHaveText(/Usage updated \(As of .+ SGT\)\./);
    // The report is ready while the independent overview request is still pending.
    await expect(refreshUsage).toBeDisabled();
    await expect(refreshUsage).toBeFocused();
    await page.keyboard.press('Enter');
  } finally {
    usageGate?.release();
    overviewGate.release();
  }
  await expect(refreshUsage).toBeEnabled();
  await expect(refreshUsage).toBeFocused();
  expect(overviewCalls).toBe(1);
  expect(usageCalls).toBe(initialUsageCalls + 1);
  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(statuses.some((text) => /Usage updated \(As of .+ SGT\)\./.test(text))).toBe(true);
  }

  // Control 3: Retry usage from unavailable state (both with prior report and from empty unavailable view)
  usageErrorStatus = 400;
  await refreshUsage.click();
  const retryUsage = usageRegion.getByRole('button', { name: 'Retry usage', exact: true });
  await expect(retryUsage).toBeVisible();
  await expect(usageStatus).toHaveText('Usage refresh failed.');

  usageErrorStatus = 0;
  usageGate = gate();
  await retryUsage.focus();
  await expect(retryUsage).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(retryUsage).toHaveCount(0);
  await expect(usageStatus).toHaveText('Retrying usage…');
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain('Retrying usage…');
  }

  usageGate.release();
  usageGate = undefined;
  await expect(usageStatus).toHaveText(/Usage updated \(As of .+ SGT\)\./);
  await expect(refreshUsage).toBeFocused();
  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(statuses.some((text) => /Usage updated \(As of .+ SGT\)\./.test(text))).toBe(true);
  }

  // Reload into an unavailable usage view (no report mounted) and verify Retry usage recovers focus to Refresh usage.
  usageErrorStatus = 400;
  await page.reload();
  const emptyRetry = usageRegion.getByRole('button', { name: 'Retry usage', exact: true });
  await expect(emptyRetry).toBeVisible();
  usageErrorStatus = 0;
  usageGate = gate();
  await emptyRetry.focus();
  await expect(emptyRetry).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(emptyRetry).toHaveCount(0);
  await expect(usageStatus).toContainText('Retrying usage…');
  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(statuses.some((text) => text.includes('Retrying usage…'))).toBe(true);
  }

  usageGate.release();
  usageGate = undefined;
  await expect(usageStatus).toHaveText(/Usage updated \(As of .+ SGT\)\./);
  await expect(refreshUsage).toBeFocused();
  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(statuses.some((text) => /Usage updated \(As of .+ SGT\)\./.test(text))).toBe(true);
  }

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4930 Warm pools Refresh pools restores focus and announces counts in Chromium AXTree', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [metricRow];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  const poolsGate = gate();
  let calls = 0;
  await page.route('**/api/v1/admin/warm-pools', async (route) => {
    calls += 1;
    if (calls > 1) await poolsGate.ready;
    await route.fulfill({ json: warmPoolList });
  });

  await page.goto('/operations?tab=warm_pools');
  await expect(page.getByRole('table', { name: 'Current runtime pools' })).toBeVisible();

  const warmPools = page.getByRole('region', { name: 'Warm pools' });
  const refreshPools = warmPools.getByRole('button', { name: 'Refresh pools', exact: true });
  await refreshPools.focus();
  await expect(refreshPools).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(warmPools.getByRole('status')).toHaveText('Refreshing warm pools…');
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain('Refreshing warm pools…');
  }

  poolsGate.release();
  await expect(warmPools.getByRole('status')).toHaveText(
    'Warm pools updated (2 active, 6 previous).',
  );
  await expect(refreshPools).toBeFocused();
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain(
      'Warm pools updated (2 active, 6 previous).',
    );
  }

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4930 #4955 #4956 Platform settings Check platform spend and Preview idle Sandboxes retain focus, announce status, and render clear copy', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  const stored = initialStoredSettings();
  const unconfiguredSettings = {
    ...stored,
    settings: {
      ...stored.settings,
      inactivity: { ...stored.settings.inactivity, auto_pause_enabled: true },
      model_budget: { enabled: false, owners: [], request_models: [] },
    },
  };
  await page.route('**/api/v1/admin/settings', (route) =>
    route.fulfill({ json: unconfiguredSettings }),
  );

  let spendGate = gate();
  await page.route('**/api/v1/admin/spend', async (route) => {
    await spendGate.ready;
    await route.fulfill({
      json: { metering_enabled: false, settings_revision: unconfiguredSettings.revision },
    });
  });

  const previewGate = gate();
  await page.route('**/api/v1/admin/auto-pause/preview**', async (route) => {
    await previewGate.ready;
    await route.fulfill({
      json: {
        enabled: true,
        candidates: 0,
        refusals: [
          { sandbox_id: 'sbx_fixture_legacy', reason: 'legacy_log_expected_rows' },
          { sandbox_id: 'sbx_fixture_inactive', reason: 'sandbox_not_active' },
          { sandbox_id: 'sbx_fixture_unknown', reason: 'internal_unmapped_reason' },
        ],
      },
    });
  });

  await page.goto('/operations?tab=settings&section=service-configuration');

  // Verify Platform period and Cloud metering are peer cards showing Not configured.
  const platformCard = page.getByRole('region', { name: 'Platform period', exact: true });
  const cloudCard = page.getByRole('region', { name: 'Cloud metering', exact: true });
  await expect(platformCard).toContainText('Not configured');
  await expect(cloudCard).toContainText('Not configured');

  // Control 5 + #4955: Check platform spend
  const checkSpend = page.getByRole('button', { name: 'Check platform spend', exact: true });
  const spendStatusRegion = page
    .locator('.operator-settings [role="status"]')
    .filter({ hasText: /Checking platform spend|Platform spend metering/ });

  await checkSpend.focus();
  await expect(checkSpend).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(spendStatusRegion).toHaveText('Checking platform spend…');
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain('Checking platform spend…');
  }

  spendGate.release();
  const expectedSpendCopy =
    'Platform spend metering is not enabled. Configure Platform Period and Cloud Metering to enable it.';
  await expect(spendStatusRegion).toHaveText(expectedSpendCopy);
  await expect(checkSpend).toBeFocused();

  const platformLink = spendStatusRegion.getByRole('link', { name: 'Platform period' });
  const cloudLink = spendStatusRegion.getByRole('link', { name: 'Cloud metering' });
  await expect(platformLink).toHaveAttribute('href', '#setting-platform_period');
  await expect(cloudLink).toHaveAttribute('href', '#setting-cloud_metering');
  await expect(page.locator('#setting-platform_period')).toHaveText('Platform period');
  await expect(page.locator('#setting-cloud_metering')).toHaveText('Cloud metering');
  await spendStatusRegion.scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('platform-spend.png') });

  // Repeat activation confirms focus retention and re-announcement on identical result.
  spendGate = gate();
  await page.keyboard.press('Enter');
  await expect(spendStatusRegion).toHaveText('Checking platform spend…');
  spendGate.release();
  await expect(spendStatusRegion).toHaveText(expectedSpendCopy);
  await expect(checkSpend).toBeFocused();

  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain(expectedSpendCopy);
    const axText = await combinedAXText(page);
    expect(axText).toContain('Platform spend metering is not enabled.');
    expect(axText).toContain('Platform period');
    expect(axText).toContain('Cloud metering');
  }
  await openSettingsSection(page, 'Sandbox Limits');
  // Control 6 + #4956: Preview idle Sandboxes
  const idleSection = page.getByRole('region', { name: 'Idle Sandbox operations' });
  const previewButton = idleSection.getByRole('button', {
    name: 'Preview idle Sandboxes',
    exact: true,
  });
  await previewButton.focus();
  await expect(previewButton).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(idleSection.getByRole('status')).toHaveText('Checking this batch…');
  if (info.project.use.browserName === 'chromium') {
    expect(await politeStatusTextsInAXTree(page)).toContain('Checking this batch…');
  }

  previewGate.release();
  const expectedPreviewAnnouncement =
    'Preview updated: 0 eligible Sandboxes, 3 refusals in this preview batch.';
  await expect(idleSection.getByRole('status')).toHaveText(expectedPreviewAnnouncement);
  await expect(previewButton).toBeFocused();

  const refusalList = idleSection.getByRole('list', { name: 'Sandbox preview refusals' });
  await expect(refusalList).toBeVisible();
  const legacyCopy =
    'Legacy log data prevents idle-state evaluation; review or migrate the Sandbox logs before retrying.';
  const inactiveCopy = 'Sandbox is not currently active; no operator action is needed.';
  const unknownCopy =
    'Skipped because this Sandbox is not eligible for automatic pause right now; no operator action is available.';
  await expect(refusalList.getByRole('listitem')).toHaveText([
    `sbx_fixture_legacy · ${legacyCopy}`,
    `sbx_fixture_inactive · ${inactiveCopy}`,
    `sbx_fixture_unknown · ${unknownCopy}`,
  ]);

  await refusalList.scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('idle-sandbox-preview.png') });

  const mainText = await page.locator('main').innerText();
  expect(mainText).not.toMatch(/in the platform period/i);
  expect(mainText).not.toMatch(/legacy[_ ]log[_ ]expected[_ ]rows/i);
  expect(mainText).not.toMatch(/internal[_ ]unmapped[_ ]reason/i);

  if (info.project.use.browserName === 'chromium') {
    const statuses = await politeStatusTextsInAXTree(page);
    expect(statuses).toContain(expectedPreviewAnnouncement);

    const axText = await combinedAXText(page);
    expect(axText).toContain(legacyCopy);
    expect(axText).toContain(inactiveCopy);
    expect(axText).toContain(unknownCopy);
    expect(axText).not.toMatch(/in the platform period/i);
    expect(axText).not.toMatch(/legacy[_ ]log[_ ]expected[_ ]rows/i);
    expect(axText).not.toMatch(/internal[_ ]unmapped[_ ]reason/i);
  }

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
