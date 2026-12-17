import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';

// Pin the public badge silhouette independently of the bundled Web artwork.
const silhouette = 'M9 4h14v3h4v4h3v14h-3v3h-6v-3h-2v3h-6v-3h-2v3H5v-3H2V11h3V7h4z';

const badges = [
  { name: 'CMA', width: '76', fixture: (theme: string) => `cma-${theme}-generic.svg` },
  {
    name: 'Open in CMA',
    width: '126',
    fixture: (theme: string) => `open_in_cma-${theme}-available.svg`,
  },
] as const;

for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    for (const badgeSpec of badges) {
      test(`LOCAL ${badgeSpec.name} public badge at ${width}px in ${colorScheme}`, async ({
        page,
      }, info) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ colorScheme });

        for (const theme of ['light', 'dark', 'auto'] as const) {
          // The Rust route tests compare public responses to these SVGs.
          const file = badgeSpec.fixture(theme);
          const svg = readFileSync(
            new URL(
              `../../api/crates/layer1-public/tests/fixtures/trigger-badges/${file}`,
              import.meta.url,
            ),
          );
          await page.goto(`data:image/svg+xml;base64,${svg.toString('base64')}`);
          const badge = page.getByRole('img', { name: badgeSpec.name, exact: true });
          await expect(badge).toHaveAttribute('width', badgeSpec.width);
          await expect(badge).toHaveAttribute('height', '32');
          await expect(badge.locator('path[d^="M71 71 A30 30"]')).toHaveCount(0);
          const outline = badge.locator(`path[d="${silhouette}"]`);
          const dark = theme === 'dark' || (theme === 'auto' && colorScheme === 'dark');
          await expect(outline).toHaveCSS('fill', dark ? 'rgb(209, 249, 100)' : 'rgb(24, 24, 27)');
          await expect(badge.locator('rect').first()).toHaveCSS(
            'fill',
            dark ? 'rgb(13, 17, 23)' : 'rgb(255, 255, 255)',
          );
          await badge.screenshot({ path: info.outputPath(`${file.replace('.svg', '')}.png`) });
        }
      });
    }
  }
}
