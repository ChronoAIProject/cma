import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { expect, type Page } from '@playwright/test';
import type { PlatformSettings } from '@cma/client';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import {
  ADMIN_CAPABILITIES,
  initialStoredSettings,
  warmPoolItems,
  warmPoolList,
} from './operations-a11y-copy.fixture';
import { metricRow, reportFixture } from '../src/usage/metrics/fixtures.test-support';
import { ownerAmounts } from '../src/operator/spendBudget';
import { testBudget } from '../src/test/spendTestFixtures';

async function chromiumAXTree(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    return nodes.filter((node) => !node.ignored);
  } finally {
    await cdp.detach();
  }
}

async function disclosureNamesInAXTree(page: Page): Promise<readonly string[]> {
  const nodes = await chromiumAXTree(page);
  return nodes
    .filter(
      (node) =>
        node.role?.value === 'button' &&
        / (details|configured values)$/.test(String(node.name?.value ?? '')),
    )
    .map((node) => String(node.name?.value ?? '').trim());
}

test('LOCAL Warm pools actions and disclosures #4941 #4905', async ({ page, baseURL }, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [metricRow];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);
  await page.route('**/api/v1/admin/warm-pools', (route) => route.fulfill({ json: warmPoolList }));

  const currentPool = 'Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 1111aaaa';
  const previousPool = 'Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 2222bbbb';
  const driftedPool = 'Shared desktop, cma-runtime-omarchy 0.19.71, 2000 millicores / 8192 MiB';
  const verifyWarmPoolsDisclosures = async () => {
    await expect(page.getByRole('table', { name: 'Current runtime pools' })).toBeVisible();
    await expect(page.getByRole('table', { name: 'Shared desktop pool' })).toBeVisible();

    const standardSection = page.getByRole('region', { name: 'Standard runtime' });
    const desktopSection = page.getByRole('region', { name: 'Shared desktop runtime' });
    await standardSection.getByText('Retained previous templates (1)', { exact: true }).click();
    await desktopSection.getByText('Retained previous templates (1)', { exact: true }).click();
    await expect(
      page.getByRole('table', { name: 'Standard runtime retained previous templates' }),
    ).toBeVisible();
    await expect(
      page.getByRole('table', { name: 'Shared desktop runtime retained previous templates' }),
    ).toBeVisible();

    const summaryStats = await page
      .getByRole('region', { name: 'Warm Pools' })
      .locator('summary, button[aria-haspopup="dialog"]')
      .evaluateAll((elements) =>
        elements.map((element) => ({
          visible: (element.textContent ?? '').trim(),
          ariaLabel: element.getAttribute('aria-label'),
        })),
      );
    const configSummaries = summaryStats.filter((item) => item.visible === 'Pool configuration');
    const diagnosticSummaries = summaryStats.filter((item) => item.visible === 'Pool diagnostics');
    expect(configSummaries).toHaveLength(warmPoolItems.length);
    expect(diagnosticSummaries).toHaveLength(warmPoolItems.length);
    for (const item of [...configSummaries, ...diagnosticSummaries]) {
      expect(item.ariaLabel).toBeTruthy();
      expect(item.ariaLabel!.startsWith(item.visible)).toBe(true);
    }

    if (info.project.use.browserName === 'chromium') {
      const axNodes = await chromiumAXTree(page);
      const disclosureNames = axNodes
        .filter(
          (node) =>
            node.role?.value === 'DisclosureTriangle' ||
            (node.role?.value === 'button' &&
              node.properties?.some(
                (property) => property.name === 'hasPopup' && property.value.value === 'dialog',
              )),
        )
        .map((node) => String(node.name?.value ?? '').trim());
      expect(new Set(disclosureNames).size).toBe(disclosureNames.length);

      const axConfigNames = disclosureNames.filter((name) => name.startsWith('Pool configuration'));
      const axDiagnosticNames = disclosureNames.filter((name) =>
        name.startsWith('Pool diagnostics'),
      );
      expect(axConfigNames).toHaveLength(warmPoolItems.length);
      expect(axDiagnosticNames).toHaveLength(warmPoolItems.length);
      expect(axConfigNames).not.toContain('Pool configuration');
      expect(axDiagnosticNames).not.toContain('Pool diagnostics');
      expect(axConfigNames).toContain(
        'Pool configuration — Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 1111aaaa',
      );
      expect(axConfigNames).toContain(
        'Pool configuration — Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 2222bbbb',
      );
      expect(axConfigNames).toContain(
        'Pool configuration — Standard, cma-runtime sha256:cccccccccccc, 500 millicores / 1024 MiB',
      );
      expect(axConfigNames).toContain(
        'Pool configuration — Shared desktop, cma-runtime-omarchy 0.19.71, 2000 millicores / 8192 MiB',
      );
      expect(axDiagnosticNames).toContain(
        'Pool diagnostics — Standard, cma-runtime 0.19.70, 2000 millicores / 8192 MiB',
      );
      expect(axDiagnosticNames).toContain(
        'Pool diagnostics — Shared desktop, cma-runtime-omarchy 0.19.70, 1000 millicores / 4096 MiB',
      );

      const axRowActionButtons = axNodes
        .filter((node) => node.role?.value === 'button')
        .map((node) => String(node.name?.value ?? '').trim())
        .filter((name) =>
          /^(Update target|Disable pool|Retry now|Reconcile watermark)\b/.test(name),
        );
      expect(axRowActionButtons).toHaveLength(9);
      expect(axRowActionButtons).toEqual(
        expect.arrayContaining([
          `Update target for ${currentPool}`,
          `Disable pool for ${currentPool}`,
          `Disable pool for ${previousPool}`,
          'Retry now for Standard, cma-runtime 0.19.70, 2000 millicores / 8192 MiB',
          `Reconcile watermark for ${driftedPool}`,
        ]),
      );
      expect(new Set(axRowActionButtons).size).toBe(axRowActionButtons.length);
      for (const name of axRowActionButtons) {
        expect(name).toMatch(/^(Update target|Disable pool|Retry now|Reconcile watermark) for /);
      }
      const axTargetInputs = axNodes
        .filter((node) => node.role?.value === 'spinbutton')
        .map((node) => String(node.name?.value ?? '').trim())
        .filter((name) => name.startsWith('Ready Sandbox target'));
      expect(axTargetInputs).toHaveLength(2);
      expect(axTargetInputs).toContain(`Ready Sandbox target for ${currentPool}`);
      expect(new Set(axTargetInputs).size).toBe(axTargetInputs.length);
    }
  };

  await page.goto('/operations?tab=warm_pools');
  await verifyWarmPoolsDisclosures();

  const currentTable = page.getByRole('region', { name: 'Current runtime pools', exact: true });
  const targetConfig = currentTable.getByLabel(`Pool configuration — ${currentPool}`, {
    exact: true,
  });
  const previousConfig = page.getByLabel(`Pool configuration — ${previousPool}`, {
    exact: true,
  });
  await currentTable.focus();
  await page.keyboard.press('Tab');
  await expect(targetConfig).toBeFocused();
  // Finish the focus scroll before opening a popover that dismisses on anchor scroll.
  await targetConfig.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
      ),
  );
  const initialHeight = await currentTable.evaluate((element) => element.clientHeight);
  await page.keyboard.press('Space');
  const details = page.getByRole('dialog', { name: `Pool configuration — ${currentPool}` });
  await expect(targetConfig).toHaveAttribute('aria-expanded', 'true');
  await expect(previousConfig).toHaveAttribute('aria-expanded', 'false');
  await expect(details.getByText(warmPoolItems[0]!.id)).toBeVisible();
  await expect(details.getByText(warmPoolItems[0]!.config_sha256!)).toBeVisible();
  expect(await currentTable.evaluate((element) => element.clientHeight)).toBe(initialHeight);
  await page.keyboard.press('Escape');
  await expect(details).toBeHidden();
  await expect(targetConfig).toBeFocused();

  await page.keyboard.press('Tab');
  const diagnostic = currentTable.getByLabel(`Pool diagnostics — ${currentPool}`, {
    exact: true,
  });
  await expect(diagnostic).toBeFocused();
  await page.keyboard.press('Enter');
  const diagnostics = page.getByRole('dialog', { name: `Pool diagnostics — ${currentPool}` });
  await expect(diagnostic).toHaveAttribute('aria-expanded', 'true');
  await expect(diagnostics.getByText(warmPoolItems[0]!.resource_name!)).toBeVisible();
  await diagnostics.getByRole('button', { name: 'Close' }).click();
  await expect(diagnostics).toBeHidden();
  await expect(diagnostic).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(
    currentTable.getByRole('spinbutton', { name: `Ready Sandbox target for ${currentPool}` }),
  ).toBeFocused();
  await page.keyboard.press('Tab');
  const disable = currentTable.getByRole('button', {
    name: `Disable pool for ${currentPool}`,
    exact: true,
  });
  const expectDisableVisible = async () => {
    await expect(disable).toBeFocused();
    await expect(disable).toBeInViewport({ ratio: 1 });
    await expect
      .poll(() =>
        disable.evaluate((button) => {
          const table = button.closest<HTMLElement>('.table')!;
          const visibleLeft = table.getBoundingClientRect().left + table.clientLeft;
          const visibleRight = visibleLeft + table.clientWidth;
          const rect = button.getBoundingClientRect();
          return Math.min(rect.left - visibleLeft, visibleRight - rect.right);
        }),
      )
      .toBeGreaterThanOrEqual(4);
  };
  await expectDisableVisible();
  await page.screenshot({ path: info.outputPath('warm-pools-tab.png') });
  await page.keyboard.press('Enter');
  const confirmation = page.getByRole('dialog', { name: 'Disable warm pool' });
  await expect(confirmation).toContainText('from 3 to 0');
  await expect(disable).toBeDisabled();
  await page.keyboard.press('Escape');
  await expect(confirmation).toBeHidden();
  await expectDisableVisible();
  await page.screenshot({ path: info.outputPath('warm-pools.png') });

  await page.keyboard.press('Enter');
  await expect(confirmation.getByRole('button', { name: 'Close' })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(confirmation.getByRole('button', { name: 'Cancel', exact: true })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(confirmation).toBeHidden();
  await expectDisableVisible();
  await page.screenshot({ path: info.outputPath('warm-pools-cancel.png') });

  await page.reload();
  await verifyWarmPoolsDisclosures();

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4906 Usage report renders administrator-facing coverage notices with zero raw snake_case tokens in DOM and AXTree', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.measuredVisible = true;
  metrics.presentationRows = [metricRow];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await new LocalUsageFilterOptions().route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  const rawTokens = [
    'measurement_coverage_incomplete',
    'allocation_history_incomplete',
    'source_unavailable',
    'no_finalized_samples',
    'unknown_backend_gap_token',
  ] as const;

  await page.route('**/api/v1/admin/usage/metrics/reports', async (route) => {
    const base = reportFixture(true, 'report-coverage-a11y');
    const settled = {
      ...base,
      scope: { principal: 'local-owner', admin: true },
      report_complete: false,
      source_health: 'source_unavailable',
      warnings: [...rawTokens],
      summary: {
        ...base.summary!,
        sandbox_count: 1,
        running_count: 1,
        infrastructure: {
          ...base.summary!.infrastructure!,
          state: 'source_unavailable',
        },
      },
    };
    metrics.reports.set(settled.report_id, settled);
    await route.fulfill({ json: settled });
  });

  const expectedNotices = [
    'Measurement coverage is incomplete.',
    'Allocation history is incomplete.',
    'Measurement source is unavailable.',
    'No finalized measurement samples are available for this period.',
    'Coverage details are incomplete for part of this report.',
  ];

  const verifyUsageNotices = async () => {
    await page.getByRole('tab', { name: 'Resource usage', exact: true }).click();
    const noticeList = page.getByRole('list', { name: 'Usage report coverage notices' });
    await expect(noticeList).toBeVisible();
    await expect(noticeList.getByRole('listitem')).toHaveText(expectedNotices);
    await expect(page.getByText(/Source health: Unavailable\./)).toBeVisible();

    const infraSummary = page.getByText('Infrastructure diagnostics (excluded from owner totals)', {
      exact: true,
    });
    await infraSummary.click();
    await expect(infraSummary.locator('..')).toContainText('Unavailable; 2 identities unproven.');

    const visibleText = await page.locator('main').innerText();
    for (const token of rawTokens) expect(visibleText).not.toContain(token);

    if (info.project.use.browserName === 'chromium') {
      const nodes = await chromiumAXTree(page);
      const axNames = nodes.map((node) => String(node.name?.value ?? '')).filter(Boolean);
      const combinedAX = axNames.join('\n');
      for (const expected of expectedNotices) expect(combinedAX).toContain(expected);
      expect(combinedAX).toContain('Source health: Unavailable.');
      for (const token of rawTokens) expect(combinedAX).not.toContain(token);
    }
  };

  await page.goto('/operations?tab=sandboxes');
  await verifyUsageNotices();
  await page.getByRole('list', { name: 'Usage report coverage notices' }).scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('usage-coverage.png') });
  await page.reload();
  await verifyUsageNotices();

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4908 Platform settings exposes unique section-scoped Details and Configured values disclosures before and after edits', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  let storedSettings = initialStoredSettings();

  await page.route('**/api/v1/admin/settings', async (route) => {
    if (route.request().method() === 'PUT') {
      const body = route.request().postDataJSON() as {
        expected_revision: number;
        settings: PlatformSettings;
      };
      expect(body.expected_revision).toBe(storedSettings.revision);
      storedSettings = {
        ...storedSettings,
        revision: storedSettings.revision + 1,
        settings: body.settings,
      };
    }
    await route.fulfill({ json: storedSettings });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({
      json: { metering_enabled: false, settings_revision: storedSettings.revision },
    }),
  );

  const expectedDetails = [
    'Spend controls details',
    'Cloud metering details',
    'Default owner policy details',
    'Owner overrides details',
    'Request models details',
  ];

  const verifySettingsDisclosures = async (expectConfiguredValues: boolean) => {
    await expect(page.getByRole('navigation', { name: 'Settings overview' })).toBeVisible();
    const summaries = await page
      .locator('.operator-setting-card button[aria-haspopup="dialog"]')
      .evaluateAll((elements) =>
        elements.map((element) => ({
          visible: (element.textContent ?? '').trim(),
          ariaLabel: element.getAttribute('aria-label'),
        })),
      );

    const detailSummaries = summaries.filter((item) => item.visible === 'Details');
    expect(detailSummaries.map((item) => item.ariaLabel)).toEqual(expectedDetails);

    const configuredSummaries = summaries.filter((item) => item.visible === 'Configured values');
    expect(configuredSummaries.map((item) => item.ariaLabel)).toEqual(
      expectConfiguredValues
        ? ['Owner overrides configured values', 'Request models configured values']
        : [],
    );

    if (info.project.use.browserName === 'chromium') {
      const disclosureNames = await disclosureNamesInAXTree(page);
      expect(new Set(disclosureNames).size).toBe(disclosureNames.length);
      expect(disclosureNames).not.toContain('Details');
      expect(disclosureNames).not.toContain('Configured values');
      for (const name of expectedDetails) expect(disclosureNames).toContain(name);
      if (expectConfiguredValues) {
        expect(disclosureNames).toContain('Owner overrides configured values');
        expect(disclosureNames).toContain('Request models configured values');
      }
    }
  };

  await page.goto('/operations?tab=settings&section=service-configuration');
  await verifySettingsDisclosures(false);

  // Configure owner overrides and request models, save, and verify disclosure names persist.
  await page.getByRole('button', { name: 'Edit Owner overrides' }).click();
  await page.getByRole('button', { name: 'Add owner override' }).click();
  await page.getByLabel('Owner override 1: owner ID').fill('fixture-owner');
  for (const [field, label] of Object.entries(ownerAmounts))
    await page
      .getByLabel(`Owner override 1: ${label}`, { exact: true })
      .fill(String(testBudget.default_policy![field as keyof typeof ownerAmounts]));
  await page
    .getByLabel('Owner override 1: Day-boundary timezone (IANA)')
    .fill(testBudget.default_policy!.day_timezone);

  await page.getByRole('button', { name: 'Edit Request models' }).click();
  await page.getByRole('button', { name: 'Add request model' }).click();
  await page.getByLabel('Request model 1: model name').fill('fixture-model');
  await page.getByLabel('Request model 1: input overhead (tokens)').fill('16');

  await page.getByRole('button', { name: 'Save settings' }).click();
  await expect(page.getByText('Settings saved at revision 5.')).toBeVisible();
  await verifySettingsDisclosures(true);

  const spendDetails = page.getByRole('button', { name: 'Spend controls details', exact: true });
  const other = page.getByRole('button', { name: 'Cloud metering details', exact: true });
  await spendDetails.scrollIntoViewIfNeeded();
  await spendDetails.focus();
  // Let the browser dispatch the scroll triggered by moving up from Save.
  // An open nonmodal popover dismisses when its scroll container moves.
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  const top = () => spendDetails.evaluate((element) => element.getBoundingClientRect().top);
  const initial = await top();
  await spendDetails.press('Enter');
  const help = page.getByRole('dialog', { name: 'Spend controls details' });
  await expect(help).toBeVisible();
  await expect(spendDetails).toHaveAttribute('aria-expanded', 'true');
  await expect(other).toHaveAttribute('aria-expanded', 'false');
  expect(await top()).toBe(initial);
  await page.keyboard.press('Escape');
  await expect(help).toBeHidden();
  await expect(spendDetails).toBeFocused();
  expect(await top()).toBe(initial);

  await page.reload();
  await verifySettingsDisclosures(true);

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
