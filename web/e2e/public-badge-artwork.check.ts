import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';

const markPaths = Object.fromEntries(
  (['light', 'dark'] as const).map((theme) => {
    const mark = readFileSync(
      new URL(`../src/assets/brand/pixel/mark-${theme}.svg`, import.meta.url),
      'utf8',
    );
    const paths = [...mark.matchAll(/<path[^>]+d="([^"]+)"/g)].map((match) => match[1]);
    if (paths.length === 0) throw new Error('The refreshed brand asset has no silhouette.');
    return [theme, paths];
  }),
);
for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`LOCAL generic public badge at ${width}px in ${colorScheme}`, async ({ page }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme });

      for (const theme of ['light', 'dark', 'auto'] as const) {
        // The Rust route test compares the real public response to this SVG.
        const svg = readFileSync(
          new URL(
            `../../api/crates/layer1-public/tests/fixtures/trigger-badges/cma-${theme}-generic.svg`,
            import.meta.url,
          ),
        );
        await page.goto(`data:image/svg+xml;base64,${svg.toString('base64')}`);
        const badge = page.getByRole('img', { name: 'CMA', exact: true });
        await expect(badge).toHaveAttribute('width', '76');
        await expect(badge).toHaveAttribute('height', '32');
        await expect(badge.locator('path[d^="M71 71 A30 30"]')).toHaveCount(0);
        const dark = theme === 'dark' || (theme === 'auto' && colorScheme === 'dark');
        const selected = dark ? 'dark' : 'light';
        const inactive = dark ? 'light' : 'dark';
        const outline = badge.locator(`path[d="${markPaths[selected]?.[0]}"]`);
        await expect(outline).toBeVisible();
        await expect(outline).toHaveCSS('fill', dark ? 'rgb(209, 244, 108)' : 'rgb(27, 26, 31)');
        for (const path of markPaths[selected] ?? []) {
          await expect(badge.locator(`path[d="${path}"]:visible`)).toHaveCount(1);
        }
        await expect(badge.locator(`path[d="${markPaths[inactive]?.[0]}"]`)).toBeHidden();
        await expect(badge.locator('rect').first()).toHaveCSS(
          'fill',
          dark ? 'rgb(13, 17, 23)' : 'rgb(255, 255, 255)',
        );
        await badge.screenshot({
          path: info.outputPath(`badge-${theme}-${width}-${colorScheme}.png`),
        });
      }
    });
  }
}
