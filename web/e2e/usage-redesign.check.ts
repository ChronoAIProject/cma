import { test, expect } from '@playwright/test';
import { registerUsageRedesignCases } from './redesign-usage.cases';

import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { asOf, metricRow } from '../src/usage/metrics/fixtures.test-support';

registerUsageRedesignCases();

for (const admin of [false, true]) {
  test(`LOCAL allocated sorting keeps API pagination and confirmed missing intervals for admin=${admin}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    const values = [8.165, 14.729, 37.688, 47.935, 0, 8.165, 8.1654];
    const rows = Array.from({ length: 61 }, (_, n) => ({
      ...metricRow,
      sandbox_id: `sort-${String(n).padStart(3, '0')}`,
      name: `Subtotal ${String(n).padStart(3, '0')}`,
      allocated_period: {
        ...metricRow.allocated_period,
        cpu_core_hours: values[n % 7]!,
        memory_gib_hours: values[(n * 3 + 1) % 7]!,
        disk_gib_hours: values[(n * 5 + 2) % 7]!,
        complete: n % 2 === 0,
        unknown_seconds: n % 2 === 0 ? 0 : 600,
      },
    }));
    metrics.presentationRows = rows;
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(
      page,
      admin ? ['use_own_sandboxes', 'read_all_sandboxes'] : ['use_own_sandboxes'],
    );
    const reads: URL[] = [];
    let delivered = rows.slice(0, 50);
    await page.route(/\/usage\/metrics\/reports\/[^/]+\/sandboxes\?/, async (route) => {
      const url = new URL(route.request().url());
      reads.push(url);
      const reportId = url.pathname.split('/reports/')[1]!.split('/')[0]!;
      const sort = url.searchParams.get('sort')!;
      const order = url.searchParams.get('order')!;
      const field =
        sort === 'allocated_cpu_core_hours'
          ? 'cpu_core_hours'
          : sort === 'allocated_memory_gib_hours'
            ? 'memory_gib_hours'
            : 'disk_gib_hours';
      const ordered = [...rows].sort(
        (a, b) =>
          (order === 'asc' ? 1 : -1) *
          (a.allocated_period[field] - b.allocated_period[field] ||
            a.sandbox_id.localeCompare(b.sandbox_id)),
      );
      const cursor = url.searchParams.get('cursor');
      if (cursor) expect(cursor).toBe(`${reportId}:${sort}:${order}:50`);
      expect(url.searchParams.get('limit')).toBe('50');
      const offset = cursor ? 50 : 0;
      delivered = ordered.slice(offset, offset + 50);
      await route.fulfill({
        json: {
          report_id: reportId,
          as_of: metrics.reports.get(reportId)!.as_of,
          items: delivered,
          total_count: rows.length,
          next: offset === 0 ? `${reportId}:${sort}:${order}:50` : null,
        },
      });
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(admin ? '/operations?tab=sandboxes' : '/usage');
    const surface = admin
      ? page.getByRole('region', { name: 'Sandbox resource dashboard' })
      : page.getByRole('dialog', { name: 'Your usage' });
    const table = surface.getByRole('table', { name: 'Sandbox inventory' });
    const assertPage = async (sort: string, order: string, second: boolean, reportId?: string) => {
      await expect
        .poll(() => {
          const url = reads.at(-1);
          return {
            sort: url?.searchParams.get('sort'),
            order: url?.searchParams.get('order'),
            second: url?.searchParams.has('cursor'),
            reportMatches: !reportId || url?.pathname.includes(`/reports/${reportId}/`),
          };
        })
        .toEqual({ sort, order, second, reportMatches: true });
      await expect(table).not.toHaveAttribute('aria-busy', 'true');
      await expect(table.getByRole('button', { name: /^Subtotal / })).toHaveText(
        delivered.map((row) => row.name),
      );
      for (const complete of [false, true]) {
        const row = delivered.find((item) => item.allocated_period.complete === complete);
        if (!row) continue;
        await table.getByRole('button', { name: row.name, exact: true }).click();
        const details = surface.getByRole('region', { name: 'Sandbox usage details' });
        const result = complete ? 'Coverage verified' : 'Missing intervals confirmed';
        await expect(details.getByText(result, { exact: true })).toBeVisible();
        await details.getByRole('button', { name: 'Close usage details' }).click();
        await expect(details).toHaveCount(0);
      }
      return delivered.map((row) => row.sandbox_id);
    };
    await expect(table.getByRole('button', { name: /^Subtotal / })).toHaveCount(50);
    for (const [sort, option] of [
      ['allocated_cpu_core_hours', 'Allocated CPU'],
      ['allocated_memory_gib_hours', 'Allocated memory'],
      ['allocated_disk_gib_hours', 'Allocated disk'],
    ] as const) {
      await surface.getByRole('button', { name: 'Sort usage inventory' }).click();
      await page.getByRole('option', { name: option, exact: true }).click();
      for (const order of ['asc', 'desc']) {
        const first = await assertPage(sort, order, false);
        await surface.getByRole('button', { name: 'Next usage page' }).click();
        const last = await assertPage(sort, order, true);
        expect(new Set([...first, ...last]).size).toBe(61);
        await expect(surface.getByRole('button', { name: 'Next usage page' })).toBeDisabled();
        if (order === 'asc')
          await surface.getByRole('button', { name: 'Sort descending', exact: true }).click();
      }
    }
    const oldReport = metrics.creates.at(-1)!.id;
    await surface.getByRole('button', { name: 'Refresh usage', exact: true }).click();
    await expect.poll(() => metrics.creates.at(-1)!.id).not.toBe(oldReport);
    await assertPage('allocated_disk_gib_hours', 'desc', true, metrics.creates.at(-1)!.id);
    expect(reads.every((url) => url.pathname.includes('/admin/') === admin)).toBe(true);
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
  });
}

for (const admin of [false, true]) {
  test(`LOCAL allocation coverage follows refresh and filters in ${admin ? 'operations' : 'personal usage'}`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    const options = new LocalUsageFilterOptions();
    let daily = {
      ...metricRow.allocated_period,
      complete: false,
      unknown_seconds: 0,
      projected_tail_seconds: 173040,
    };
    metrics.allocatedPeriod = (query) =>
      query.filters?.sandbox_id
        ? { ...daily, complete: true, unknown_seconds: 0, projected_tail_seconds: 0 }
        : query.to! - query.from! > 86400
          ? { ...daily, unknown_seconds: 0, projected_tail_seconds: 0 }
          : daily;
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(
      page,
      admin ? ['use_own_sandboxes', 'read_all_sandboxes'] : ['use_own_sandboxes'],
    );
    if (admin) await options.route(page);
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(admin ? '/operations?tab=sandboxes' : '/usage');
    const surface = admin
      ? page.getByRole('region', { name: 'Sandbox resource dashboard' })
      : page.getByRole('dialog', { name: 'Your usage' });
    const assertHistory = async (badge: string, missing: string, projected: string) => {
      await surface.getByRole('tab', { name: 'Resource usage', exact: true }).click();
      const resources = surface.getByRole('region', {
        name: 'Allocated resource-hours',
        exact: true,
      });
      await expect(resources.getByText(badge, { exact: true })).toBeVisible();
      const explain = resources.getByRole('button', { name: 'How this is calculated' });
      await explain.click();
      const method = page.getByRole('dialog', { name: 'How this is calculated' });
      await expect(method.getByText('Missing time').locator('..').locator('dd')).toHaveText(
        missing === 'None confirmed' ? 'Unverified' : missing,
      );
      await expect(method.getByText('Estimated time').locator('..').locator('dd')).toHaveText(
        projected,
      );
      await expect(method.getByText(/Times are summed across Sandboxes/)).toBeVisible();
      await expect(method.getByText(/No missing interval has been established/)).toHaveCount(
        badge === 'Coverage unverified' ? 1 : 0,
      );
      if (badge === 'Missing intervals confirmed') {
        await expect(method.getByText(/Missing intervals are excluded.*unknown/)).toBeVisible();
      }
      await page.keyboard.press('Escape');
      await expect(method).toHaveCount(0);
      await expect(explain).toBeFocused();
    };
    await expect(surface.getByRole('button', { name: 'Usage time range' })).toContainText(
      'Last 24 hours',
    );
    await expect(
      surface.getByRole('button', {
        name: admin ? 'Sandbox: All Sandboxes' : 'Sandbox: All my Sandboxes',
      }),
    ).toBeVisible();
    await assertHistory('Coverage unverified', 'None confirmed', '2d 4m');
    await page.screenshot({ path: info.outputPath('projected-history.png') });
    await page.reload();
    await assertHistory('Coverage unverified', 'None confirmed', '2d 4m');
    daily = { ...daily, unknown_seconds: 3600, projected_tail_seconds: 120 };
    await surface.getByRole('button', { name: 'Refresh usage', exact: true }).click();
    await assertHistory('Missing intervals confirmed', '1h', '2m');
    await surface.getByRole('button', { name: 'Usage time range' }).click();
    await page.getByRole('option', { name: 'Last 7 days', exact: true }).click();
    await assertHistory('Coverage unverified', 'None confirmed', 'None');
    expect(metrics.creates.at(-1)!.input.to! - metrics.creates.at(-1)!.input.from!).toBe(604800);
    await surface
      .getByRole('button', { name: admin ? 'Sandbox: All Sandboxes' : 'Sandbox: All my Sandboxes' })
      .click();
    if (admin) {
      await page.getByRole('menuitemradio', { name: 'Research 00000', exact: true }).click();
    } else {
      await surface.getByRole('button', { name: 'Choose sandbox' }).click();
      await page
        .getByRole('listbox', { name: 'Choose sandbox', exact: true })
        .getByRole('option', { name: /^Research Sandbox \(/ })
        .click();
    }
    await assertHistory('Coverage verified', 'None', 'None');
    expect(metrics.creates.at(-1)!.input.filters?.sandbox_id).toBe(
      admin ? options.rows[0]!.value : metricRow.sandbox_id,
    );
    metrics.allocatedPeriod = () => ({
      ...daily,
      complete: true,
      unknown_seconds: 0,
      projected_tail_seconds: 60,
    });
    await surface.getByRole('button', { name: 'Refresh usage', exact: true }).click();
    await assertHistory('Coverage verified', 'None', '1m');
    expect(metrics.creates.every((read) => read.admin === admin)).toBe(true);
    if (!admin) expect(metrics.creates.every((read) => !read.input.filters?.owner)).toBe(true);
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
  });

  for (const theme of ['light', 'dark']) {
    for (const width of [1440, 390]) {
      test(`LOCAL allocated redesign ${admin ? 'operations' : 'personal'} ${theme} ${width}`, async ({
        page,
        baseURL,
      }, info) => {
        const boundary = new LocalStartup();
        const metrics = new LocalUsageMetrics();
        metrics.presentationRows = [
          {
            ...metricRow,
            sandbox_id: 'sbx_fixture_research_0123456789',
            name: 'Research workspace',
            owner: { subject: 'fixture-owner-a', display_name: 'Fixture owner A' },
            runtime_version: `registry.example.test/cma/runtime:stable@sha256:${'a'.repeat(64)}`,
            allocated_period: {
              ...metricRow.allocated_period,
              cpu_core_hours: 36,
              memory_gib_hours: 72,
              disk_gib_hours: 480,
              unknown_seconds: 5400,
              projected_tail_seconds: 120,
            },
          },
          {
            ...metricRow,
            sandbox_id: 'sbx_fixture_build_0123456789',
            name: 'Build and test',
            owner: { subject: 'fixture-owner-a', display_name: 'Fixture owner A' },
            runtime_version: 'runtime:stable',
            allocated_period: {
              ...metricRow.allocated_period,
              cpu_core_hours: 18,
              memory_gib_hours: 36,
              disk_gib_hours: 240,
              complete: true,
              unknown_seconds: 0,
              projected_tail_seconds: 60,
            },
          },
          {
            ...metricRow,
            sandbox_id: 'sbx_fixture_review_0123456789',
            name: 'Review workspace',
            owner: { subject: 'fixture-owner-b', display_name: 'Fixture owner B' },
            status: 'paused',
            allocation: { cpu_cores: 0, memory_bytes: 0, disk_bytes: 20 * 2 ** 30 },
            allocated_period: {
              ...metricRow.allocated_period,
              cpu_core_hours: 8,
              memory_gib_hours: 16,
              disk_gib_hours: 480,
              complete: true,
              unknown_seconds: 0,
              projected_tail_seconds: 30,
            },
          },
          {
            ...metricRow,
            sandbox_id: 'sbx_fixture_archive_0123456789',
            name: 'Documentation',
            owner: { subject: 'fixture-owner-b', display_name: 'Fixture owner B' },
            status: 'paused',
            allocation: { cpu_cores: 0, memory_bytes: 0, disk_bytes: 10 * 2 ** 30 },
            allocated_period: {
              ...metricRow.allocated_period,
              cpu_core_hours: 4,
              memory_gib_hours: 8,
              disk_gib_hours: 120,
              complete: true,
              unknown_seconds: 0,
              projected_tail_seconds: 0,
            },
          },
        ];
        await boundary.route(page, baseURL!);
        await metrics.route(page);
        await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        await page.setViewportSize({ width, height: 1000 });
        await page.goto(admin ? '/operations?tab=sandboxes' : '/usage');
        const surface = admin
          ? page.getByRole('region', { name: 'Sandbox resource dashboard' })
          : page.getByRole('dialog', { name: 'Your usage' });
        await surface.getByRole('tab', { name: 'Resource usage', exact: true }).click();
        const chart = surface.getByRole('region', { name: 'Allocation comparison chart' });
        await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(4);
        await expect(surface.getByRole('region', { name: 'Measured resource charts' })).toHaveCount(
          0,
        );
        const filters = surface.getByRole('form', { name: 'Usage filters' });
        const apply = filters.getByRole('button', { name: 'Apply usage filters' });
        await expect(apply).toHaveCount(0);
        await expect(filters.getByRole('button', { name: 'Clear filters' })).toBeVisible();
        if (width === 390) {
          const more = filters.getByRole('button', { name: 'More filters' });
          await expect(more).toHaveAttribute('aria-expanded', 'false');
          await more.click();
          await expect(
            filters.getByRole('button', {
              name: admin ? 'Usage Sandbox status' : 'Sandbox: All my Sandboxes',
            }),
          ).toBeVisible();
        }
        if (!admin) {
          await expect(filters.getByRole('button', { name: 'Usage Sandbox status' })).toHaveCount(
            0,
          );
          await expect(
            filters.getByRole('searchbox', { name: 'Sandbox name or ID starts with' }),
          ).toBeVisible();
        }
        const controls = filters.locator('.usage-filter-control, .usage-discovery-control');
        await expect
          .poll(() =>
            controls.evaluateAll((nodes) =>
              nodes.every((node) => Math.abs(node.getBoundingClientRect().height - 44) < 1),
            ),
          )
          .toBe(true);
        if (width === 1440)
          await expect
            .poll(() =>
              controls.evaluateAll(
                (nodes) =>
                  new Set(nodes.map((node) => Math.round(node.getBoundingClientRect().y))).size,
              ),
            )
            .toBe(1);
        const refresh = surface.getByRole('button', { name: 'Refresh usage', exact: true });
        const heading = surface.getByRole('heading', { name: 'Allocation overview' });
        if (width === 1440)
          await expect
            .poll(async () => {
              const button = (await refresh.boundingBox())!;
              const title = (await heading.boundingBox())!;
              return Math.abs(button.y + button.height / 2 - title.y - title.height / 2);
            })
            .toBeLessThan(2);
        await expect(
          chart.locator('text > title').filter({ hasText: 'Research workspace' }),
        ).toHaveCount(1);
        const scroll = admin ? page.locator('.operator-scroll') : surface.locator('.modal__body');
        await scroll.evaluate((node) => node.scrollTo(0, 0));
        await page.screenshot({ path: info.outputPath('overview.png'), animations: 'disabled' });
        await chart.evaluate((node) => node.scrollIntoView({ block: 'start' }));
        await expect(chart.locator('.recharts-bar-rectangle').first()).toBeVisible();
        await page.screenshot({ path: info.outputPath('chart.png'), animations: 'disabled' });
        const table = surface.getByRole('table', { name: 'Sandbox inventory' });
        await surface.getByRole('tab', { name: 'Sandboxes', exact: true }).click();
        await table.scrollIntoViewIfNeeded();
        expect(await table.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
        expect(await scroll.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(
          true,
        );
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
        ).toBe(true);
        await page.screenshot({ path: info.outputPath('inventory.png'), animations: 'disabled' });
        await surface.getByRole('tab', { name: 'Resource usage', exact: true }).click();
        await surface.getByText('View allocation chart data', { exact: true }).focus();
        await page.keyboard.press('Enter');
        await expect(surface.getByRole('table', { name: 'Allocation chart data' })).toBeVisible();
        await surface.getByRole('tab', { name: 'Sandboxes', exact: true }).click();
        await table
          .getByRole('button', { name: /^Details for / })
          .first()
          .click();
        await expect(
          page.getByRole('button', { name: 'Copy runtime image' }).first(),
        ).toBeVisible();
        expect(await scroll.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(
          true,
        );
        expect(metrics.reads.filter((url) => url.pathname.endsWith('/series'))).toHaveLength(0);
        expect(boundary.writes).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    }
  }
}

test('LOCAL Usage count copy follows applied searches through one, zero and multiple results', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  const rows = [
    { ...metricRow, status: 'paused' as const },
    { ...metricRow, sandbox_id: 'sbx-build', name: 'Build Sandbox', status: 'paused' as const },
  ];
  const matching = (search = '') =>
    rows.filter((row) => row.name.toLowerCase().includes(search.toLowerCase()));
  metrics.summaryCount = (query) => matching(query.filters?.search).length;
  metrics.runningCount = () => 0;
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page);
  await page.route('**/api/v1/usage/metrics/reports/*/sandboxes**', async (route) => {
    const url = new URL(route.request().url());
    const id = url.pathname.split('/reports/')[1]!.split('/')[0]!;
    const report = metrics.reports.get(id)!;
    expect(route.request().method()).toBe('GET');
    expect(url.searchParams.get('limit')).toBe('50');
    expect(url.searchParams.has('cursor')).toBe(false);
    metrics.reads.push(url);
    await route.fulfill({
      json: {
        report_id: id,
        as_of: asOf,
        items: matching(report.query.filters.search),
        total_count: report.summary!.sandbox_count,
        next: null,
      },
    });
  });
  await page.goto('/usage');
  const surface = page.getByRole('dialog', { name: 'Your usage' });
  const search = surface.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
  const chart = surface.getByRole('region', { name: 'Allocation comparison chart' });
  const overview = surface.getByLabel('Current allocation for this selection');
  const countFor = (name: string) =>
    overview.getByText(name, { exact: true }).locator('..').locator('dd');
  await expect(countFor('Total')).toHaveText('2');
  await expect(countFor('Running')).toHaveText('0');
  for (const [query, count, label] of [
    ['Research', 1, '1 Sandbox'],
    ['', 2, '2 Sandboxes'],
    ['empty', 0, '0 Sandboxes'],
    ['Research', 1, '1 Sandbox'],
  ] as const) {
    await search.fill(query);
    await expect(countFor('Total')).toHaveText(String(count));
    await expect(countFor('Running')).toHaveText('0');
    await expect(
      surface.getByText(`${label} · 50 per page · page 1`, { exact: true }),
    ).toBeVisible();
    const sandboxes = surface.getByRole('tab', { name: 'Sandboxes', exact: true });
    await expect(sandboxes).toHaveAttribute('aria-selected', 'true');
    if (count === 0)
      await expect(surface.getByText('No Sandboxes match this selection.')).toBeVisible();
    await surface.getByRole('tab', { name: 'Resource usage', exact: true }).click();
    if (count === 0) {
      await expect(chart).toHaveCount(0);
    } else {
      await expect(
        chart.getByText(`${count} of ${label} on this page.`, { exact: true }),
      ).toBeVisible();
      await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(count);
    }
    await sandboxes.click();
    await expect(surface.getByRole('button', { name: 'Next usage page' })).toBeDisabled();
    expect(new URL(page.url()).searchParams.get('search') ?? '').toBe(query);
  }
  expect(metrics.creates.every(({ admin, input }) => !admin && !input.filters?.owner)).toBe(true);
  expect(metrics.reads.filter((url) => url.pathname.endsWith('/series'))).toHaveLength(0);
  expect(boundary.writes).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
