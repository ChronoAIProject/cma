import { test, expect, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';

async function openCalculation(section: Locator) {
  const trigger = section.getByRole('button', { name: 'How this is calculated' });
  await trigger.evaluate((button) =>
    button.scrollIntoView({ block: 'center', behavior: 'instant' }),
  );
  await trigger.hover();
  await trigger.press('Enter');
  const dialog = section.page().getByRole('dialog', { name: 'How this is calculated' });
  await expect(dialog).toBeVisible();
  return dialog;
}

async function checkTotals(section: Locator) {
  for (const [metric, total] of [
    ['CPU (core-hours)', '24'],
    ['Memory (GiB-hours)', '48'],
    ['Disk (GiB-hours)', '480'],
  ] as const) {
    await expect(section.getByRole('term').filter({ hasText: metric }).locator('+ dd')).toHaveText(
      total,
    );
  }
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL 24-hour missing allocation scope ${theme} ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.presentationRows = Array.from({ length: 9 }, (_, index) => ({
        ...metricRow,
        sandbox_id: `sbx-coverage-${index}`,
        name: `Coverage Sandbox ${index + 1}`,
        allocated_period: {
          ...metricRow.allocated_period,
          complete: false,
          cpu_core_hours: 21 - index,
          unknown_seconds: 3 * 3600,
          projected_tail_seconds: 0,
        },
      }));
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      await page.goto('/usage');

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      await expect(usage.getByRole('button', { name: 'Usage time range' })).toHaveText(
        'Last 24 hours',
      );
      await usage.getByRole('tab', { name: 'Resource usage' }).click();
      const overview = usage.getByRole('region', { name: 'Allocation and history overview' });
      await expect(overview.getByRole('note')).toContainText(
        'Confirmed missing duration (sum across Sandboxes): 1d 3h',
      );
      await expect(overview.getByRole('note')).toContainText('can exceed the report period');
      const summary = usage.getByRole('region', { name: 'Allocated resource-hours' });
      await expect(summary.getByText('1d 3h excluded', { exact: true })).toBeVisible();
      const method = await openCalculation(summary);
      await expect(method.getByRole('definition')).toHaveText(['1d 3h', 'None']);
      await expect(method).toContainText(
        'Times are summed across Sandboxes and can exceed the selected period.',
      );
      await method.getByRole('button', { name: 'Close calculation' }).press('Enter');

      const chart = usage.getByRole('region', { name: 'Allocation comparison chart' });
      await expect(chart.getByRole('note', { name: 'Plotted Sandboxes coverage' })).toContainText(
        'Confirmed missing duration (sum across Sandboxes): 1d',
      );
      await expect(chart).toContainText(
        'Chart coverage includes only the 8 Sandboxes with the largest allocation on this page.',
      );

      await usage.getByRole('tab', { name: 'Sandboxes', exact: true }).press('Enter');
      await usage.getByRole('button', { name: 'Coverage Sandbox 9', exact: true }).click();
      const detail = page.getByRole('region', { name: 'Sandbox usage details' });
      await expect(
        detail.locator('summary').filter({ hasText: 'How this is calculated' }),
      ).toContainText('Confirmed missing duration for this Sandbox: 3h');
      await expect(detail).not.toContainText('sum across Sandboxes');
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      ).toBe(true);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}

