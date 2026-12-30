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
      await expectWidth(272);
      await hide.press('Enter');
      await expectWidth(56);
      await show.press('Enter');
      await expectWidth(272);
      await hide.press('Enter');
      await expectWidth(56);
    } finally {
      await cdp.detach();
    }
  });

  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL drawer preserves focus, reflow and status paint in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: theme });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
      const fixture = new LocalStartup();
      const current = fixture.workspace.agents[0]!;
      fixture.workspace = {
        ...fixture.workspace,
        agents: [
          current,
          { ...current, id: 'agt_approval', title: 'Approval task', status: 'waiting_approval' },
          { ...current, id: 'agt_failed', title: 'Failed task', status: 'failed' },
        ],
      };
      await fixture.route(page, baseURL!);
      await routePolicy(page);
      await page.route('**/auth/session', (route) =>
        route.fulfill({
          json: {
            authenticated: true,
            subject: 'local-owner',
            display_name: 'Local owner',
            capabilities: [
              'use_own_sandboxes',
              'create_sandbox',
              'publish_triggers',
              'read_activity_log',
            ],
          },
        }),
      );
      await page.goto('/agents/agt_contract');
      await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeVisible();
      const title = page.locator('.agent-toolbar__title');
      const opener = page.getByRole('button', { name: 'Show navigation', exact: true });
      const titleBounds = await title.boundingBox();
      const openerBounds = await opener.boundingBox();
      if (!titleBounds || !openerBounds) throw new Error('The mobile Agent header must be visible');
      expect(titleBounds.x).toBe(100);
      const titleCenter = titleBounds.y + titleBounds.height / 2;
      const openerCenter = openerBounds.y + openerBounds.height / 2;
      expect(Math.abs(titleCenter - openerCenter)).toBeLessThanOrEqual(1);
      await opener.press('Enter');
      const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
      const row = drawer.locator('.tree-row[data-node-id="agent:agt_contract"]');
      await expect(row).toHaveAttribute('aria-selected', 'true');
      await row.focus();
      await expect(row).toBeFocused();
      await expect(row).toHaveCSS('box-shadow', /0px 0px 0px 4px/);
      const rowBounds = (await row.boundingBox())!;
      const listBounds = (await drawer.locator('.manager-navigation__list').boundingBox())!;
      expect(rowBounds.x - 4).toBeGreaterThanOrEqual(listBounds.x);
      expect(rowBounds.x + rowBounds.width + 4).toBeLessThanOrEqual(
        listBounds.x + listBounds.width,
      );
      const tasks = drawer.getByRole('tree', { name: 'Personal Agents' });
      await expect(tasks.getByText('Waiting for approval', { exact: true })).toHaveCSS(
        'color',
        theme === 'light' ? 'rgb(138, 100, 22)' : 'rgb(240, 206, 130)',
      );
      await expect(tasks.getByText('Failed', { exact: true })).toHaveCSS(
        'color',
        theme === 'light' ? 'rgb(178, 58, 42)' : 'rgb(255, 150, 137)',
      );
      await page.screenshot({ path: info.outputPath('selected-agent-focus.png') });

      await page.setViewportSize({ width: 195, height: 422 });
      const services = drawer.getByRole('navigation', { name: 'Services' }).getByRole('link');
      await expect(services).toHaveCount(4);
      for (const service of await services.all()) {
        const { width, height } = (await service.boundingBox())!;
        expect(width).toBeGreaterThanOrEqual(44);
        expect(height).toBeGreaterThanOrEqual(44);
        await expect(service).toBeInViewport({ ratio: 1 });
      }
      const environments = drawer.getByRole('button', { name: 'Environments', exact: true });
      const filter = drawer.getByRole('button', { name: 'Filter', exact: true });
      await insideViewport(environments);
      await insideViewport(filter);
      const environmentBounds = (await environments.boundingBox())!;
      const filterBounds = (await filter.boundingBox())!;
      expect(environmentBounds.y + environmentBounds.height).toBeLessThanOrEqual(filterBounds.y);
      await environments.focus();
      await page.keyboard.press('Tab');
      await expect(filter).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(row).toBeFocused();
      await expect(row).toHaveCSS('box-shadow', /0px 0px 0px 4px/);
      await expect(row).toBeInViewport({ ratio: 1 });
      const zoomedRow = (await row.boundingBox())!;
      const navigation = (await drawer.locator('.sidebar__navigation').boundingBox())!;
      expect(zoomedRow.y - 4).toBeGreaterThanOrEqual(navigation.y);
      expect(zoomedRow.y + zoomedRow.height + 4).toBeLessThanOrEqual(
        navigation.y + navigation.height,
      );
      await page.screenshot({ path: info.outputPath('zoomed-agent-focus.png') });
      await page.keyboard.press('Shift+Tab');
      await expect(filter).toBeFocused();
      await filter.press('Enter');
      await expect(filter).toHaveAttribute('aria-expanded', 'true');
      await page.screenshot({ path: info.outputPath('drawer-reflow.png') });

      await page.goto('/');
      await opener.press('Enter');
      const newAgent = drawer.getByRole('button', { name: 'New agent', exact: true });
      await expect(newAgent).toHaveClass(/sidebar__new--active/);
      await expect(newAgent).toHaveCSS('border-inline-start-color', 'rgb(200, 243, 76)');
      expect(fixture.errors).toEqual([]);
      expect(fixture.writes).toEqual([]);
    });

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
        const account = sidebar.getByRole('button', { name: /Account menu for/ });
        const themeToggle = sidebar.getByRole('button', {
          name: theme === 'light' ? 'Switch to dark theme' : 'Switch to light theme',
        });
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
          await expect(themeToggle).toBeFocused();
          await page.keyboard.press('Shift+Tab');
          await expect(account).toBeFocused();
          await page.keyboard.press('Tab');
          await expect(themeToggle).toBeFocused();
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
          await page.keyboard.press('Shift+Tab');
          await expect(account).toBeFocused();
          await page.keyboard.press('Enter');
          await expect(page.getByRole('menu', { name: 'Account' })).toBeVisible();
          await page.keyboard.press('Escape');
          await expect(account).toBeFocused();
          const search = sidebar.getByRole('button', { name: 'Search', exact: true });
          await search.press('Enter');
          await expect(page.getByRole('combobox', { name: 'Search commands' })).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(search).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(opener).toBeFocused();
          await expect(sidebar).toBeHidden();
        } else {
          await settleShell(page, width, 272);
          await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toHaveCount(
            0,
          );
          await resize.focus();
          await page.keyboard.press('ArrowRight');
          await settleShell(page, width, 288);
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
