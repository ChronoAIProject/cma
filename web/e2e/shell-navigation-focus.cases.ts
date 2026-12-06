import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, routePolicy, settleShell } from './shell-layout.fixture';

export function registerNavigationFocusCases() {
  test('LOCAL mobile shell settles while identity is still loading', async ({ page, baseURL }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await routePolicy(page);
    await page.route('**/auth/session', async (route) => {
      // Exercise the interval between document load and authenticated shell mount.
      await page.waitForLoadState('load');
      await new Promise((resolve) => setTimeout(resolve, 1200));
      await route.fallback();
    });
    await page.goto('/');
    await settleShell(page, 390, 0);
    await expect(page.getByRole('button', { name: 'Show navigation', exact: true })).toBeVisible();
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });

  test('LOCAL desktop navigation separator reports the current width after collapsing', async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await new LocalStartup().route(page, baseURL!);
    await routePolicy(page);
    await page.goto('/');
    const separator = page.getByRole('separator', { name: 'Resize navigation' });
    const hide = page.getByRole('button', { name: 'Hide navigation', exact: true });
    const show = page.getByRole('button', { name: 'Show navigation', exact: true });
    const cdp = await page.context().newCDPSession(page);
    const expectWidth = async (width: number) => {
      await expect(separator).toHaveAttribute('aria-valuenow', String(width));
      await expect(separator).toHaveAttribute('aria-valuetext', `${width} pixels`);
      await expect
        .poll(async () => {
          const { root } = await cdp.send('DOM.getDocument');
          const { nodeId } = await cdp.send('DOM.querySelector', {
            nodeId: root.nodeId,
            selector: '[aria-label="Resize navigation"]',
          });
          if (!nodeId) return;
          const { nodes } = await cdp.send('Accessibility.getPartialAXTree', {
            nodeId,
            fetchRelatives: false,
          });
          return nodes[0]?.value?.value;
        })
        .toBe(width);
    };
    try {
      await expectWidth(264);
      await hide.press('Enter');
      await expectWidth(56);
      await show.press('Enter');
      await expectWidth(264);
      await hide.press('Enter');
      await expectWidth(56);
    } finally {
      await cdp.detach();
    }
  });

  for (const theme of ['light', 'dark'] as const) {
    for (const width of [390, 1600]) {
      test(`LOCAL navigation keyboard focus at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await routePolicy(page);
        await page.goto('/');
        const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
        const first = sidebar.getByRole('link', { name: 'CMA home', exact: true });
        const last = sidebar.getByRole('button', { name: /Account menu for/ });
        const resize = page.getByRole('separator', { name: 'Resize navigation' });
        if (width === 390) {
          await settleShell(page, width, 0);
          const opener = page.getByRole('button', { name: 'Show navigation', exact: true });
          await opener.press('Enter');
          await expect(first).toBeFocused();
          const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
          const skip = drawer.getByRole('link', { name: 'Skip to main content', exact: true });
          await expect(drawer).toHaveAttribute('aria-modal', 'true');
          await expect(resize).toHaveCount(0);
          await page.keyboard.press('Shift+Tab');
          await expect(skip).toBeFocused();
          await page.keyboard.press('Shift+Tab');
          await expect(last).toBeFocused();
          await page.keyboard.press('Tab');
          await expect(skip).toBeFocused();
          await page.keyboard.press('Tab');
          await expect(first).toBeFocused();
          await page.keyboard.press('Tab');
          const next = sidebar.locator(':focus');
          await insideViewport(next);
          await expect(first).not.toBeFocused();
          await page.keyboard.press('Shift+Tab');
          await expect(first).toBeFocused();
          await page.screenshot({ path: info.outputPath(`navigation-open-${width}-${theme}.png`) });
          await page.keyboard.press('Shift+Tab');
          await page.keyboard.press('Shift+Tab');
          await page.keyboard.press('Enter');
          await expect(page.getByRole('menu', { name: 'Account' })).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(last).toBeFocused();
          const search = sidebar.getByRole('button', { name: 'Search', exact: true });
          await search.press('Enter');
          await expect(page.getByRole('combobox', { name: 'Search commands' })).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(search).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(opener).toBeFocused();
          await expect(sidebar).toBeHidden();
        } else {
          await settleShell(page, width, 264);
          await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toHaveCount(
            0,
          );
          await resize.focus();
          await page.keyboard.press('ArrowRight');
          await settleShell(page, width, 280);
          await expect(resize).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(sidebar).toBeVisible();
        }
        await page.screenshot({ path: info.outputPath(`navigation-${width}-${theme}.png`) });
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    }
  }
}
