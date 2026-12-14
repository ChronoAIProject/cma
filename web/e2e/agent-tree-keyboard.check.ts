import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

async function expectSingleTabStop(tree: Locator, row: Locator) {
  await expect(row).toHaveAttribute('tabindex', '0');
  await expect
    .poll(() =>
      tree.evaluate(
        (element) =>
          [...element.querySelectorAll('*')].filter(
            (node) => node instanceof HTMLElement && node.tabIndex >= 0 && node.checkVisibility(),
          ).length,
      ),
    )
    .toBe(1);
}

async function tabOutAndBack(page: Page, tree: Locator, row: Locator) {
  await page.keyboard.press('Tab');
  await expect(tree.locator(':focus')).toHaveCount(0);
  await page.keyboard.press('Shift+Tab');
  await expect(row).toBeFocused();
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Tasks and Environments trees use one Tab stop at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const first = { ...boundary.agent, title: 'First example Agent' };
      const second = { ...first, id: 'agt_second', title: 'Second example Agent' };
      const summary = boundary.workspace.agents.find(({ id }) => id === first.id)!;
      boundary.agent = first;
      boundary.otherAgents = [second];
      boundary.workspace = {
        ...boundary.workspace,
        agents: [
          { ...summary, title: first.title },
          { ...summary, id: second.id, title: second.title },
        ],
        agent_count: 2,
      };
      await boundary.route(page, baseURL!);
      await boundary.addSiblingDirectory(page);
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto(`/agents/${first.id}`);
      if (width === 390) {
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEditable();
        await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
      }
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);

      const tasks = page.getByRole('tree', { name: 'Personal Agents' });
      const task = tasks.getByRole('treeitem', { name: /First example Agent/ });
      const other = tasks.getByRole('treeitem', { name: /Second example Agent/ });
      await expect(other).toBeVisible();
      await expectSingleTabStop(tasks, task);
      const filter = page.getByRole('button', { name: 'Filter', exact: true });
      if (width === 390) {
        const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
        await expect(drawer.getByRole('link', { name: 'CMA home', exact: true })).toBeFocused();
        for (let step = 0; step < 12; step += 1) {
          if (await filter.evaluate((element) => element === document.activeElement)) break;
          await page.keyboard.press('Tab');
          await expect(drawer.locator(':focus')).toHaveCount(1);
        }
        await expect(filter).toBeFocused();
      } else {
        await filter.focus();
      }
      await page.keyboard.press('Tab');
      await expect(task).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(filter).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(task).toBeFocused();
      await page.keyboard.press('Shift+F10');
      const selectedMenu = page.getByRole('menu', { name: /^Actions for/ });
      await expect(selectedMenu.getByRole('menuitem').first()).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(task).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(filter).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(task).toBeFocused();
      await task.focus();
      await page.keyboard.press('Home');
      await page.keyboard.press('ArrowDown');
      const last = tasks.getByRole('treeitem').last();
      await expect(last).toBeFocused();
      await expectSingleTabStop(tasks, last);
      await tabOutAndBack(page, tasks, last);
      await page.keyboard.press('Shift+F10');
      const menu = page.getByRole('menu', { name: /^Actions for/ });
      await expect(menu.getByRole('menuitem').first()).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(last).toBeFocused();
      await page.keyboard.press('Shift+F10');
      await expect(menu.getByRole('menuitem').first()).toBeFocused();
      await tabOutAndBack(page, tasks, last);
      await expect(menu).toHaveCount(0);

      await page.getByRole('button', { name: 'Environments', exact: true }).press('Enter');
      const environments = page.getByRole('tree', { name: 'Active sandboxes' });
      const sandbox = environments.locator('[role="treeitem"][aria-level="1"]').first();
      await expect(sandbox).toHaveAttribute('aria-expanded', 'false');
      await sandbox.press('ArrowRight');
      await expect(sandbox).toHaveAttribute('aria-expanded', 'true');
      await expect(sandbox).toBeFocused();
      await expect(
        environments.getByRole('treeitem', { name: /First example Agent/ }),
      ).toBeVisible();
      const workspace = environments.locator('[role="treeitem"][aria-level="2"]').first();
      await sandbox.focus();
      await page.keyboard.press('ArrowRight');
      await expect(workspace).toBeFocused();
      await expectSingleTabStop(environments, workspace);
      await page.keyboard.press('ArrowLeft');
      await expect(workspace).toHaveAttribute('aria-expanded', 'false');
      await page.keyboard.press('ArrowLeft');
      await expect(sandbox).toBeFocused();
      await tabOutAndBack(page, environments, sandbox);
      await page.keyboard.press('Shift+F10');
      await expect(menu.getByRole('menuitem', { name: /^Pause\b/ })).toBeVisible();
      await expect(menu.getByRole('menuitem', { name: /^Delete\b/ })).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(sandbox).toBeFocused();
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
