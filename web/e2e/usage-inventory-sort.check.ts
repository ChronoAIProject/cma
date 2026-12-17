import { expect, test } from '@playwright/test';
import { setupUsageRedesign } from './redesign-usage.fixture';

const columns = [
  { label: 'Sandbox', sort: 'name' },
  { label: 'Status', sort: 'status' },
  { label: 'Last activity (SGT)', sort: 'last_activity_at' },
] as const;

const pickerOptions = [
  ['Sandbox name', 'name'],
  ['Status', 'status'],
  ['Allocated CPU', 'allocated_cpu_core_hours'],
  ['Allocated memory', 'allocated_memory_gib_hours'],
  ['Allocated disk', 'allocated_disk_gib_hours'],
  ['Measured CPU', 'cpu_mean_cores'],
  ['Measured memory', 'memory_mean_bytes'],
  ['Measured disk', 'disk_latest_bytes'],
  ['Last activity', 'last_activity_at'],
] as const;

for (const theme of ['light', 'dark']) {
  test(`LOCAL Usage narrow sort controls follow visible rows in ${theme} mode`, async ({
    page,
    baseURL,
  }) => {
    const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, {
      theme,
      measured: true,
    });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/usage');
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    const region = dialog.getByRole('region', { name: 'Sandbox inventory' });
    const picker = dialog.getByRole('button', { name: 'Sort usage inventory' });
    const direction = dialog.getByRole('button', { name: 'Sort ascending', exact: true });
    const firstRow = region.getByRole('button', { name: 'Example environment', exact: true });
    await expect(firstRow).toBeVisible();

    await expect(region.getByRole('columnheader').getByRole('button')).toHaveCount(0);
    await picker.focus();
    for (const target of [direction, region, firstRow]) {
      await page.keyboard.press('Tab');
      await expect(target).toBeFocused();
      await expect(target).toBeInViewport();
    }
    for (const target of [region, direction, picker]) {
      await page.keyboard.press('Shift+Tab');
      await expect(target).toBeFocused();
      await expect(target).toBeInViewport();
    }

    for (const [label, sort] of pickerOptions) {
      await picker.press('Enter');
      await expect(picker).toBeInViewport();
      await page.getByRole('option', { name: label, exact: true }).click();
      await expect(picker).toBeFocused();
      await expect(picker).toHaveText(label);
      await expect
        .poll(
          () => metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes')).at(-1)?.search,
        )
        .toContain(`sort=${sort}&order=asc`);
    }
    const ascending = dialog.getByRole('button', { name: 'Sort descending', exact: true });
    await page.keyboard.press('Tab');
    await expect(ascending).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(direction).toBeFocused();
    await expect
      .poll(() => metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes')).at(-1)?.search)
      .toContain('sort=last_activity_at&order=desc');
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });

  test(`LOCAL Usage wide header sorting and resize keep focus visible in ${theme} mode`, async ({
    page,
    baseURL,
  }) => {
    const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, {
      theme,
      measured: true,
    });
    let releaseActivitySort!: () => void;
    const activitySort = new Promise<void>((resolve) => {
      releaseActivitySort = resolve;
    });
    await page.route(
      (url) =>
        url.pathname.endsWith('/sandboxes') &&
        url.searchParams.get('sort') === 'last_activity_at' &&
        url.searchParams.get('order') === 'asc',
      async (route) => {
        await activitySort;
        await route.fallback();
      },
    );
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto('/usage');
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    const dialog = page.getByRole('dialog', { name: 'Your usage' });
    const picker = dialog.getByRole('button', { name: 'Sort usage inventory' });
    const region = dialog.getByRole('region', { name: 'Sandbox inventory' });
    const firstRow = region.getByRole('button', { name: 'Example environment', exact: true });
    await expect(firstRow).toBeVisible();

    await region.focus();
    try {
      for (const { label, sort } of columns) {
        const header = region.getByRole('columnheader', {
          name: `Sort by ${label} ascending`,
          exact: true,
        });
        const button = header.getByRole('button');
        await page.keyboard.press('Tab');
        await expect(button).toBeFocused();
        await expect(button).toBeInViewport();
        await expect(button).not.toHaveCSS('box-shadow', 'none');
        await page.keyboard.press('Enter');
        const sortedHeader = region.getByRole('columnheader', {
          name: `Sort by ${label} descending`,
          exact: true,
        });
        await expect(sortedHeader).toHaveAttribute('aria-sort', 'ascending');
        await expect(sortedHeader.getByRole('button')).toBeFocused();
        if (sort !== 'last_activity_at') {
          await expect
            .poll(
              () =>
                metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes')).at(-1)?.search,
            )
            .toContain(`sort=${sort}&order=asc`);
          await expect(firstRow).toBeVisible();
        }
      }
      await expect(region.getByRole('table')).toHaveAttribute('aria-busy', 'true');
      await page.setViewportSize({ width: 390, height: 844 });
      await expect(picker).toBeFocused();
      await expect(picker).toBeInViewport();
    } finally {
      releaseActivitySort();
    }

    await expect(firstRow).toBeVisible();
    expect(
      metrics.reads.filter((url) => url.pathname.endsWith('/sandboxes')).at(-1)?.search,
    ).toContain('sort=last_activity_at&order=asc');
    await expect(picker).toBeFocused();
    await expect(picker).toBeInViewport();
    await expect(picker).not.toHaveCSS('box-shadow', 'none');
    await expect(region.getByRole('columnheader').getByRole('button')).toHaveCount(0);
    await expect(picker).toHaveText('Last activity');
    await page.setViewportSize({ width: 1600, height: 900 });
    await expect(region.getByRole('columnheader').getByRole('button')).toHaveCount(3);
    await expect(
      region.getByRole('columnheader', { name: 'Sort by Last activity (SGT) descending' }),
    ).toHaveAttribute('aria-sort', 'ascending');
    await expect(picker).toBeFocused();
    await firstRow.focus();
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(region.getByRole('columnheader').getByRole('button')).toHaveCount(0);
    await expect(firstRow).toBeFocused();
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
