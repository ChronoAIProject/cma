import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const title = 'Quarterly plan';

for (const width of [320, 390, 640, 768, 1024, 1440]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const sidebar of ['open', 'closed']) {
      test(`Agent reload toolbar at ${width}px in ${theme} with navigation ${sidebar}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width < 640 ? 844 : 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), theme);
        const fixture = new LocalAgentV2();
        fixture.boundary.agent = { ...fixture.boundary.agent, title };
        await fixture.route(page, baseURL!);
        const path = `/agents/${fixture.boundary.agent.id}`;
        const toolbar = page.locator('[data-agent-toolbar]');
        const loading = page.locator('.agent-surface--loading');
        try {
          await page.goto(path);
          await expect(toolbar.getByRole('heading', { name: title })).toBeVisible();
          let release!: () => void;
          const pending = new Promise<void>((resolve) => {
            release = resolve;
          });
          await page.route(
            `**/api/v1/workspaces/${fixture.boundary.workspace.id}`,
            async (route) => {
              if (route.request().method() === 'GET') await pending;
              await route.fallback();
            },
          );
          try {
            await page.reload({ waitUntil: 'domcontentloaded' });
            await expect(loading).toBeVisible();
            await page.evaluate(() => document.fonts.ready);
            const navigation = page.getByRole('button', {
              exact: true,
              name: sidebar === 'open' ? 'Show navigation' : 'Hide navigation',
            });
            if (await navigation.isVisible()) await navigation.click();
            await expect(page.locator('.frame__sidebar .sidebar')).toHaveClass(
              sidebar === 'open' ? /^(?!.*sidebar--collapsed)/ : /sidebar--collapsed/,
            );
            await expect(loading.locator('h1')).toHaveText('Opening task');
            await expect(loading.locator('h1')).toHaveClass('sr-only');
            await expect(loading.locator('h1')).toHaveCount(1);
            await expect(toolbar).toBeVisible();
            const geometry = () =>
              toolbar.evaluate((element) => {
                const { x, y, width, height } = element.getBoundingClientRect();
                const { padding, borderBottomWidth, borderBottomColor } = getComputedStyle(element);
                return { x, y, width, height, padding, borderBottomWidth, borderBottomColor };
              });
            const reserved = await geometry();
            if ((width === 390 && sidebar === 'closed') || (width === 1440 && sidebar === 'open'))
              await page.screenshot({ path: info.outputPath('after.png') });
            release();
            await expect(toolbar.locator('h1')).toHaveText(title);
            expect(await geometry()).toEqual(reserved);
            await info.attach('toolbar-geometry', {
              body: JSON.stringify(reserved),
              contentType: 'application/json',
            });
            if ((width === 390 && sidebar === 'closed') || (width === 1440 && sidebar === 'open'))
              await page.screenshot({ path: info.outputPath('ready.png') });
          } finally {
            release();
          }
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
}
