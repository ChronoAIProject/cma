import { test, expect, type Locator } from '@playwright/test';
import { setupUsageRedesign } from './redesign-usage.fixture';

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
