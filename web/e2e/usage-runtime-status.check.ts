import { expect, test, type Locator, type Page } from '@playwright/test';
import type {
  AdminSandboxDetail,
  UsageMetricLifecycle,
  UsageMetricRow,
  UsageMetricStatus,
} from '@cma/client';
import { asOf, metricRow, reportFixture } from '../src/usage/metrics/fixtures.test-support';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

function usageRow(
  id: string,
  name: string,
  status: UsageMetricStatus,
  lifecycle?: UsageMetricLifecycle,
): UsageMetricRow {
  return {
    ...metricRow,
    sandbox_id: id,
    name,
    status,
    ...(lifecycle === undefined ? {} : { lifecycle }),
  };
}

function tableRow(scope: Page | Locator, name: string): Locator {
  return scope.getByRole('button', { name, exact: true }).locator('xpath=ancestor::tr[1]');
}

function parkedAdminDetail(id: string, name: string): AdminSandboxDetail {
  return {
    owner_name: 'Alex Chen',
    sandbox: {
      id,
      owner: 'owner-1',
      name,
      status: 'rotating',
      profile: { id: 'sbp-1', revision: 1, digest: 'digest' },
      runtime: { runtime_version: 'runtime-1' },
      limits: { max_workspaces: 2, max_agents_per_workspace: 2 },
      last_activity_at: localTime,
      created_at: localTime,
      updated_at: localTime,
      revision: 3,
    },
    lifecycle: {
      pause: { allowed: false },
      revive: { allowed: false },
      operation: {
        purpose: 'image_rotation',
        phase: 'conversation_reopen',
        started_at: localTime,
      },
      result: {
        state: 'failed',
        code: 'runtime_update_parked',
        started_at: localTime,
        continuing: false,
        actions: ['observe'],
      },
    },
    runtime_update: {
      current_version: 'runtime-1',
      target_version: 'runtime-2',
      latest_version: 'runtime-2',
      update_available: true,
      state: 'failed',
      can_update: true,
      started_at: localTime,
      failure: { code: 'terminal_validation', message: 'The runtime update stopped safely.' },
      schedule: { timezone: 'Asia/Singapore', local_time: '02:00' },
      preserves_home: true,
    },
    workspaces: [],
    agents: [],
  };
}

