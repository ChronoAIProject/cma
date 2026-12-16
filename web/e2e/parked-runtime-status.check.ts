import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { environments, resourceRow } from './resource-lifecycle.fixture';

for (const purpose of ['image_rotation', 'revive'] as const) {
  test(`LOCAL parked ${purpose} is visible from the list and explicit retry preserves its intent`, async ({
    page,
    baseURL,
  }, info) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const boundary = new LocalStartup();
    boundary.sandbox = {
      ...boundary.sandbox,
      status: purpose === 'revive' ? 'paused' : 'active',
      lifecycle: {
        pause: { allowed: false },
        revive: { allowed: false },
        result: {
          state: 'failed',
          code: 'runtime_update_parked',
          continuing: false,
          operation_id: 'original-runtime-update',
          started_at: localTime,
          result_due_at: '2026-09-05T00:01:30Z',
          actions: ['observe', 'retire'],
        },
      },
      runtime_update: {
        current_version: 'image-pinned',
        target_version: 'image-pinned',
        retry_target_version: 'image-newer',
        latest_version: 'image-newer',
        state: 'failed',
        can_update: true,
        started_at: localTime,
        update_available: true,
        preserves_home: true,
        failure: { code: 'terminal_validation', message: 'The runtime update stopped safely.' },
      },
    };
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/sandboxes', async (route) => {
      const { runtime_update: omitted, ...summary } = boundary.sandbox;
      void omitted;
      return route.fulfill({ json: { items: [summary] } });
    });
    const detailReads: number[] = [];
    let allowDetails = false;
    await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}`, (route) => {
      detailReads.push(Date.now());
      if (!allowDetails) {
        const { runtime_update: omitted, ...observation } = boundary.sandbox;
        void omitted;
        return route.fulfill({ json: observation });
      }
      return route.fallback();
    });
    const writes: { body: unknown; key?: string }[] = [];
    await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}/runtime-update`, async (route) => {
      const request = route.request();
      writes.push({ body: request.postDataJSON(), key: request.headers()['idempotency-key'] });
      if (writes.length === 1)
        return route.fulfill({
          status: 503,
          json: { code: 'unavailable', detail: 'The response is uncertain.' },
        });
      boundary.sandbox = {
        ...boundary.sandbox,
        revision: boundary.sandbox.revision + 1,
        status: 'rotating',
        runtime_update: {
          ...boundary.sandbox.runtime_update!,
          state: 'updating',
          can_update: false,
          failure: undefined,
        },
        lifecycle: {
          ...boundary.sandbox.lifecycle!,
          operation: {
            op_id: 'successor-runtime-update',
            op_kind: 'update_sandbox_image',
            phase: 'executing',
          },
          result: {
            ...boundary.sandbox.lifecycle!.result!,
            state: 'in_progress',
            code: undefined,
            operation_id: 'successor-runtime-update',
            continuing: true,
            retry_after_seconds: 5,
          },
        },
      };
      return route.fulfill({ status: 202, json: boundary.sandbox });
    });
    await page.goto('/agent-manager');
    await environments(page);
    const row = resourceRow(page, 'sandbox', boundary.sandbox.id);
    await expect(row).toContainText('Update needs attention');
    await expect(
      row.locator('xpath=ancestor::*[contains(@class,"resource-tree__section")]').first(),
    ).toContainText('Needs attention');
    // Navigation already reads each hierarchy once. No extra status lookup,
    // cached Runtime panel or runtime_update field is available in this phase.
    expect(detailReads).toHaveLength(1);
    expect(writes).toEqual([]);
    await page.reload();
    await environments(page);
    await expect(resourceRow(page, 'sandbox', boundary.sandbox.id)).toContainText(
      'Update needs attention',
    );
    allowDetails = true;
    await page.getByRole('button', { name: 'Tasks', exact: true }).click();
    await page.locator('.runtime-attention > summary').click();
    await resourceRow(page, 'agent', boundary.agent.id)
      .getByRole('button', { name: /^Options for/ })
      .click();
    const stop = page.getByRole('menuitem', { name: /^Stop\b/ });
    if (purpose === 'revive') {
      await expect(stop).toHaveAttribute('aria-disabled', 'true');
      await expect(stop).toContainText('Retry runtime update');
    } else {
      await expect(stop).toHaveAttribute('aria-disabled', 'false');
    }
    await page.getByRole('menuitem', { name: /^Retry runtime update/ }).click();
    await expect(page).toHaveURL(`${baseURL}/sandboxes/${boundary.sandbox.id}`);
    expect(writes).toEqual([]);
    const activity = page.getByRole('tabpanel', { name: 'Overview', exact: true });
    if (purpose === 'revive') {
      await expect(activity.getByRole('region', { name: 'Sandbox progress' })).toContainText(
        'Update needs attention',
      );
    } else {
      await expect(activity).toContainText('No Sandbox operation is in progress.');
      await expect(
        page.getByRole('main').locator('header').getByText('Update needs attention', {
          exact: true,
        }),
      ).toBeVisible();
    }
    await expect(page.getByText('Preparation continues if you close this page.')).toHaveCount(0);
    await expect(page.getByText(/Resuming —|recovery is continuing/)).toHaveCount(0);
    await page.getByRole('button', { name: 'Review runtime update', exact: true }).click();
    const runtime = page.getByRole('region', { name: 'Runtime', exact: true });
    await expect(runtime).toBeVisible();
    expect(writes).toEqual([]);
    for (const dark of [true, false]) {
      await page.evaluate(
        (value) => document.body.toggleAttribute('data-ds-dark-theme', value),
        dark,
      );
      await page.screenshot({
        path: info.outputPath(`${purpose}-${dark ? 'dark' : 'light'}.png`),
        fullPage: true,
        animations: 'disabled',
      });
    }
    await runtime.getByRole('button', { name: 'Retry runtime update', exact: true }).click();
    const confirmation = page.getByRole('dialog', {
      name: 'Confirm software update retry',
      exact: true,
    });
    await expect(
      confirmation.getByText('Software version: Not reported', { exact: true }),
    ).toBeVisible();
    await expect(confirmation).not.toContainText('image-newer');
    expect(writes).toEqual([]);
    await confirmation.getByRole('button', { name: 'Confirm retry', exact: true }).click();
    await runtime.getByRole('button', { name: 'Retry update request', exact: true }).click();
    await expect.poll(() => writes.length).toBe(2);
    expect(writes[0]).toEqual(writes[1]);
    expect(writes[0]!.key).toBeTruthy();
    expect(writes[0]!.body).toEqual({ target_version: 'image-newer' });
    await expect(page.getByRole('button', { name: 'Review runtime update' })).toHaveCount(0);
    boundary.sandbox = {
      ...boundary.sandbox,
      status: 'active',
      revision: boundary.sandbox.revision + 1,
      lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
      runtime_update: {
        ...boundary.sandbox.runtime_update!,
        state: 'up_to_date',
        current_version: 'image-newer',
        target_version: 'image-newer',
        update_available: false,
        completed_at: localTime,
      },
    };
    await expect(
      page.getByRole('main').locator('header').getByText('Running', { exact: true }),
    ).toBeVisible();
    await expect(runtime.getByRole('status')).toHaveText('Runtime updated');
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
