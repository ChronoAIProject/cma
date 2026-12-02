import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';
import {
  GENERIC_ROW_CONTROL_NAMES,
  activityPageOne,
  activityPageTwo,
  axStatusTexts,
  chromiumAXTree,
  sandboxPageOne,
  sandboxPageTwo,
} from './operations-activity-sandbox-a11y.fixture';
import { asOf } from '../src/usage/metrics/fixtures.test-support';

test('LOCAL #4918 Operations Activity announces zero-result and recovered filter outcomes in a permanent polite status region', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, [...ADMIN_CAPABILITIES, 'read_user_directory']);

  let gate: { actor: string; wait: Promise<void> } | undefined;
  const unmatchedActor = `actor-${'LongFixtureName'.repeat(15)}`;
  const actorLabel = `Use exact actor ID ${unmatchedActor}`;
  await page.route('**/api/v1/admin/activity/actors**', (route) => route.fulfill({ json: [] }));
  await page.route('**/api/v1/admin/activity?**', async (route) => {
    const url = new URL(route.request().url());
    const actor = url.searchParams.get('actor') ?? '';
    const cursor = url.searchParams.get('cursor');
    if (gate && gate.actor === actor) await gate.wait;
    if (actor === unmatchedActor) {
      return route.fulfill({ json: { items: [], next: null } });
    }
    if (cursor === 'page-2') {
      return route.fulfill({ json: { items: activityPageTwo, next: null } });
    }
    return route.fulfill({ json: { items: activityPageOne, next: 'page-2' } });
  });

  await page.goto('/operations?tab=activity');

  const activity = page.getByRole('region', { name: 'Operator activity' });
  for (const label of ['Entry channel', 'Request result']) {
    await expect(activity.locator('form').getByText(label, { exact: true })).toBeVisible();
    await expect(activity.getByRole('button', { name: label, exact: true })).toBeVisible();
  }
  const liveStatus = activity.locator(
    'p.sr-only[role="status"][aria-live="polite"][aria-atomic="true"]',
  );
  await expect(liveStatus).toHaveCount(1);
  await expect(liveStatus).toHaveText(
    'Showing 2 activity records. Page 1 · Records 1–2 · More records available.',
  );
  const initialStatusNode = await liveStatus.elementHandle();
  expect(initialStatusNode).not.toBeNull();

  if (info.project.name === 'chromium') {
    const statuses = axStatusTexts(await chromiumAXTree(page));
    expect(statuses).toContainEqual({
      live: 'polite',
      atomic: true,
      text: 'Showing 2 activity records. Page 1 · Records 1–2 · More records available.',
    });
  }

  const apply = activity.getByRole('button', { name: 'Apply filters' });
  const runUnmatchedExactActor = async () => {
    const search = activity.getByRole('searchbox', { name: 'Find actor by name or ID' });
    await search.fill(unmatchedActor);
    await page.keyboard.press('Tab');
    const picker = activity.getByRole('button', { name: 'Activity actor' });
    await expect(picker).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(
      page.getByRole('menuitemradio', { name: 'All actors', exact: true }),
    ).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(page.getByRole('menuitemradio', { name: actorLabel, exact: true })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(picker).toBeFocused();
    await expect(picker).toHaveAttribute('title', `Activity actor: ${actorLabel}`);
    await expect
      .poll(() =>
        picker.evaluate((button) => {
          const anchor = button.getBoundingClientRect();
          const caret = button.querySelector('svg')!.getBoundingClientRect();
          const form = button.closest('form')!.getBoundingClientRect();
          return anchor.right <= form.right + 1 && caret.right <= anchor.right;
        }),
      )
      .toBe(true);

    let release!: () => void;
    gate = {
      actor: unmatchedActor,
      wait: new Promise<void>((resolve) => {
        release = resolve;
      }),
    };
    await apply.focus();
    await apply.press('Enter');
    await expect(apply).toBeFocused();
    // Stale count clears while the filtered query is in flight.
    await expect(liveStatus).toHaveText('');
    gate = undefined;
    release();

    await expect(
      activity.getByText('No records match these filters.', { exact: true }),
    ).toBeVisible();
    await expect(
      activity.getByText('Page 1 · 0 records · Last page', { exact: true }),
    ).toBeVisible();
    await expect(apply).toBeFocused();
    await expect(liveStatus).toHaveText(
      'No activity records match these filters. Page 1 · 0 records · Last page.',
    );
    await expect(picker).toBeInViewport({ ratio: 1 });
    expect(await liveStatus.evaluate((node, initial) => node === initial, initialStatusNode)).toBe(
      true,
    );
    await expect(activity.getByRole('button', { name: 'Previous page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await expect(activity.getByRole('button', { name: 'Next page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    if (info.project.name === 'chromium') {
      const statuses = axStatusTexts(await chromiumAXTree(page));
      expect(statuses).toContainEqual({
        live: 'polite',
        atomic: true,
        text: 'No activity records match these filters. Page 1 · 0 records · Last page.',
      });
    }
  };

  await runUnmatchedExactActor();

  // Recover via All actors and verify stale zero-match copy clears before announcing restored records.
  await activity.getByRole('button', { name: 'Activity actor' }).click();
  await page.getByRole('menuitemradio', { name: 'All actors', exact: true }).click();
  let releaseRecovery!: () => void;
  gate = {
    actor: '',
    wait: new Promise<void>((resolve) => {
      releaseRecovery = resolve;
    }),
  };
  await apply.focus();
  await apply.press('Enter');
  await expect(apply).toBeFocused();
  await expect(liveStatus).toHaveText('');
  gate = undefined;
  releaseRecovery();

  await expect(activity.getByRole('cell', { name: 'Morgan Park' })).toBeVisible();
  await expect(apply).toBeFocused();
  await expect(liveStatus).toHaveText(
    'Showing 2 activity records. Page 1 · Records 1–2 · More records available.',
  );
  expect(await liveStatus.evaluate((node, initial) => node === initial, initialStatusNode)).toBe(
    true,
  );

  // Previous/Next pagination continues to work and updates the polite status announcement.
  await activity.getByRole('button', { name: 'Next page' }).click();
  await expect(activity.getByRole('cell', { name: 'req-a11y-3' })).toBeVisible();
  await expect(liveStatus).toHaveText(
    'Showing 1 activity record. Page 2 · Records 3–3 · Last page.',
  );
  await activity.getByRole('button', { name: 'Previous page' }).click();
  await expect(activity.getByRole('cell', { name: 'req-a11y-1' })).toBeVisible();
  await expect(liveStatus).toHaveText(
    'Showing 2 activity records. Page 1 · Records 1–2 · More records available.',
  );

  // Repeat the unmatched actor query to confirm repeatable re-announcement on the same live region.
  await runUnmatchedExactActor();

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL Operations Activity explains retention and keeps focus during a permission refusal', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, [...ADMIN_CAPABILITIES]);
  let refuse: (() => void) | undefined;
  let blockRefresh = false;
  await page.route('**/api/v1/admin/activity?**', async (route) => {
    if (blockRefresh) {
      await new Promise<void>((resolve) => {
        refuse = resolve;
      });
      return route.fulfill({
        status: 403,
        contentType: 'application/problem+json',
        json: { status: 403, title: 'Forbidden', code: 'forbidden', detail: 'Permission denied' },
      });
    }
    const query = new URL(route.request().url()).searchParams;
    const boundarySelected = query.has('recorded_from');
    return route.fulfill({
      json: {
        items: [{ ...activityPageOne[0], recorded_at: '2026-01-03T00:00:00Z' }],
        next: null,
        coverage: {
          status: 'unknown',
          scope: 'request_audit',
          retention_days: 30,
          policy_retained_from: '2026-01-01T00:00:00Z',
          effective_retention_verified: false,
          gaps: boundarySelected ? ['legacy_unknown', 'retention_boundary'] : ['legacy_unknown'],
        },
      },
    });
  });
  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  const note = activity.getByRole('complementary', { name: 'Activity coverage and retention' });
  await expect(note.getByText('Request audit coverage is unverified.')).toBeVisible();
  await expect(note.getByText(/some records may have expired/i)).toHaveCount(0);

  await activity.getByLabel('Recorded from (SGT)').fill('2025-12-01T12:00');
  const apply = activity.getByRole('button', { name: 'Apply filters' });
  await apply.press('Enter');
  await expect(apply).toBeFocused();
  await expect(note.getByText(/configured retention is 30 days/i)).toBeVisible();
  await expect(note.getByText('Effective storage retention is unverified.')).toBeVisible();
  await expect(note.getByText(/some records may have expired/i)).toBeVisible();
  await note.scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('retention-boundary.png') });

  blockRefresh = true;
  const refresh = activity.getByRole('button', { name: 'Refresh records' });
  await refresh.press('Enter');
  await expect(refresh).toBeFocused();
  await expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await expect.poll(() => refuse !== undefined).toBe(true);
  const detail = activity.locator('summary').filter({ hasText: 'Event time (SGT)' });
  await detail.focus();
  await expect(detail).toBeFocused();
  refuse?.();
  await expect(
    activity.getByText('This account does not have permission for this operation.'),
  ).toBeVisible();
  await expect(note).toHaveCount(0);
  await expect(detail).toHaveCount(0);
  await expect(refresh).toBeFocused();
  await page.screenshot({ path: info.outputPath('retention-permission-refusal.png') });
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4922 Operations Sandboxes & usage exposes unique row-control accessible names across sorting, filtering, pagination, and refresh', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [...sandboxPageOne];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await new LocalUsageFilterOptions().route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  // Override the sandboxes page endpoint to support sorting, filtering, and multi-page collisions.
  await page.route('**/api/v1/admin/usage/metrics/reports/*/sandboxes**', async (route) => {
    const url = new URL(route.request().url());
    const reportId = url.pathname.split('/reports/')[1]?.split('/')[0] ?? '';
    const report = metrics.reports.get(reportId);
    const owner = report?.query.filters.owner ?? null;
    const cursor = url.searchParams.get('cursor');
    const order = url.searchParams.get('order') ?? 'desc';

    if (owner) {
      const filtered = sandboxPageOne.filter((row) => row.owner.subject === owner);
      return route.fulfill({
        json: {
          report_id: reportId,
          as_of: asOf,
          items: order === 'asc' ? [...filtered].reverse() : filtered,
          next: null,
          total_count: filtered.length,
        },
      });
    }
    if (cursor === 'page-two') {
      return route.fulfill({
        json: {
          report_id: reportId,
          as_of: asOf,
          items: sandboxPageTwo,
          next: null,
          total_count: sandboxPageOne.length + sandboxPageTwo.length,
        },
      });
    }
    const items = order === 'asc' ? [...sandboxPageOne].reverse() : sandboxPageOne;
    return route.fulfill({
      json: {
        report_id: reportId,
        as_of: asOf,
        items,
        next: 'page-two',
        total_count: sandboxPageOne.length + sandboxPageTwo.length,
      },
    });
  });

  const verifyUniqueRowControls = async (expectedIdentities: readonly string[]) => {
    const table = page.getByRole('table', { name: 'Sandboxes and allocated usage' });
    await expect(table).toBeVisible();
    for (const identity of expectedIdentities) {
      await expect(
        table.getByRole('button', { name: `Copy Sandbox ID for ${identity}`, exact: true }),
      ).toBeVisible();
      await expect(
        table.getByRole('button', { name: `Retire ${identity}`, exact: true }),
      ).toBeVisible();
      await expect(
        table.getByRole('button', { name: `Runtime details for ${identity}`, exact: true }),
      ).toBeVisible();
    }

    const domControls = await table.locator('tbody button, tbody summary').evaluateAll((elements) =>
      elements.map((element) => ({
        visible: (element.textContent ?? '').trim(),
        ariaLabel: element.getAttribute('aria-label'),
        name: (element.getAttribute('aria-label') ?? element.textContent ?? '').trim(),
      })),
    );
    const domNames = domControls.map((control) => control.name);
    expect(new Set(domNames).size).toBe(domNames.length);
    for (const control of domControls) {
      expect(GENERIC_ROW_CONTROL_NAMES.has(control.name)).toBe(false);
      if (control.visible && control.ariaLabel) {
        // WCAG 2.5.3 Label in Name: programmatic name starts with the concise visible label.
        expect(control.ariaLabel.startsWith(control.visible)).toBe(true);
      }
    }

    if (info.project.name === 'chromium') {
      const axNodes = await chromiumAXTree(page);
      const axControls = axNodes
        .filter(
          (node) => node.role?.value === 'button' || node.role?.value === 'DisclosureTriangle',
        )
        .map((node) => ({
          role: String(node.role?.value ?? ''),
          name: String(node.name?.value ?? '').trim(),
        }));

      const rowButtonNames = axControls
        .filter(
          (node) =>
            node.role === 'button' &&
            (node.name.startsWith('Copy Sandbox ID') ||
              node.name.startsWith('Copy Owner ID') ||
              node.name.startsWith('Copy runtime image') ||
              node.name.startsWith('Retire') ||
              node.name.startsWith('Runtime details')),
        )
        .map((node) => node.name);
      expect(new Set(rowButtonNames).size).toBe(rowButtonNames.length);
      for (const name of rowButtonNames) expect(GENERIC_ROW_CONTROL_NAMES.has(name)).toBe(false);
      for (const identity of expectedIdentities) {
        expect(rowButtonNames).toContain(`Copy Sandbox ID for ${identity}`);
        expect(rowButtonNames).toContain(`Retire ${identity}`);
        expect(rowButtonNames).toContain(`Runtime details for ${identity}`);
      }

      const allDisclosureNames = axControls
        .filter((node) => node.role === 'DisclosureTriangle')
        .map((node) => node.name);
      expect(new Set(allDisclosureNames).size).toBe(allDisclosureNames.length);
      for (const name of allDisclosureNames)
        expect(GENERIC_ROW_CONTROL_NAMES.has(name)).toBe(false);

      const rowDisclosureNames = allDisclosureNames.filter(
        (name) =>
          name.startsWith('Details ·') ||
          name.startsWith('Missing intervals confirmed for ') ||
          name.startsWith('Coverage unverified for ') ||
          name.startsWith('Coverage verified for '),
      );
      expect(rowDisclosureNames).toHaveLength(expectedIdentities.length * 2);
      for (const identity of expectedIdentities) {
        expect(rowDisclosureNames.some((name) => name.endsWith(` for ${identity}`))).toBe(true);
      }
    }
  };

  const pageOneIdentities = [
    'Research Sandbox (1111aaaa)',
    'Research Sandbox (2222bbbb)',
    'Build Sandbox',
    'Unnamed Sandbox (4444dddd)',
  ];
  const pageTwoIdentities = ['Shared Batch (5555eeee)', 'Shared Batch (6666ffff)'];

  await page.goto('/operations?tab=sandboxes');
  await verifyUniqueRowControls(pageOneIdentities);

  // Expand Details on both colliding rows and confirm Owner ID / runtime image copy names stay unique.
  const table = page.getByRole('table', { name: 'Sandboxes and allocated usage' });
  await table
    .locator('summary[aria-label="Details · 1 Agent for Research Sandbox (1111aaaa)"]')
    .click();
  await table
    .locator('summary[aria-label="Details · 1 Agent for Research Sandbox (2222bbbb)"]')
    .click();
  await verifyUniqueRowControls(pageOneIdentities);

  // Activating Retire on the second colliding Sandbox targets its exact ID.
  await table
    .getByRole('button', { name: 'Retire Research Sandbox (2222bbbb)', exact: true })
    .click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('sbx_00000000000000002222bbbb');
  await dialog.getByRole('button', { name: 'Cancel' }).click();

  // Sorting preserves unique row-control names.
  if (page.viewportSize()!.width === 390) {
    await page.getByRole('button', { name: 'Sort usage inventory' }).click();
    await page.getByRole('menuitemradio', { name: 'Sandbox name', exact: true }).click();
  } else {
    await page.getByRole('button', { name: 'Sort by Sandbox ascending' }).click();
  }
  await expect(page.getByRole('columnheader', { name: 'Sandbox' })).toHaveAttribute(
    'aria-sort',
    'ascending',
  );
  await verifyUniqueRowControls(pageOneIdentities);

  // Pagination preserves unique row-control names on subsequent pages.
  await page.getByRole('button', { name: 'Next usage page' }).click();
  await verifyUniqueRowControls(pageTwoIdentities);
  await page.getByRole('button', { name: 'Previous usage page' }).click();
  await verifyUniqueRowControls(pageOneIdentities);

  // Filtering by Owner preserves unique row-control names for colliding matches, and clearing restores all rows.
  await page.getByRole('button', { name: 'Owner: Everyone' }).click();
  await page
    .getByRole('menuitemradio', { name: /Alex Chen/ })
    .first()
    .click();
  await page.getByRole('button', { name: 'Apply usage filters' }).click();
  await verifyUniqueRowControls(['Research Sandbox (1111aaaa)', 'Research Sandbox (2222bbbb)']);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await verifyUniqueRowControls(pageOneIdentities);

  // Report refresh and full reload preserve unique row-control names.
  await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
  await verifyUniqueRowControls(pageOneIdentities);
  await page.reload();
  await verifyUniqueRowControls(pageOneIdentities);

  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});
