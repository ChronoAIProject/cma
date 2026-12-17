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
      status: 'active',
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
      result: {
        state: 'failed',
        code: 'runtime_update_parked',
        operation_id: 'original-runtime-update',
        started_at: localTime,
        continuing: false,
        actions: ['observe', 'retire'],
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

  await expect(tableRow(dialog, 'Healthy Sandbox')).toContainText('Running');
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Updating environment');

  const parkedRow = tableRow(dialog, 'Parked Rotation Sandbox');
  await expect(parkedRow).toContainText('Update needs attention');
  await expect(parkedRow).not.toContainText('Updating environment');

  const parkedReviveRow = tableRow(dialog, 'Parked Revive Sandbox');
  await expect(parkedReviveRow).toContainText('Update needs attention');
  await expect(parkedReviveRow).not.toContainText('Resuming');

  await expect(tableRow(dialog, 'Failed Sandbox')).toContainText('Needs attention');

  const unavailableRow = tableRow(dialog, 'Unavailable Status Sandbox');
  await expect(unavailableRow).toContainText('Status unavailable');
  await expect(unavailableRow).not.toContainText('Updating environment');

  await dialog.getByRole('button', { name: 'Unavailable Status Sandbox', exact: true }).click();
  const detail = dialog.getByRole('region', { name: 'Sandbox usage details' });
  await expect(detail).toContainText('Status unavailable');
  await expect(detail).toContainText(
    'We couldn’t confirm the environment’s status. Refresh to check again.',
  );

  await dialog.getByRole('button', { name: 'Parked Rotation Sandbox', exact: true }).click();
  await expect(detail).toContainText('Update needs attention');
  await expect(detail).not.toContainText('Updating environment');
  await expect(detail).toContainText('The update stopped. Review the update before retrying.');

  // Reopening within the cache window must revalidate the retried update.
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
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).toContainText('Updating environment');
  await expect(detail).toContainText('Updating environment');

  // Reopening after recovery must not restore the earlier transition.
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
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).toContainText('Running');
  await expect(tableRow(dialog, 'Parked Rotation Sandbox')).not.toContainText(
    'Updating environment',
  );
  await expect(detail).toContainText('Running');

  // During a refresh the pending transition must no longer appear current.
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
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Last known status');
  await expect(tableRow(dialog, 'Updating Sandbox')).not.toContainText('Updating environment');
  await expect.poll(() => Boolean(releaseCreate)).toBe(true);
  holdNextCreate = false;
  releaseCreate?.();
  await expect(tableRow(dialog, 'Updating Sandbox')).toContainText('Running');
  await expect(tableRow(dialog, 'Updating Sandbox')).not.toContainText('Updating environment');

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
  let runtimeReads = 0;
  await page.route('**/api/v1/admin/sandboxes/sbx-parked', (route) => {
    expect(route.request().method()).toBe('GET');
    runtimeReads++;
    return route.fulfill({ json: parkedAdminDetail('sbx-parked', 'Ops Parked Sandbox') });
  });
  await page.route('**/api/v1/admin/sandboxes/sbx-parked/events**', (route) =>
    route.fulfill({ json: [] }),
  );

  // Serve a deferred stale cached snapshot to verify stale transitions render Last known status.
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

  await expect(tableRow(page, 'Ops Healthy Sandbox')).toContainText('Running');
  await expect(tableRow(page, 'Ops Failed Sandbox')).toContainText('Needs attention');
  await expect(tableRow(page, 'Ops Unavailable Sandbox')).toContainText('Status unavailable');

  const parkedRow = tableRow(page, 'Ops Parked Sandbox');
  await expect(parkedRow).toContainText('Update needs attention');
  await expect(parkedRow).not.toContainText('Updating environment');

  // A cached transition must be explicitly labelled as stale.
  const updatingRow = tableRow(page, 'Ops Updating Sandbox');
  await expect(updatingRow).toContainText('Last known status');
  await expect(updatingRow).not.toContainText('Updating environment');

  await page.getByRole('button', { name: 'Ops Updating Sandbox', exact: true }).click();
  const usageDetail = page.getByRole('region', { name: 'Sandbox usage details' });
  await expect(usageDetail).toContainText('Last known status');
  await expect(usageDetail).toContainText(
    'This is the last confirmed status. Refresh to check again.',
  );

  const trigger = parkedRow.getByRole('button', {
    name: 'Details for Ops Parked Sandbox',
    exact: true,
  });
  await trigger.click();
  const details = page.getByRole('dialog', {
    name: 'Sandbox details for Ops Parked Sandbox',
    exact: true,
  });
  await expect(details).toContainText('Update needs attention');
  const runtime = details.getByRole('button', {
    name: 'Runtime details for Ops Parked Sandbox',
    exact: true,
  });
  const runtimeModal = page.getByRole('dialog', { name: 'Sandbox details', exact: true });
  await expect(runtime).toBeDisabled();
  await runtime.dispatchEvent('click');
  await expect(runtimeModal).toHaveCount(0);
  expect(runtimeReads).toBe(0);
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);

  // A fresh authoritative report restores the active transition and Runtime details.
  serveStaleView = false;
  await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
  await expect(updatingRow).toContainText('Updating environment');
  await expect(parkedRow).toContainText('Update needs attention');
  await trigger.click();
  await expect(runtime).toBeEnabled();
  await runtime.click();
  await expect(details).toHaveCount(0);
  await expect(runtimeModal).toContainText('Update needs attention');
  expect(runtimeReads).toBe(1);
  await expect(runtimeModal).not.toContainText('Updating environment');
  await expect(runtimeModal.locator('.badge[data-tone="error"]')).toHaveText(
    'Update needs attention',
  );
  await page.keyboard.press('Escape');
  await expect(runtimeModal).not.toBeVisible();

  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
