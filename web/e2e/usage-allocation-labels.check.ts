import { test, expect, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';

const SANDBOX_FIXTURES = [
  {
    id: 'sbx-long-alpha',
    name: 'sbx_019d7e3c9f8a4b21a9e0f4c12345_alpha',
    cpu: 96,
    memory: 140,
    disk: 420,
  },
  {
    id: 'sbx-long-beta',
    name: 'sbx_019d7e3c9f8a4b21a9e0f4c12345_beta',
    cpu: 84,
    memory: 260,
    disk: 180,
  },
  {
    id: 'sbx-wide-w',
    name: 'WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW',
    cpu: 72,
    memory: 310,
    disk: 540,
  },
  {
    id: 'sbx-wide-m',
    name: 'MMMMMMMMMMMMMMMMMMMMMMMMMMMMMM Staging',
    cpu: 60,
    memory: 195,
    disk: 620,
  },
  {
    id: 'sbx-multiword',
    name: 'Production Analytics Pipeline Sandbox Cluster West',
    cpu: 48,
    memory: 420,
    disk: 290,
  },
  {
    id: 'sbx-cjk',
    name: '生产环境高并发数据处理测试沙盒集群零一二三',
    cpu: 36,
    memory: 215,
    disk: 710,
  },
  {
    id: 'sbx-slug',
    name: 'sandbox-prod-us-east-019d7e3c9f8a4b21',
    cpu: 24,
    memory: 90,
    disk: 350,
  },
  {
    id: 'sbx-short',
    name: 'Alpha Box',
    cpu: 12,
    memory: 50,
    disk: 110,
  },
] as const;

const MODES = [
  { label: 'CPU', ariaLabel: 'CPU allocated core-hours by sandbox' },
  { label: 'Memory', ariaLabel: 'Memory allocated GiB-hours by sandbox' },
  { label: 'Disk', ariaLabel: 'Disk allocated GiB-hours by sandbox' },
] as const;

async function assertLabelsInsideSvg(dialog: Locator, chart: Locator) {
  await expect(chart.locator('.recharts-bar-rectangle')).toHaveCount(SANDBOX_FIXTURES.length);
  await expect(chart.locator('.recharts-yAxis-tick-labels text')).toHaveCount(
    SANDBOX_FIXTURES.length,
  );

  await expect
    .poll(() =>
      chart.evaluate((section) => {
        const svg = section.querySelector<SVGSVGElement>('.recharts-surface');
        if (!svg) return { ready: false, issues: ['missing svg'] };
        const svgRect = svg.getBoundingClientRect();
        if (!(svgRect.width > 0)) return { ready: false, issues: ['zero width svg'] };

        const ticks = Array.from(
          section.querySelectorAll<SVGTextElement>('.recharts-yAxis-tick-labels text'),
        );
        const issues: string[] = [];
        for (const tick of ticks) {
          const fullName = tick.querySelector('title')?.textContent ?? '';
          const tspans = Array.from(tick.querySelectorAll('tspan'));
          const lines = tspans.map((span) => span.textContent ?? '').filter(Boolean);
          const joined = lines.join(' ');
          const tickRect = tick.getBoundingClientRect();

          if (!(tickRect.width > 0)) {
            issues.push(`zero width tick for ${fullName}`);
            continue;
          }
          if (tickRect.left < svgRect.left - 0.5) {
            issues.push(
              `left clipped (${tickRect.left.toFixed(1)} < ${svgRect.left.toFixed(1)}) for ${fullName} rendered as "${joined}"`,
            );
          }
          if (tickRect.right > svgRect.right + 0.5) {
            issues.push(
              `right clipped (${tickRect.right.toFixed(1)} > ${svgRect.right.toFixed(1)}) for ${fullName} rendered as "${joined}"`,
            );
          }
          for (const span of tspans) {
            const spanRect = span.getBoundingClientRect();
            if (spanRect.left < svgRect.left - 0.5 || spanRect.right > svgRect.right + 0.5) {
              issues.push(
                `tspan out of bounds [${spanRect.left.toFixed(1)}, ${spanRect.right.toFixed(1)}] vs svg [${svgRect.left.toFixed(1)}, ${svgRect.right.toFixed(1)}] for ${fullName}`,
              );
            }
          }
          const ellipsisCount = (joined.match(/…/g) ?? []).length;
          if (ellipsisCount > 1) {
            issues.push(`multiple ellipses in "${joined}" for ${fullName}`);
          }
          if (ellipsisCount === 1 && !joined.endsWith('…')) {
            issues.push(`non-trailing ellipsis in "${joined}" for ${fullName}`);
          }
          const prefix = joined.replace(/…$/, '');
          if (!prefix || !fullName.startsWith(prefix)) {
            issues.push(`prefix mismatch: "${joined}" is not a prefix of "${fullName}"`);
          }
          if (fullName === 'Alpha Box' && joined !== 'Alpha Box') {
            issues.push(`short label truncated unexpectedly: "${joined}"`);
          }
        }
        return { ready: ticks.length === 8, issues };
      }),
    )
    .toEqual({ ready: true, issues: [] });

  await expect
    .poll(() =>
      dialog.evaluate((node) => {
        const body = node.querySelector('.modal__body')!;
        const report = node.querySelector('.usage-report')!;
        return {
          modalOverflow: body.scrollWidth - body.clientWidth,
          reportOverflow: report.scrollWidth - report.clientWidth,
          documentOverflow: Math.max(
            0,
            document.documentElement.scrollWidth - document.documentElement.clientWidth,
          ),
        };
      }),
    )
    .toEqual({ modalOverflow: 0, reportOverflow: 0, documentOverflow: 0 });
}

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL Allocation by Sandbox keeps plotted labels readable in ${theme} mode #4872`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    metrics.presentationRows = SANDBOX_FIXTURES.map((item) => ({
      ...metricRow,
      sandbox_id: item.id,
      name: item.name,
      allocated_period: {
        ...metricRow.allocated_period,
        cpu_core_hours: item.cpu,
        memory_gib_hours: item.memory,
        disk_gib_hours: item.disk,
        complete: true,
        unknown_seconds: 0,
        projected_tail_seconds: 0,
      },
    }));
    await boundary.route(page, baseURL!);
    await metrics.route(page);
    await metrics.session(page);

    await page.setViewportSize({ width: 1600, height: 900 });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.goto('/usage');
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    await page.evaluate(() => document.fonts.ready);

    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    await dialog.getByRole('tab', { name: 'Resource usage' }).click();
    const chart = dialog.getByRole('region', { name: 'Allocation comparison chart' });
    await expect(chart).toBeVisible();

    const viewports: [number, number][] = [
      [1600, 900],
      [390, 812],
    ];
    if (theme === 'light') viewports.push([2560, 1318], [1280, 900], [375, 812], [320, 812]);
    for (const [width, height] of viewports) {
      await test.step(`${width}px`, async () => {
        await page.setViewportSize({ width, height });
        for (const mode of MODES) {
          const picker = chart.getByRole('button', { name: 'Allocation chart resource' });
          const currentText = (await picker.textContent())?.trim();
          if (currentText !== mode.label) {
            await picker.click();
            await page.getByRole('option', { name: mode.label, exact: true }).click();
          }
          const plot = chart.getByRole('img', { name: mode.ariaLabel });
          await expect(plot).toBeVisible();
          await assertLabelsInsideSvg(dialog, chart);
          const bar = plot.locator('.recharts-bar-rectangle path').first();
          await picker.focus();
          await bar.hover();
          await expect(plot.locator('.recharts-tooltip-wrapper')).toBeVisible();
          await bar.click();
          await expect(picker, `${mode.label} bar click preserves focus`).toBeFocused();
          await expect(plot.locator('.recharts-tooltip-wrapper')).toBeVisible();
        }

        const disclosure = chart.locator('summary', { hasText: 'View allocation chart data' });
        await disclosure.focus();
        await page.keyboard.press('Space');
        const data = chart.getByRole('table', { name: 'Allocation chart data' });
        for (const { name } of SANDBOX_FIXTURES) {
          await expect(data.getByRole('cell', { name, exact: true })).toBeVisible();
        }
        await page.keyboard.press('Space');
        await expect(data).toBeHidden();
        if (width === 390 || width === 1600) {
          await chart.screenshot({ path: info.outputPath(`allocation-${width}.png`) });
        }
      });
    }

    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });
}
