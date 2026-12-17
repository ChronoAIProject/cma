import { test, expect, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { setupUsageRedesign } from './redesign-usage.fixture';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

async function activateRightEdgeTooltip(page: Page, chart: Locator) {
  const surface = chart.locator('.recharts-surface');
  await expect(surface).toBeVisible();
  await surface.scrollIntoViewIfNeeded();
  const box = (await surface.boundingBox())!;
  await page.mouse.move(box.x + box.width - 24, box.y + box.height / 2);
  const tooltip = chart.locator('.recharts-tooltip-wrapper');
  await expect(chart.locator('.recharts-tooltip-item').first()).toBeVisible();
  await expect
    .poll(() =>
      tooltip.evaluate((node) => {
        const plot = node.closest('.usage-metric-chart__plot, .usage-allocation-chart__canvas')!;
        const tipBox = node.getBoundingClientRect();
        const plotBox = plot.getBoundingClientRect();
        return tipBox.width > 0 && tipBox.left >= plotBox.left && tipBox.right <= plotBox.right + 1;
      }),
    )
    .toBe(true);
}

async function expectTooltipReset(chart: Locator) {
  const wrapper = chart.locator('.recharts-tooltip-wrapper');
  await expect(wrapper).toBeHidden();
  await expect
    .poll(() => wrapper.evaluate((node) => getComputedStyle(node).transform))
    .toBe('none');
}

async function expectNoChartOverflow(scrollContainer: Locator) {
  await expect
    .poll(() =>
      scrollContainer.evaluate((container) => {
        const report = container.querySelector('.usage-report')!;
        return {
          containerOverflow: container.scrollWidth - container.clientWidth,
          reportOverflow: report.scrollWidth - report.clientWidth,
          documentOverflow: Math.max(
            0,
            document.documentElement.scrollWidth - document.documentElement.clientWidth,
          ),
        };
      }),
    )
    .toEqual({ containerOverflow: 0, reportOverflow: 0, documentOverflow: 0 });
}

async function expectReportFits(dialog: Locator) {
  await expect
    .poll(() =>
      dialog.evaluate((node) => {
        const body = node.querySelector('.modal__body')!;
        const report = node.querySelector('.usage-report')!;
        return {
          modalOverflow: body.scrollWidth - body.clientWidth,
          reportOverflow: report.scrollWidth - report.clientWidth,
          widestChild: Math.max(
            ...Array.from(report.children, (child) =>
              Math.ceil(child.getBoundingClientRect().right - report.getBoundingClientRect().right),
            ),
          ),
        };
      }),
    )
    .toEqual({ modalOverflow: 0, reportOverflow: 0, widestChild: 0 });
}

async function expectMeasuredCards(cards: Locator, narrow: boolean) {
  await expect(cards).toHaveCount(3);
  await expect
    .poll(() =>
      cards.evaluateAll((nodes) => ({
        rows: new Set(nodes.map((node) => Math.round(node.getBoundingClientRect().y))).size,
        childrenFit: nodes.every((node) => {
          const card = node.getBoundingClientRect();
          return Array.from(node.children).every((child) => {
            const box = child.getBoundingClientRect();
            return box.width >= card.width / 2 && box.left >= card.left && box.right <= card.right;
          });
        }),
        overlappingChildren: nodes.some((node) =>
          Array.from(node.children).some(
            (child) =>
              child.previousElementSibling !== null &&
              child.getBoundingClientRect().top <
                child.previousElementSibling.getBoundingClientRect().bottom - 1,
          ),
        ),
      })),
    )
    .toEqual({ rows: narrow ? 3 : 1, childrenFit: true, overlappingChildren: false });
}

for (const theme of ['light', 'dark']) {
  test(`LOCAL Usage report reflows after viewport shrink in ${theme} mode`, async ({
    page,
    baseURL,
  }, info) => {
    const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, {
      theme,
      measured: true,
    });
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto('/usage');
    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    await dialog.getByRole('tab', { name: 'Resource usage' }).click();
    const chart = dialog.getByRole('region', { name: 'Allocation comparison chart' });
    await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(3);
    await expect(
      dialog.getByRole('region', { name: 'CPU chart', exact: true }).locator('.recharts-surface'),
    ).toBeVisible();
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    await expectReportFits(dialog);
    await page.setViewportSize({ width: 390, height: 844 });
    await expectReportFits(dialog);
    await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(3);
    await dialog.getByRole('button', { name: 'Refresh usage', exact: true }).click();
    await expect.poll(() => metrics.creates.length).toBe(2);
    await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(3);
    await expectReportFits(dialog);
    await dialog.locator('.modal__body').evaluate((node) => node.scrollTo(0, 0));
    await page.screenshot({ path: info.outputPath('resized-report.png'), animations: 'disabled' });
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });

  test(`LOCAL Usage measured cards remain readable and clickable in ${theme} mode`, async ({
    page,
    baseURL,
  }, info) => {
    const { boundary } = await setupUsageRedesign(page, baseURL!, { theme, measured: true });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/usage');
    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    await dialog.getByRole('tab', { name: 'Resource usage' }).click();
    const labels = ['CPU', 'Memory working set', 'Home PVC disk'];
    const cards = dialog.locator('section.usage-metric-card');
    const charts = dialog.getByRole('region', { name: 'Measured resource charts' });
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    await expect(cards.last()).toContainText('Unavailable measured');
    await expectMeasuredCards(cards, true);
    await expectReportFits(dialog);

    for (const width of [390, 1600, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await expectMeasuredCards(cards, width === 390);
      await expectReportFits(dialog);
      for (const label of labels) {
        const card = dialog.getByRole('region', { name: label, exact: true });
        await card.getByRole('button', { name: label, exact: true }).click();
        await expect(card.getByRole('button', { name: label, exact: true })).toHaveAttribute(
          'aria-pressed',
          'true',
        );
        await expect(charts.getByRole('region', { name: `${label} chart` })).toBeVisible();
        await expect(charts.locator('.recharts-surface')).toHaveCount(1);
        await expectReportFits(dialog);
      }
      if (width === 1600) {
        await cards
          .first()
          .locator('..')
          .screenshot({
            path: info.outputPath('measured-1600.png'),
            animations: 'disabled',
          });
      } else {
        for (const [index, label] of labels.entries()) {
          await dialog.getByRole('region', { name: label, exact: true }).screenshot({
            path: info.outputPath(`measured-390-${index}.png`),
            animations: 'disabled',
          });
        }
      }
    }
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });
}

test('LOCAL Usage hidden chart tooltip does not overflow after desktop-to-mobile resize', async ({
  page,
  baseURL,
}) => {
  const { boundary } = await setupUsageRedesign(page, baseURL!, { theme: 'dark', measured: true });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/usage');
  const dialog = page.getByRole('dialog', { name: 'Your usage' });
  await dialog.getByRole('tab', { name: 'Resource usage' }).click();
  const allocationChart = dialog.getByRole('region', { name: 'Allocation comparison chart' });
  const cpuChart = dialog.getByRole('region', { name: 'CPU chart', exact: true });
  await expect(allocationChart.locator('.recharts-bar-rectangle').first()).toBeVisible();
  await allocationChart.locator('.recharts-bar-rectangle').first().hover();
  await expect(allocationChart.locator('.recharts-tooltip-item').first()).toBeVisible();
  await activateRightEdgeTooltip(page, cpuChart);
  expect(
    await cpuChart.locator('.usage-metric-chart__plot').evaluate((node) => {
      const style = getComputedStyle(node);
      return { overflowX: style.overflowX, overflowY: style.overflowY };
    }),
  ).toEqual({ overflowX: 'clip', overflowY: 'visible' });
  await page.mouse.move(0, 0);
  await expect(cpuChart.locator('.recharts-tooltip-wrapper')).toBeHidden();

  await page.setViewportSize({ width: 375, height: 812 });
  await expect
    .poll(() =>
      cpuChart.locator('.recharts-surface').evaluate((el) => Number(el.getAttribute('width'))),
    )
    .toBeLessThan(375);
  await expectTooltipReset(cpuChart);
  await expectTooltipReset(allocationChart);
  await expectReportFits(dialog);
  await expectNoChartOverflow(dialog.locator('.modal__body'));

  // Mobile hover stays usable and does not introduce horizontal overflow.
  await activateRightEdgeTooltip(page, cpuChart);
  await expectNoChartOverflow(dialog.locator('.modal__body'));
  await page.mouse.move(0, 0);

  // Resizing back to desktop keeps the chart and its tooltip usable.
  await page.setViewportSize({ width: 1600, height: 900 });
  await expect
    .poll(() =>
      cpuChart.locator('.recharts-surface').evaluate((el) => Number(el.getAttribute('width'))),
    )
    .toBeGreaterThan(600);
  await expectReportFits(dialog);
  await activateRightEdgeTooltip(page, cpuChart);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL Operations Usage hidden chart tooltip does not overflow after desktop-to-mobile resize', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  metrics.measuredVisible = true;
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
  await metrics.route(page);
  await new LocalUsageFilterOptions().route(page);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/operations?tab=usage&range=7d');

  await page.getByRole('tab', { name: 'Resource usage' }).click();
  const cpuChart = page.getByRole('region', { name: 'CPU chart', exact: true });
  const memoryChart = page.getByRole('region', { name: 'Memory working set chart', exact: true });
  await activateRightEdgeTooltip(page, cpuChart);
  await page.mouse.move(0, 0);
  await expect(cpuChart.locator('.recharts-tooltip-wrapper')).toBeHidden();
  await activateRightEdgeTooltip(page, memoryChart);

  await page.setViewportSize({ width: 375, height: 812 });
  await expect
    .poll(() =>
      cpuChart.locator('.recharts-surface').evaluate((el) => Number(el.getAttribute('width'))),
    )
    .toBeLessThan(375);
  await expectTooltipReset(cpuChart);
  await expectTooltipReset(memoryChart);
  await expectNoChartOverflow(page.locator('.operator-scroll'));

  await page.setViewportSize({ width: 1600, height: 900 });
  await expect
    .poll(() =>
      cpuChart.locator('.recharts-surface').evaluate((el) => Number(el.getAttribute('width'))),
    )
    .toBeGreaterThan(600);
  await activateRightEdgeTooltip(page, cpuChart);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

const visibleScrollbarsTest = test.extend({
  launchOptions: async ({ launchOptions, browserName }, provide) => {
    await provide(
      browserName === 'chromium'
        ? {
            ...launchOptions,
            ignoreDefaultArgs: [
              ...(Array.isArray(launchOptions.ignoreDefaultArgs)
                ? launchOptions.ignoreDefaultArgs
                : []),
              '--hide-scrollbars',
            ],
          }
        : launchOptions,
    );
  },
});

async function measureFilterLayout(scrollContainer: Locator) {
  return scrollContainer.evaluate((container) => {
    const form = container.querySelector<HTMLElement>('.usage-metric-filters')!;
    const columns = getComputedStyle(form).gridTemplateColumns.trim();
    const columnCount = columns.split(/\s+/).filter(Boolean).length;
    return {
      columns,
      columnCount,
      formWidth: Math.round(form.getBoundingClientRect().width * 10) / 10,
      scrollsVertically: container.scrollHeight > container.clientHeight,
      containerOverflow: container.scrollWidth - container.clientWidth,
      documentOverflow: Math.max(
        0,
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      ),
    };
  });
}

for (const theme of ['light', 'dark'] as const) {
  for (const { width, height, columns } of [
    { width: 375, height: 812, columns: 2 },
    { width: 390, height: 844, columns: 2 },
    { width: 1600, height: 900, columns: 5 },
  ]) {
    visibleScrollbarsTest(
      `LOCAL Usage filter form does not reflow after report completion at ${width}px in ${theme}`,
      async ({ page, baseURL }, info) => {
        const { boundary } = await setupUsageRedesign(page, baseURL!, {
          theme,
          measured: false,
        });
        let releaseReport!: () => void;
        const reportGate = new Promise<void>((resolve) => {
          releaseReport = resolve;
        });
        let reportRequested = false;
        await page.route('**/api/v1/usage/metrics/reports**', async (route) => {
          if (route.request().method() === 'POST' && !reportRequested) {
            reportRequested = true;
            await reportGate;
          }
          await route.fallback();
        });

        await page.setViewportSize({ width, height });
        await page.goto('/usage');
        const dialog = page.getByRole('dialog', { name: 'Your usage' });
        const body = dialog.locator('.modal__body');
        await expect(dialog.locator('.usage-metrics[data-usage-state="pending"]')).toBeVisible();
        await expect(dialog.getByText('Loading usage report…')).toBeVisible();

        await page.screenshot({ path: info.outputPath('pending.png') });
        const pending = await measureFilterLayout(body);
        expect(pending.scrollsVertically).toBe(false);
        expect(pending.columnCount).toBe(columns);
        expect(pending.containerOverflow).toBe(0);
        expect(pending.documentOverflow).toBe(0);

        releaseReport();
        await expect(dialog.locator('.usage-metrics[data-usage-state="committed"]')).toBeVisible();
        await dialog.getByRole('tab', { name: 'Resource usage' }).click();
        await expect(
          dialog
            .getByRole('region', { name: 'Allocation comparison chart' })
            .locator('.recharts-bar-rectangle'),
        ).toHaveCount(3);
        await expect
          .poll(async () => (await measureFilterLayout(body)).scrollsVertically)
          .toBe(true);

        const completed = await measureFilterLayout(body);
        expect(completed.columnCount).toBe(pending.columnCount);
        expect(completed.columns).toBe(pending.columns);
        expect(completed.formWidth).toBe(pending.formWidth);
        expect(completed.containerOverflow).toBe(0);
        expect(completed.documentOverflow).toBe(0);
        await expectReportFits(dialog);

        for (const [resizedWidth, resizedHeight, expectedColumns] of [
          [320, 812, 2],
          [560, 812, 2],
          [1440, 900, 5],
        ] as const) {
          await page.setViewportSize({ width: resizedWidth, height: resizedHeight });
          await expect
            .poll(async () => (await measureFilterLayout(body)).columnCount)
            .toBe(expectedColumns);
          const layout = await measureFilterLayout(body);
          expect(layout.containerOverflow).toBe(0);
          expect(layout.documentOverflow).toBe(0);
          await expectReportFits(dialog);
        }

        expect(boundary.errors).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.writes).toEqual([]);
      },
    );
  }
}

visibleScrollbarsTest(
  'LOCAL Operations Usage filter form does not reflow after report completion at 375px',
  async ({ page, baseURL }) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    await boundary.route(page, baseURL!);
    await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
    await metrics.route(page);
    await new LocalUsageFilterOptions().route(page);

    let releaseReport!: () => void;
    const reportGate = new Promise<void>((resolve) => {
      releaseReport = resolve;
    });
    let reportRequested = false;
    await page.route('**/api/v1/admin/usage/metrics/reports**', async (route) => {
      if (route.request().method() === 'POST' && !reportRequested) {
        reportRequested = true;
        await reportGate;
      }
      await route.fallback();
    });

    await page.setViewportSize({ width: 375, height: 812 });
    await page.goto('/operations?tab=sandboxes');
    const scroll = page.locator('.operator-scroll');
    await expect(page.locator('.usage-metrics[data-usage-state="pending"]')).toBeVisible();
    await expect(page.getByText('Loading usage report…')).toBeVisible();

    const pending = await measureFilterLayout(scroll);
    expect(pending.columnCount).toBe(2);
    expect(pending.containerOverflow).toBe(0);
    expect(pending.documentOverflow).toBe(0);

    releaseReport();
    await expect(page.locator('.usage-metrics[data-usage-state="committed"]')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
    await expect.poll(async () => (await measureFilterLayout(scroll)).scrollsVertically).toBe(true);

    const completed = await measureFilterLayout(scroll);
    expect(completed.columnCount).toBe(pending.columnCount);
    expect(completed.columns).toBe(pending.columns);
    expect(completed.formWidth).toBe(pending.formWidth);
    expect(completed.containerOverflow).toBe(0);
    expect(completed.documentOverflow).toBe(0);

    for (const [width, height, expectedColumns] of [
      [320, 812, 1],
      [560, 812, 2],
      [1440, 900, 6],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect
        .poll(async () => (await measureFilterLayout(scroll)).columnCount)
        .toBe(expectedColumns);
      const layout = await measureFilterLayout(scroll);
      expect(layout.containerOverflow).toBe(0);
      expect(layout.documentOverflow).toBe(0);
    }

    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  },
);
