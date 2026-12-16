import { test, expect } from '@playwright/test';
import type { Launch } from '../src/api-client/index';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { noEffects } from './resource-lifecycle.fixture';

test('LOCAL a Launch refused by the Sandbox cutoff stays terminal through refresh and reload', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const original = recorded<Launch>('launches.json', 'launch-ready-create');
  const record: Launch = {
    ...original,
    state: 'failed_terminal',
    failure: {
      code: 'sandbox_limit_reached',
      safe_detail: 'Sandbox limit reached',
      retryable: false,
      occurred_at: original.updated_at,
    },
    review: { needs: [], can_start_now: false },
    steps: original.steps.map((step) =>
      step.key === 'sandbox' ? { ...step, status: 'failed' } : step,
    ),
  };
  let reads = 0;
  await page.route(`**/api/v1/launches/${record.id}`, (route) => {
    expect(route.request().method()).toBe('GET');
    reads++;
    return route.fulfill({ json: record });
  });
  await page.clock.install();
  await page.goto(`/launches/${record.id}`);
  const check = page.getByRole('button', { name: 'Check again', exact: true });
  await expect(check).toBeVisible();
  await expect(page.getByRole('status').filter({ hasText: "Didn't work" })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Continue', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Start over', exact: true })).toBeEnabled();
  const beforeRefresh = reads;
  await check.click();
  await expect.poll(() => reads).toBeGreaterThan(beforeRefresh);
  await page.reload();
  await expect(check).toBeVisible();
  await expect(page.getByRole('status').filter({ hasText: "Didn't work" })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Continue', exact: true })).toHaveCount(0);
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.getByRole('button', { name: 'Copy support code', exact: true }).click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(record.id);
  const settledReads = reads;
  await page.clock.runFor(30_000);
  await page.waitForLoadState('networkidle');
  expect(reads).toBe(settledReads);
  await expect(page).toHaveURL(`/launches/${record.id}`);
  noEffects(boundary);
});

for (const width of [1440, 390]) {
  for (const surface of ['launch', 'sandbox'] as const) {
    test(`LOCAL live restore progress on ${surface} at ${width}px`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.clock.install();
      const boundary = new LocalStartup();
      const startedAt = new Date(Date.now() - 185_000).toISOString();
      const operation = {
        op_id: 'resume-fixture',
        op_kind: 'revive_sandbox' as const,
        phase: 'executing' as const,
      };
      boundary.sandbox = {
        ...boundary.sandbox,
        status: 'reviving',
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          operation,
          result: {
            state: 'in_progress',
            operation_id: operation.op_id,
            started_at: startedAt,
            continuing: true,
            actions: ['observe'],
          },
        },
      };
      await boundary.route(page, baseURL!);
      const original = recorded<Launch>('launches-state.json', 'launch-state-repeat-new');
      const record: Launch = {
        ...original,
        steps: original.steps.map((step) =>
          step.key === 'sandbox' ? { ...step, status: 'running' } : step,
        ),
        state: 'sandbox_pending',
        blocked_reason: { type: 'sandbox_paused_reviving' },
        resolution: {
          sandbox: { state: 'reused', id: boundary.sandbox.id },
          workspace: { state: 'pending' },
          agent: { state: 'pending' },
          choice_required: false,
        },
      };
      await page.route('**/api/v1/launches/lch_contract', (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({ json: record });
      });
      await page.route('**/api/v1/agui/launches/**', (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({ status: 503, json: { title: 'Stream unavailable' } });
      });
      await page.goto(
        surface === 'launch' ? '/launches/lch_contract' : `/sandboxes/${boundary.sandbox.id}`,
      );
      if (surface === 'sandbox')
        await page.getByRole('button', { name: 'View progress', exact: true }).click();
      const activity = page.getByRole('button', { name: 'Activity details', exact: true });
      if (surface === 'launch') {
        const timeline = page.locator('.public-timeline');
        await expect(timeline.getByText(/Elapsed: 3m/)).toBeVisible();
        const position = await timeline.boundingBox();
        await activity.click();
        await expect(page.getByRole('dialog', { name: 'Sandbox progress' })).toBeVisible();
        expect(await timeline.boundingBox()).toEqual(position);
        await page.keyboard.press('Escape');
        await expect(activity).toBeFocused();
        expect(await timeline.boundingBox()).toEqual(position);
        await activity.click();
      }
      const progress = page.getByRole('region', { name: 'Sandbox progress' });
      await expect(progress).toBeVisible();
      await expect(progress.getByText(/Elapsed: 3m/)).toBeVisible();
      await expect(
        progress.getByText('The Sandbox is carrying out the recorded operation.'),
      ).toBeVisible();
      if (surface === 'launch') await progress.getByText('Activity details').click();
      await expect(progress.getByText('In progress', { exact: true })).toBeVisible();
      await expect(progress.getByText('Done', { exact: true })).toHaveCount(0);
      for (const dark of [false, true]) {
        await page.evaluate(
          (value) => document.body.toggleAttribute('data-ds-dark-theme', value),
          dark,
        );
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`restore-${surface}-${width}-${dark ? 'dark' : 'light'}.png`),
          fullPage: true,
        });
      }
      let failReads = true;
      await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}`, (route) => {
        expect(route.request().method()).toBe('GET');
        return failReads
          ? route.fulfill({ status: 503, json: { title: 'Temporarily unavailable' } })
          : route.fulfill({ json: boundary.sandbox });
      });
      // Run the normal poll and its recovery delay without waiting in real time.
      await page.clock.runFor(2000);
      await expect(progress.getByText(/Status updates interrupted/)).toBeVisible();
      await expect(progress.getByText('Last confirmed stage', { exact: true })).toBeVisible();
      failReads = false;
      boundary.sandbox = {
        ...boundary.sandbox,
        lifecycle: {
          ...boundary.sandbox.lifecycle!,
          operation: { ...operation, phase: 'fencing_rollback' },
        },
      };
      await page.clock.runFor(5000);
      await expect(
        progress.getByText('The environment is returning to a safe state.', { exact: true }),
      ).toBeVisible();
      await expect(progress.getByRole('listitem')).toContainText('Recovering environment');
      await expect(progress.getByText('Done', { exact: true })).toHaveCount(0);
      await expect(progress.getByText('In progress', { exact: true })).toBeVisible();
      await expect(progress.getByText(/Status updates interrupted/)).toHaveCount(0);
      await page.reload();
      if (surface === 'launch') await activity.click();
      await expect(progress).toBeVisible();
      await expect(progress.getByText(/Elapsed: 3m/)).toBeVisible();
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
