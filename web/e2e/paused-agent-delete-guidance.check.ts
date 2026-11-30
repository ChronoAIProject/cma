import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, navigation, noEffects, resourceRow } from './resource-lifecycle.fixture';

const guidanceEnabled = process.env.VITE_PAUSED_AGENT_DELETE_GUIDANCE_ENABLED === 'true';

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
        const remove = page.getByRole('menuitem', {
          name: source === 'header' ? /^Delete task\b/ : /^Delete\b/,
        });
        const recovery = page.getByRole('menuitem', { name: /^Open Sandbox to resume\b/ });
        const reason = guidanceEnabled
          ? 'Resume the Sandbox before deleting this Agent and its Worktree.'
          : 'Available when the Sandbox is active.';
        await expect(async () => {
          if ((await trigger.getAttribute('aria-expanded')) === 'true') {
            await page.keyboard.press('Escape');
          }
          await trigger.press('Enter');
          await expect(remove).toContainText(reason, { timeout: 500 });
        }).toPass({ timeout: 10_000 });
        await expect(remove).toHaveAttribute('aria-disabled', 'true');

        if (guidanceEnabled) {
          await expect(recovery).toHaveAttribute('href', `/sandboxes/${boundary.sandbox.id}`);
          await expect(recovery).toContainText(
            'To delete the Sandbox and all its Workspaces and Agents, open its page and choose Delete Sandbox.',
          );
          await page.keyboard.press('Home');
          const menuItems = page.getByRole('menuitem');
          for (let index = 0; index < (await menuItems.count()); index += 1) {
            if (await recovery.evaluate((element) => element === document.activeElement)) break;
            await page.keyboard.press('ArrowDown');
          }
          await expect(recovery).toBeFocused();
          await insideViewport(page.getByRole('menu'));
          await page.screenshot({
            path: info.outputPath(`guidance-${source}-${width}-${theme}.png`),
          });
          await page.keyboard.press('Enter');
          await expect(page).toHaveURL(`${baseURL}/sandboxes/${boundary.sandbox.id}`);
          await expect(page.getByRole('button', { name: 'Resume', exact: true })).toBeEnabled();
        } else {
          await expect(recovery).toHaveCount(0);
        }
        noEffects(boundary);
      }
    });
  }
}