test('LOCAL Personal Usage shows all lifecycle states and revalidates across close/reopen and refresh', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [
    usageRow('sbx-live', 'Healthy Sandbox', 'active', {
      availability: 'authoritative',
      status: 'active',
    }),
    usageRow('sbx-updating', 'Updating Sandbox', 'rotating', {
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: false,
    }),
    usageRow('sbx-parked', 'Parked Rotation Sandbox', 'rotating', {
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: true,
    }),
    usageRow('sbx-parked-revive', 'Parked Revive Sandbox', 'reviving', {
      availability: 'authoritative',
      status: 'reviving',
      operation_purpose: 'revive',
      parked_runtime_update: true,
    }),
    usageRow('sbx-failed', 'Failed Sandbox', 'failed', {
      availability: 'authoritative',
      status: 'failed',
    }),
    usageRow('sbx-unavailable', 'Unavailable Status Sandbox', 'rotating', {
      availability: 'unavailable',
    }),
  ];

  let holdNextCreate = false;
  let releaseCreate: (() => void) | undefined;
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes']);
  await page.route('**/api/v1/usage/metrics/reports', async (route) => {
    if (route.request().method() === 'POST' && holdNextCreate) {
      await new Promise<void>((resolve) => {
        releaseCreate = resolve;
      });
    }
    await route.fallback();
  });

  await page.goto('/agent-manager');
  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Your usage' });

  await expect(tableRow(dialog, 'Healthy Sandbox')).toContainText('Live');
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Updating runtime');

  const parkedRow = tableRow(dialog, 'Parked Rotation Sandbox');
  await expect(parkedRow).toContainText('Runtime update needs attention');
  await expect(parkedRow).not.toContainText('Updating runtime');

  const parkedReviveRow = tableRow(dialog, 'Parked Revive Sandbox');
  await expect(parkedReviveRow).toContainText('Runtime update needs attention');
  await expect(parkedReviveRow).not.toContainText('Resuming');

  await expect(tableRow(dialog, 'Failed Sandbox')).toContainText('Needs attention');

  const unavailableRow = tableRow(dialog, 'Unavailable Status Sandbox');
  await expect(unavailableRow).toContainText('Status unavailable');
  await expect(unavailableRow).not.toContainText('Updating runtime');

  await dialog.getByRole('button', { name: 'Unavailable Status Sandbox', exact: true }).click();
  const detail = dialog.getByRole('region', { name: 'Sandbox usage details' });
  await expect(detail).toContainText('Status unavailable');
  await expect(detail).toContainText('Current lifecycle status could not be verified.');

  await dialog.getByRole('button', { name: 'Parked Rotation Sandbox', exact: true }).click();
  await expect(detail).toContainText('Runtime update needs attention');
  await expect(detail).not.toContainText('Updating runtime');
  await expect(detail).toContainText('A runtime update did not finish and needs attention.');

  // Close and reopen within the cache window after a retry starts: must revalidate to Updating runtime.
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).not.toBeVisible();
  metrics.presentationRows = metrics.presentationRows.map((row) =>
    row.sandbox_id === 'sbx-parked'
      ? usageRow('sbx-parked', 'Parked Rotation Sandbox', 'rotating', {
          availability: 'authoritative',
          status: 'rotating',
          operation_purpose: 'image_rotation',
          parked_runtime_update: false,
        })
      : row,
  );
  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
  await expect(dialog).toBeVisible();
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).toContainText('Updating runtime');
  await expect(detail).toContainText('Updating runtime');

  // Close and reopen again after recovery completes: must revalidate to Live and never restore Updating runtime.
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).not.toBeVisible();
  metrics.presentationRows = metrics.presentationRows.map((row) =>
    row.sandbox_id === 'sbx-parked'
      ? usageRow('sbx-parked', 'Parked Rotation Sandbox', 'active', {
          availability: 'authoritative',
          status: 'active',
        })
      : row,
  );
  await page.getByRole('button', { name: /Account menu for/ }).click();
  await page.getByRole('menuitem', { name: 'Usage', exact: true }).click();
  await expect(dialog).toBeVisible();
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).toContainText('Live');
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).not.toContainText('Updating runtime');
  await expect(detail).toContainText('Live');

  // Refresh while an active transition is displayed: show Status stale while refreshing, then updated state.
  holdNextCreate = true;
  metrics.presentationRows = metrics.presentationRows.map((row) =>
    row.sandbox_id === 'sbx-updating'
      ? usageRow('sbx-updating', 'Updating Sandbox', 'active', {
          availability: 'authoritative',
          status: 'active',
        })
      : row,
  );
  await dialog.getByRole('button', { name: 'Refresh usage', exact: true }).click();
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Status stale');
  await expect(tableRow(dialog, 'Updating Sandbox')).not.toContainText('Updating runtime');
  holdNextCreate = false;
  releaseCreate?.();
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Live');
  await expect(tableRow(dialog, 'Updating Sandbox')).not.toContainText('Updating runtime');

  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL Operations Usage, Runtime Details, and stale snapshots share one lifecycle contract', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [
    usageRow('sbx-live', 'Ops Healthy Sandbox', 'active', {
      availability: 'authoritative',
      status: 'active',
    }),
    usageRow('sbx-updating', 'Ops Updating Sandbox', 'rotating', {
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: false,
    }),
    usageRow('sbx-parked', 'Ops Parked Sandbox', 'rotating', {
      availability: 'authoritative',
      status: 'rotating',
      operation_purpose: 'image_rotation',
      parked_runtime_update: true,
    }),
    usageRow('sbx-failed', 'Ops Failed Sandbox', 'failed', {
      availability: 'authoritative',
      status: 'failed',
    }),
    usageRow('sbx-unavailable', 'Ops Unavailable Sandbox', 'rotating', {
      availability: 'unavailable',
    }),
  ];

  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
  await new LocalUsageFilterOptions().route(page);
  await page.route('**/api/v1/admin/sandboxes/sbx-parked', (route) =>
    route.fulfill({ json: parkedAdminDetail('sbx-parked', 'Ops Parked Sandbox') }),
  );
  await page.route('**/api/v1/admin/sandboxes/sbx-parked/events**', (route) =>
    route.fulfill({ json: [] }),
  );

  // Serve a deferred stale cached snapshot to verify stale transitions render Status stale.
  const staleReport = {
    ...reportFixture(true, 'report-stale'),
    scope: { principal: 'local-owner', admin: true },
  };
  metrics.reports.set(staleReport.report_id, staleReport);
  let serveStaleView = true;
  await page.route('**/api/v1/admin/usage/metrics/view**', (route) => {
    const report = serveStaleView
      ? staleReport
      : {
          ...reportFixture(true, 'report-fresh'),
          scope: { principal: 'local-owner', admin: true },
        };
    metrics.reports.set(report.report_id, report);
    return route.fulfill({
      json: {
        schema_version: 1,
        window: '24h',
        requested_range: { from: report.query.from, to: report.query.to },
        report,
        generated_at: asOf,
        stale: serveStaleView,
        refresh: {
          state: serveStaleView ? 'deferred' : 'idle',
          report_id: null,
          retry_after_seconds: 0,
        },
      },
    });
  });

  await page.goto('/operations?tab=sandboxes');

  await expect(tableRow(page, 'Ops Healthy Sandbox')).toContainText('Live');
  await expect(tableRow(page, 'Ops Failed Sandbox')).toContainText('Needs attention');
  await expect(tableRow(page, 'Ops Unavailable Sandbox')).toContainText('Status unavailable');

  const parkedRow = tableRow(page, 'Ops Parked Sandbox');
  await expect(parkedRow).toContainText('Runtime update needs attention');
  await expect(parkedRow).not.toContainText('Updating runtime');

  // Stale cached snapshot downgrades active transition to Status stale instead of Updating runtime.
  const updatingRow = tableRow(page, 'Ops Updating Sandbox');
  await expect(updatingRow).toContainText('Status stale');
  await expect(updatingRow).not.toContainText('Updating runtime');

  await page.getByRole('button', { name: 'Ops Updating Sandbox', exact: true }).click();
  const usageDetail = page.getByRole('region', { name: 'Sandbox usage details' });
  await expect(usageDetail).toContainText('Status stale');
  await expect(usageDetail).toContainText(
    'Lifecycle status is from an earlier snapshot. Refresh to verify current state.',
  );

  // Operations Runtime details modal shares the exact same classification contract.
  await page.getByRole('button', { name: 'Runtime details for Ops Parked Sandbox' }).click();
  const runtimeModal = page.getByRole('dialog', { name: 'Sandbox details' });
  await expect(runtimeModal).toContainText('Runtime update needs attention');
  await expect(runtimeModal).not.toContainText('Updating runtime');
  await expect(runtimeModal.locator('.badge[data-tone="error"]')).toHaveText(
    'Runtime update needs attention',
  );
  await page.keyboard.press('Escape');
  await expect(runtimeModal).not.toBeVisible();

  // Refreshing to a fresh authoritative report restores active Updating runtime accurately.
  serveStaleView = false;
  await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
  await expect(tableRow(page, 'Ops Updating Sandbox')).toContainText('Updating runtime');
  await expect(tableRow(page, 'Ops Parked Sandbox')).toContainText(
    'Runtime update needs attention',
  );

  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
