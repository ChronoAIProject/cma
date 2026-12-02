import { expect, test, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

async function focusedRow(tree: Locator) {
  return tree.evaluate((root) => {
    const selected = document.activeElement?.closest<HTMLElement>('[data-node-id]');
    return selected && root.contains(selected) ? selected.dataset.nodeId : null;
  });
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Navigation tree keyboard probe at ${width}px in ${theme}`, async ({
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
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto(`/agents/${first.id}`);
      if (width === 390) {
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEditable();
        await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
      }
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const tasks = page
        .locator('[role="tree"],[role="treegrid"]')
        .filter({
          has: page.locator(`[data-node-id="agent:${second.id}"]`),
        })
        .first();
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
      await page.getByRole('button', { name: 'Environments', exact: true }).press('Enter');
      const environments = page.locator('[aria-label="Live sandboxes"][role]');
      const root = environments.locator('[data-level="1"]').first();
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
      results.disclosureControls = Boolean(await disclosure.getAttribute('aria-controls'));
      await page.keyboard.press('ArrowLeft');
      results.leftToParent =
        (await focusedRow(environments)) === (await root.getAttribute('data-node-id'));
      await workspace.focus();
      await page.keyboard.press('ArrowRight');
      results.rightExpands =
        (await workspace.getAttribute('aria-expanded')) === 'true' &&
        (await focusedRow(environments)) === workspaceKey;
      await info.attach('keyboard', {
        body: JSON.stringify(results),
        contentType: 'application/json',
      });
      expect(results).toMatchObject({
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
