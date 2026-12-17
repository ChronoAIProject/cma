import { expect, test, type Locator, type TestInfo } from '@playwright/test';
import axe from 'axe-core';
import { LocalStartup } from './agent-startup-fixtures';
import { emulateHidden } from './fe-auth-reads.fixture';

async function focusedRow(tree: Locator) {
  return tree.evaluate((root) => {
    const selected = document.activeElement?.closest<HTMLElement>('[data-node-id]');
    return selected && root.contains(selected) ? selected.dataset.nodeId : null;
  });
}

async function capture(root: Locator, name: string, info: TestInfo) {
  const path = info.outputPath(`${name}.png`);
  await root.screenshot({ path, animations: 'disabled' });
  await info.attach(name, { path, contentType: 'image/png' });
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Navigation tree preserves keyboard and disclosure behavior at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const first = { ...boundary.agent, title: 'Alpha example Agent' };
      const second = { ...first, id: 'agt_second', title: 'Zulu example Agent' };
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
      const rows = tasks.locator('[data-node-id]');
      const firstRow = rows.first();
      const lastRow = rows.last();
      await expect(rows).toHaveCount(2);
      const firstKey = await firstRow.getAttribute('data-node-id');
      const lastKey = await lastRow.getAttribute('data-node-id');
      await tasks.evaluate((tree) => {
        const previous = [...document.querySelectorAll<HTMLElement>('a[href], button, [tabindex]')]
          .filter(
            (element) =>
              element.tabIndex >= 0 &&
              !element.matches(':disabled') &&
              !element.closest('[inert]') &&
              element.checkVisibility() &&
              Boolean(element.compareDocumentPosition(tree) & Node.DOCUMENT_POSITION_FOLLOWING),
          )
          .at(-1);
        if (!previous) throw new Error('The fixture requires a focusable control before the tree.');
        previous.focus();
      });
      await page.keyboard.press('Tab');
      const results: Record<string, boolean | number | string | null> = {
        role: await tasks.getAttribute('role'),
        tabEntersSelectedRow: (await focusedRow(tasks)) === `agent:${first.id}`,
      };
      await firstRow.focus();
      await page.keyboard.press('End');
      results.end = (await focusedRow(tasks)) === lastKey;
      await page.keyboard.press('Home');
      results.home = (await focusedRow(tasks)) === firstKey;
      await page.keyboard.press('ArrowDown');
      results.down = (await focusedRow(tasks)) === lastKey;
      await page.keyboard.press('ArrowUp');
      results.up = (await focusedRow(tasks)) === firstKey;
      const prefix = firstKey === `agent:${first.id}` ? 'z' : 'a';
      await page.keyboard.press(prefix);
      results.typeahead = (await focusedRow(tasks)) === lastKey;
      await lastRow.focus();
      await page.keyboard.press('Tab');
      results.exitsTreeInOneTab = (await focusedRow(tasks)) === null;
      await page.keyboard.press('Shift+Tab');
      results.remembersRow = (await focusedRow(tasks)) === lastKey;
      await lastRow.focus();
      await page.keyboard.press('Shift+F10');
      const menu = page.getByRole('menu', { name: /^Actions for/ });
      results.keyboardOptions = await menu.isVisible();
      if (results.keyboardOptions) await page.keyboard.press('Escape');
      results.focusAfterOptions = (await focusedRow(tasks)) === lastKey;
      const navigation = page.locator('.manager-navigation');
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      await capture(navigation, 'tasks', info);
      await page.getByRole('button', { name: 'Environments', exact: true }).press('Enter');
      const environments = page.getByRole('tree', { name: 'Active sandboxes' });
      for (const empty of ['Idle · No tasks', 'Paused', 'Needs attention']) {
        await expect(page.getByRole('region', { name: `${empty} sandboxes` })).toHaveCount(0);
      }
      const root = environments.locator('[data-level="1"]').first();
      await expect(root).toHaveAttribute('aria-expanded', 'false');
      await root.press('ArrowRight');
      await expect(root).toHaveAttribute('aria-expanded', 'true');
      await expect(root).toBeFocused();
      const workspace = environments.locator('[data-level="2"]').first();
      await expect(workspace).toBeVisible();
      await root.focus();
      await page.keyboard.press('ArrowRight');
      results.rightToChild =
        (await focusedRow(environments)) === (await workspace.getAttribute('data-node-id'));
      await workspace.focus();
      await page.keyboard.press('ArrowLeft');
      results.leftCollapses = (await workspace.getAttribute('aria-expanded')) === 'false';
      const workspaceKey = await workspace.getAttribute('data-node-id');
      const disclosure = workspace.locator('button.tree-row__disclosure');
      const controlsId = await disclosure.getAttribute('aria-controls');
      expect(controlsId).toBeTruthy();
      const controlled = environments.locator(`[id="${controlsId}"]`);
      await expect(controlled).toHaveAttribute('hidden', '');
      await page.keyboard.press('ArrowLeft');
      results.leftToParent =
        (await focusedRow(environments)) === (await root.getAttribute('data-node-id'));
      await workspace.focus();
      await page.keyboard.press('ArrowRight');
      results.rightExpands =
        (await workspace.getAttribute('aria-expanded')) === 'true' &&
        (await focusedRow(environments)) === workspaceKey;
      const environmentAgent = environments.getByRole('treeitem', { name: /Zulu example Agent/ });
      await environmentAgent.focus();
      await expect(environmentAgent).toBeFocused();
      await emulateHidden(page, true);
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.filter(({ id }) => id !== second.id),
        agent_count: 1,
      };
      await page.clock.setFixedTime(Date.now() + 61_000);
      const refreshed = boundary.waitForReadBody(
        page,
        new URL(`/api/v1/workspaces/${boundary.workspace.id}`, baseURL),
      );
      await emulateHidden(page, false);
      expect(await refreshed).toMatchObject({ agent_count: 1, agents: [{ id: first.id }] });
      await expect(environmentAgent).toHaveCount(0);
      await expect(workspace).toBeFocused();

      await page.addScriptTag({ content: axe.source });
      const violations = await environments.evaluate(async (tree) => {
        const engine = (window as unknown as { axe: typeof axe }).axe;
        const scan = await engine.run(tree, {
          runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21aa'] },
        });
        return scan.violations.map(({ id, nodes }) => ({
          id,
          targets: nodes.map(({ target }) => target),
        }));
      });
      expect(violations).toEqual([]);

      await capture(navigation, 'environments', info);
      expect(results).toMatchObject({
        role: 'tree',
        tabEntersSelectedRow: true,
        typeahead: true,
        exitsTreeInOneTab: true,
        remembersRow: true,
        end: true,
        home: true,
        down: true,
        up: true,
        keyboardOptions: true,
        focusAfterOptions: true,
        rightToChild: true,
        leftCollapses: true,
        leftToParent: true,
        rightExpands: true,
      });
      expect(boundary.errors).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