for (const admin of [false, true]) {
  for (const width of [1440, 390]) {
    test(`LOCAL coverage and projection agree across usage views admin=${admin} width=${width}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.ownerCount = 6;
      for (let index = 0; index < 6; index += 1)
        metrics.ownerOverrides.set(index, { complete: index !== 5 });
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(
        page,
        admin ? ['use_own_sandboxes', 'read_all_sandboxes'] : ['use_own_sandboxes'],
      );
      await page.setViewportSize({ width, height: 1000 });
      let loaded = false;
      for (const [complete, unknown, label] of [
        [false, 0, 'Coverage unverified'],
        [false, 3600, 'Missing intervals confirmed'],
        [true, 0, 'Coverage verified'],
      ] as const) {
        for (const projected of [0, 120]) {
          metrics.presentationRows = [
            {
              ...metricRow,
              allocated_period: {
                ...metricRow.allocated_period,
                complete,
                unknown_seconds: unknown,
                projected_tail_seconds: projected,
              },
            },
          ];
          if (loaded)
            await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
          else await page.goto(admin ? '/operations?tab=sandboxes' : '/usage');
          loaded = true;
          const surface = admin
            ? page.getByRole('region', { name: 'Sandbox resource dashboard' })
            : page.getByRole('dialog', { name: 'Your usage' });
          const summary = surface.getByRole('region', {
            name: 'Allocated resource-hours',
            exact: true,
          });
          const chart = surface.getByRole('region', { name: 'Allocation comparison chart' });
          await surface.getByRole('tab', { name: 'Resource usage' }).press('Enter');
          await expect(summary.getByText(label, { exact: true })).toBeVisible();
          await checkTotals(summary);
          await expect(summary).not.toContainText(/Partial history|Complete history/);
          const method = await openCalculation(summary);
          const missing = unknown ? '1h' : complete ? 'None' : 'Unverified';
          await expect(method.getByRole('definition')).toHaveText([
            missing,
            projected ? '2m' : 'None',
          ]);
          if (!complete && !unknown) {
            await expect(method).toContainText('No missing interval has been established');
            await expect(method).not.toContainText(/Missing intervals are excluded|zero usage/);
          }
          if (projected)
            await expect(method).toContainText('Estimates use the last known allocation');
          else await expect(method).not.toContainText('Estimates use');
          await method.getByRole('button', { name: 'Close calculation' }).press('Enter');

          const plotted = chart.getByRole('note', { name: 'Plotted Sandboxes coverage' });
          await expect(plotted).toContainText(label);
          await expect(chart).not.toContainText(/Partial history|Complete history/);
          if (!complete && unknown === 0) {
            await expect(plotted).toContainText('No missing interval has been established');
            await expect(plotted).not.toContainText(/Missing intervals are excluded|zero usage/);
          }
          if (projected)
            await expect(plotted).toContainText('Projection from last known state: 2m (estimated)');
          else await expect(plotted).not.toContainText('(estimated)');
          const table = chart.getByRole('table', { name: 'Allocation chart data' });
          if (!(await table.isVisible()))
            await chart.getByText('View allocation chart data', { exact: true }).click();
          await expect(table.getByText(label, { exact: true })).toBeVisible();
          await chart.scrollIntoViewIfNeeded();
          await page.screenshot({
            path: info.outputPath(`coverage-${complete}-${unknown}-${projected}-${width}.png`),
          });

          await surface.getByRole('tab', { name: 'Sandboxes', exact: true }).press('Enter');
          const inventory = surface.getByRole('table', { name: 'Sandbox inventory' });
          await inventory
            .getByRole('button', { name: metricRow.name!, exact: true })
            .press('Enter');
          const detail = surface.getByRole('region', { name: 'Sandbox usage details' });
          const period = detail.getByRole('region', { name: 'Allocated resource-hours' });
          await expect(period).toContainText(
            'Resource-hours describe allocation; billing is separate',
          );
          await checkTotals(period);
          const badge = period.getByText(label, { exact: true });
          await expect(badge).toBeVisible();
          await expect(period).not.toContainText(/Partial history|Complete history/);
          expect(
            await badge.evaluate(
              (node) =>
                node.scrollWidth <= node.clientWidth + 1 &&
                node.scrollHeight <= node.clientHeight + 1,
            ),
          ).toBe(true);
          if (admin) {
            const calculation = await openCalculation(period);
            await expect(calculation.getByRole('definition')).toHaveText([
              missing,
              projected ? '2m' : 'None',
            ]);
            await expect(calculation).not.toContainText('summed across Sandboxes');
            await calculation.getByRole('button', { name: 'Close calculation' }).press('Enter');
          } else {
            const disclosure = period
              .locator('summary')
              .filter({ hasText: 'How this is calculated' });
            await disclosure.press('Enter');
            await expect(
              period.getByText('Missing intervals for this Sandbox', { exact: true }),
            ).toBeVisible();
            await expect(period.getByRole('definition')).toHaveText([
              '24',
              '48',
              '480',
              unknown ? '1h' : complete ? 'None' : 'None confirmed',
              projected ? '2m (estimated)' : 'None',
            ]);
          }
          await detail.getByRole('button', { name: 'Close usage details' }).click();
          await expect(detail).toHaveCount(0);
        }
      }
      if (admin) {
        await page.getByRole('tab', { name: 'Resource usage' }).click();
        const chart = page.getByRole('region', { name: 'Allocation comparison chart' });
        metrics.presentationRows = [
          {
            ...metricRow,
            allocated_period: {
              ...metricRow.allocated_period,
              complete: false,
              unknown_seconds: 3600,
              projected_tail_seconds: 0,
            },
          },
        ];
        await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
        const reportCoverage = page.getByRole('region', { name: 'Allocated resource-hours' });
        await expect(reportCoverage).toContainText('Missing intervals confirmed');
        await expect(reportCoverage).toContainText('1h excluded');
        await chart.getByRole('button', { name: 'Allocation chart grouping' }).click();
        await page.getByRole('option', { name: 'By owner', exact: true }).click();
        const note = chart.getByRole('note', { name: 'Selected owners coverage' });
        await expect(note).toContainText('Coverage unverified');
        await expect(note).not.toContainText('No missing interval has been established');
        await expect(reportCoverage).toContainText('Missing intervals confirmed');
        await expect(reportCoverage).toContainText('1h excluded');
        await expect(note).toContainText(
          'Missing-interval durations are unavailable for this scope',
        );
        await expect(note).toContainText('Projection details are unavailable for this scope');
        await expect(note).not.toContainText(
          /None confirmed|Missing intervals confirmed|estimated/,
        );
        await chart.getByText('View owner allocation chart data').click();
        const table = chart.getByRole('table', { name: 'Owner allocation chart data' });
        await expect(table.getByText('Coverage unverified', { exact: true })).toHaveCount(1);
        await expect(table.getByText('Coverage verified', { exact: true })).toHaveCount(5);
        await chart.getByRole('button', { name: 'Owners shown' }).click();
        await page.getByRole('option', { name: 'Top 5', exact: true }).click();
        await expect(note).toContainText('Coverage verified');
        await expect(note).not.toContainText('Coverage unverified');
        await expect(note).toContainText('Projection details are unavailable for this scope');
        await chart.scrollIntoViewIfNeeded();
        await page.screenshot({ path: info.outputPath(`owner-coverage-${width}.png`) });
      }
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
