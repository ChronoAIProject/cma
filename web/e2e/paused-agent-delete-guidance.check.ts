import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, navigation, noEffects, resourceRow } from './resource-lifecycle.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL paused Agent deletion guidance at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      boundary.sandbox = {
        ...boundary.sandbox,
        status: 'paused',
        lifecycle: { pause: { allowed: false, reason: 'not_active' }, revive: { allowed: true } },
      };
      boundary.agent = {
        ...boundary.agent,
        status: 'paused',
        sandbox: { ...boundary.agent.sandbox, status: 'paused' },
      };
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.map((agent) => ({ ...agent, status: 'paused' })),
      };
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);

      for (const source of ['header', 'task-row'] as const) {
        await page.goto(`/agents/${boundary.agent.id}`);
        // The deferred composer may claim unoccupied focus when it first becomes usable.
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEditable();
        if (source === 'task-row') {
          if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
          else await navigation(page, true);
        }
        const trigger =
          source === 'header'
            ? page.getByRole('button', { name: 'More Agent actions', exact: true })
            : resourceRow(page, 'agent', boundary.agent.id).getByRole('button', {
                name: /^Options for /,
              });
        const menu = page.getByRole('menu');
        const remove = menu.getByRole('menuitem', {
          name: source === 'header' ? /^Delete task\b/ : /^Delete\b/,
        });
        const recovery = menu.getByRole('menuitem', { name: /^Open Sandbox to resume\b/ });
        const reason = 'Resume the Sandbox before deleting this Agent and its Worktree.';
        await expect(async () => {
          if (await menu.isVisible()) await page.keyboard.press('Escape');
          await trigger.press('Enter');
          await expect(remove).toContainText(reason, { timeout: 500 });
        }).toPass({ timeout: 10_000 });
        await expect(remove).toHaveAttribute('aria-disabled', 'true');

        await expect(recovery).toHaveCount(1);
        await expect(recovery).toHaveAttribute('href', `/sandboxes/${boundary.sandbox.id}`);
        await expect(recovery).toContainText(
          'To delete the Sandbox and all its Workspaces and Agents, open its page and choose Delete Sandbox.',
        );
        await page.keyboard.press('Home');
        const menuItems = menu.getByRole('menuitem');
        for (let index = 0; index < (await menuItems.count()); index += 1) {
          if (await recovery.evaluate((element) => element === document.activeElement)) break;
          await page.keyboard.press('ArrowDown');
        }
        await expect(recovery).toBeFocused();
        await insideViewport(menu);
        await page.screenshot({
          path: info.outputPath(`guidance-${source}-${width}-${theme}.png`),
        });
        await page.keyboard.press('Enter');
        await expect(page).toHaveURL(`${baseURL}/sandboxes/${boundary.sandbox.id}`);
        await expect(page.getByRole('button', { name: 'Resume', exact: true })).toBeEnabled();
        noEffects(boundary);
      }
    });

    test(`LOCAL Agent delete confirmation retains focus while pausing at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      boundary.agent = { ...boundary.agent, status: 'stopped' };
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.map((agent) => ({ ...agent, status: 'stopped' })),
      };
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.clock.install();
      await boundary.route(page, baseURL!);
      await page.goto(`/agents/${boundary.agent.id}`);

      const trigger = page.getByRole('button', { name: 'More Agent actions' });
      const deleteTask = page.getByRole('menuitem', { name: /^Delete task/ });
      await expect(async () => {
        if ((await trigger.getAttribute('aria-expanded')) !== 'true') await trigger.press('Enter');
        await expect(deleteTask).toBeEnabled({ timeout: 500 });
      }).toPass({ timeout: 10_000 });
      await deleteTask.click();
      const dialog = page.getByRole('dialog', { name: 'Delete Agent', exact: true });
      const confirm = dialog.getByRole('button', { name: 'Delete Agent', exact: true });
      await dialog.getByRole('checkbox').check();
      await expect(confirm).toBeEnabled();
      await confirm.focus();

      boundary.sandbox = { ...boundary.sandbox, status: 'pausing' };
      await page.clock.runFor(1500);
      await expect(confirm).toBeDisabled();
      await expect(dialog.getByRole('status')).toHaveText(
        'Wait for the Sandbox to finish pausing. Resume it before deleting this Agent and its Worktree.',
      );
      await expect(confirm).toBeFocused();
      await page.keyboard.press('Enter');
      noEffects(boundary);

      boundary.sandbox = { ...boundary.sandbox, status: 'paused' };
      await page.clock.runFor(1500);
      await expect(dialog.getByRole('status')).toHaveText(
        'Resume the Sandbox before deleting this Agent and its Worktree.',
      );
      await expect(confirm).toBeDisabled();
      await expect(confirm).toBeFocused();
      noEffects(boundary);
    });
  }
}
