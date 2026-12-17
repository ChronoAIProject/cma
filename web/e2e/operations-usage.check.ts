import { test, expect, type Route } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics, renderedTextLines } from './usage-metrics.fixture';
import {
  LocalUsageFilterOptions,
  clickUsagePopoverTrigger,
  filterOwners,
  openUsageOwnerChoices,
} from './usage-filter-options.fixture';

const measured = process.env.CMA_E2E_MEASURED_USAGE === 'true';

test('LOCAL measured charts stay visible during the regular settings check', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.measuredVisible = true;
  await page.clock.install();
  await boundary.route(page, baseURL!);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
  await metrics.route(page);
  await page.goto('/operations?tab=usage&range=7d');
  await page.getByRole('tab', { name: 'Resource usage' }).click();
  const charts = page.getByRole('region', { name: 'Measured resource charts' });
  await expect(charts).toBeVisible();
  const held: Route[] = [];
  await page.route('**/auth/session', (route) => {
    held.push(route);
  });
  await page.clock.fastForward(60_000);
  await expect.poll(() => held.length).toBeGreaterThan(0);
  await expect(charts).toBeVisible();
  await Promise.all(held.map((route) => route.fallback()));
  await expect(charts).toBeVisible();
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

for (const theme of ['light', 'dark', 'system']) {
  test(`LOCAL Operations dashboard in ${theme}`, async ({ page, baseURL }, info) => {
    const boundary = new LocalStartup();
    const metrics = new LocalUsageMetrics();
    await boundary.route(page, baseURL!);
    metrics.measuredVisible = measured;
    await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
    await metrics.route(page);
    await new LocalUsageFilterOptions().route(page);
    await page.addInitScript(
      (appearance) => localStorage.setItem('cma:appearance', appearance),
      theme,
    );
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto('/operations?tab=usage&range=7d');
    await expect(page.getByRole('tab', { name: 'Sandboxes & usage' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(page.getByRole('tab', { name: 'Usage', exact: true })).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
    await expect(page.getByText(/25,001 Sandboxes · .*SGT/)).toBeVisible();
    await expect(page.getByRole('table', { name: 'Sandbox inventory' })).toBeVisible();
    await page.getByRole('tab', { name: 'Resource usage' }).click();
    if (measured) await expect(page.locator('.recharts-line-curve').first()).toBeVisible();
    else {
      await expect(page.getByRole('region', { name: 'Allocated capacity now' })).toContainText(
        '2 cores',
      );
      await expect(page.getByRole('region', { name: 'Allocated resource-hours' })).toContainText(
        '480',
      );
      await expect(page.getByRole('region', { name: 'Measured resource charts' })).toHaveCount(0);
      await expect(page.getByText('Chart grouping', { exact: true })).toHaveCount(0);
    }
    await page.locator('.operator-scroll').evaluate((element) => element.scrollTo(0, 0));
    await page.screenshot({
      path: info.outputPath(`operations-${theme}-overview.png`),
      fullPage: true,
      animations: 'disabled',
    });
    expect(metrics.creates).toHaveLength(1);
    expect(metrics.creates[0]!.input.step_seconds).toBe(300);
    expect(metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes'))).toHaveLength(1);
    expect(
      metrics.reads.every(
        (url) => !url.searchParams.has('limit') || url.searchParams.get('limit') === '50',
      ),
    ).toBe(true);
    if (measured) {
      await page.getByText('View CPU chart data', { exact: true }).focus();
      await page.keyboard.press('Enter');
      await expect(page.getByRole('table', { name: 'CPU chart data' })).toBeVisible();
      await expect(page.getByRole('cell', { name: /no measurement/ })).toBeVisible();
    }
    await page.getByRole('tab', { name: 'Sandboxes', exact: true }).click();
    expect(metrics.creates).toHaveLength(1);
    expect(metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes'))).toHaveLength(1);
    const sortedColumn = 'Sandbox';
    await page.getByRole('button', { name: `Sort by ${sortedColumn} ascending` }).click();
    await expect(page.getByRole('columnheader', { name: sortedColumn })).toHaveAttribute(
      'aria-sort',
      'ascending',
    );
    expect(metrics.creates).toHaveLength(1);
    await page.getByRole('button', { name: 'Next usage page' }).click();
    await expect(
      page.getByRole('button', { name: 'Second page Sandbox', exact: true }),
    ).toBeVisible();
    await page.screenshot({
      path: info.outputPath(`operations-${theme}-desktop.png`),
      fullPage: true,
      animations: 'disabled',
    });
    const ownerChoices = await openUsageOwnerChoices(page);
    await ownerChoices
      .getByRole('menuitemradio', { name: /Alex Chen/ })
      .first()
      .click();
    await expect
      .poll(() => metrics.creates.at(-1)?.input.filters?.owner)
      .toBe(filterOwners[0]!.value);
    await expect(page.getByRole('button', { name: 'Research Sandbox', exact: true })).toBeVisible();
    expect(new URL(page.url()).searchParams.get('owner')).toBe(filterOwners[0]!.value);
    await page.getByRole('button', { name: 'Research Sandbox', exact: true }).click();
    await expect(page.getByRole('region', { name: 'Sandbox usage details' })).toBeVisible();
    await page.getByRole('button', { name: 'Lifecycle history', exact: true }).click();
    await expect(page.getByText('No usage intervals recorded.', { exact: true })).toBeVisible();
    for (const width of [768, 390, 320]) {
      await page.setViewportSize({ width, height: 1000 });
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      ).toBe(true);
    }
    await page.getByRole('button', { name: 'Close usage details' }).click();
    await page.locator('.operator-scroll').evaluate((element) => element.scrollTo(0, 0));
    await page.screenshot({
      path: info.outputPath(`operations-${theme}-mobile.png`),
      fullPage: true,
      animations: 'disabled',
    });
    await page.getByRole('button', { name: 'More filters' }).click();
    await page.getByRole('button', { name: 'Usage Sandbox status' }).click();
    await page.getByRole('option', { name: 'Deleted', exact: true }).click();
    await expect(page.getByText('No Sandboxes match this selection.')).toBeVisible();
    metrics.failure = 503;
    await page.getByRole('button', { name: 'Refresh usage', exact: true }).click();
    await expect(
      page.getByText('Usage reporting is unavailable', { exact: true }).first(),
    ).toBeVisible({ timeout: 10000 });
    if (!measured)
      expect(metrics.reads.filter((url) => url.pathname.endsWith('/series'))).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });
}

test.describe('Operations custom Usage range', () => {
  test.use({ locale: 'en-SG', timezoneId: 'Asia/Singapore' });

  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark']) {
      test(`LOCAL Operations retains both custom dates at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const boundary = new LocalStartup();
        const metrics = new LocalUsageMetrics();
        await boundary.route(page, baseURL!);
        await metrics.route(page);
        await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
        await new LocalUsageFilterOptions().route(page);
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.clock.setFixedTime(new Date('2026-11-30T00:01:00+08:00'));
        await page.goto('/operations?tab=sandboxes');
        const dashboard = page.getByRole('region', { name: 'Operations resource dashboard' });
        await expect(
          dashboard.getByRole('button', { name: 'Research Sandbox', exact: true }),
        ).toBeVisible();
        await clickUsagePopoverTrigger(
          dashboard.getByRole('button', { name: 'Details for Research Sandbox' }),
        );
        const detailsCard = page.getByRole('dialog', {
          name: 'Sandbox details for Research Sandbox',
        });
        const identifier = detailsCard.getByRole('group', { name: /^Sandbox ID: / });
        await expect(identifier).toBeVisible();
        expect(await renderedTextLines(identifier.locator('code'))).toBe(1);
        await identifier.focus();
        await page.keyboard.press('Tab');
        await expect(
          detailsCard.getByRole('button', { name: 'Copy Sandbox ID for Research Sandbox' }),
        ).toBeFocused();
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await page.screenshot({ path: info.outputPath('operations-identifier-focus.png') });
        await page.keyboard.press('Escape');
        await expect(detailsCard).toHaveCount(0);

        const form = page.getByRole('form', { name: 'Usage filters' });
        const from = form.getByLabel('Usage range from');
        const to = form.getByLabel('Usage range to');
        await expect(form.getByRole('button', { name: /Apply.*filters/i })).toHaveCount(0);
        const originalFrom = '2026-11-29T10:00';
        const originalTo = '2026-11-29T11:00';
        const range = form.getByRole('button', { name: 'Usage time range' });
        const popup = page.locator('.picker__popup');
        const custom = popup.getByRole('option', { name: 'Custom (up to 30 days)', exact: true });
        await range.scrollIntoViewIfNeeded();
        await range.press('Enter');
        await expect(custom).toBeVisible();
        if (width === 390) {
          const scrolled = await range.evaluate(async (anchor) => {
            const panel = anchor.closest('.operator-scroll');
            if (!panel) throw new Error('Missing Operations scroll panel');
            const before = panel.scrollTop;
            const direction = before > 28 ? -1 : 1;
            panel.scrollTop += direction * 28;
            await new Promise<void>((resolve) =>
              requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
            );
            return panel.scrollTop !== before;
          });
          expect(scrolled).toBe(true);
          await expect(range).toBeInViewport({ ratio: 1 });
          await expect(custom).toBeVisible();
        }
        await custom.click();

        // A browser helper may assign the DOM value before dispatching change.
        // The next date edit must preserve that value even if React suppresses onChange.
        await from.evaluate((input: HTMLInputElement, value) => {
          input.value = value;
          input.dispatchEvent(new Event('change', { bubbles: true }));
        }, originalFrom);
        await expect(from).toHaveValue(originalFrom);
        await to.fill(originalTo);
        await expect(from).toHaveValue(originalFrom);
        await expect(to).toHaveValue(originalTo);
        expect(metrics.creates).toHaveLength(1);
        await expect.poll(() => metrics.creates).toHaveLength(2);
        expect(metrics.creates.at(-1)).toMatchObject({
          admin: true,
          input: {
            from: Date.parse(`${originalFrom}:00+08:00`) / 1000,
            to: Date.parse(`${originalTo}:00+08:00`) / 1000,
          },
        });
        await expect(page).toHaveURL(/[?&]range=custom(?:&|$)/);
        await expect(page.locator('.usage-metrics')).toHaveAttribute(
          'data-usage-state',
          'committed',
        );
        await expect(from).toHaveValue(originalFrom);
        await expect(to).toHaveValue(originalTo);
        await form.screenshot({
          path: info.outputPath('applied-range.png'),
          animations: 'disabled',
        });

        for (const [invalidFrom, invalidTo] of [
          ['2026-11-29T12:00', originalTo],
          ['2026-10-29T10:00', originalTo],
          [originalFrom, '2026-11-30T01:00'],
        ] as const) {
          const previousTo = await to.inputValue();
          await from.fill(invalidFrom);
          await expect(to).toHaveValue(previousTo);
          await to.fill(invalidTo);
          await expect(from).toHaveValue(invalidFrom);
          await expect(form.getByRole('alert')).toContainText('From must be earlier than To.');
          await expect(from).toHaveValue(invalidFrom);
          await expect(to).toHaveValue(invalidTo);
          expect(metrics.creates).toHaveLength(2);
        }
        await form.screenshot({
          path: info.outputPath('invalid-range.png'),
          animations: 'disabled',
        });
        expect(boundary.errors).toEqual([]);
      });
    }
  }
});
