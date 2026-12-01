import { expect, test } from '@playwright/test';
import { acceptedAt, preparationFixture } from './preparation-simplification.fixture';

const at = (seconds: number) => new Date(Date.parse(acceptedAt) + seconds * 1000).toISOString();

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600] as const) {
    for (const desktop of [false, true]) {
      test(`LOCAL preparation timeline for ${desktop ? 'Shared desktop' : 'Cloud computer'} at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const local = await preparationFixture(page, baseURL!, at(0));
        await page.clock.setSystemTime(at(desktop ? 4.4 : -0.2));
        const [sandbox, workspace, service] = desktop ? ([6, 7, 4] as const) : ([1, 2, 3] as const);
        const longest = Math.max(sandbox, workspace, service);
        local.report('workspace_runtime', 'running', at(0));
        local.report('key_scope_ready', 'running', at(0));
        if (desktop) local.report('desktop_preparation', 'running', at(0));
        const steps = [
          ['sandbox_ready', sandbox],
          ['workspace_runtime', workspace],
          ['key_scope_ready', service],
        ] as const;
        for (const [phase, seconds] of [...steps].sort((a, b) => a[1] - b[1]))
          local.report(phase, 'ready', at(seconds));
        local.report('agent_startup', 'running', at(longest));
        local.bind();
        local.boundary.agent = {
          ...local.boundary.agent,
          desktop,
          status: 'ready',
          sandbox: { ...local.boundary.agent.sandbox, status: 'active' },
        };
        local.boundary.sandbox = { ...local.boundary.sandbox, status: 'active' };
        await page.goto('/agent-manager');
        if (desktop) {
          await page.getByRole('button', { name: /^Cloud computer/ }).click();
          await page.getByRole('menuitemcheckbox', { name: 'Shared desktop' }).click();
          await page.keyboard.press('Escape');
        }
        await page.getByLabel('Your task', { exact: true }).fill('Synthetic setup timeline');
        await page.getByRole('button', { name: 'Start task', exact: true }).click();
        await expect(page).toHaveURL(new RegExp(`/agents/${local.boundary.agent.id}$`));
        const preparation = page.getByRole('region', { name: 'Task preparation' });
        const summary = preparation.getByRole('list', { name: 'Task preparation steps' });
        const detail = preparation.getByRole('region', { name: 'Agent provisioning progress' });
        await expect(summary.getByText('Cloud computer ready')).toBeVisible();
        await expect(detail.getByRole('status')).toHaveText('Starting the Agent.');
        const rows = detail.getByRole('list', { name: 'Agent setup steps' });
        for (const [label, seconds] of [
          ['Sandbox', sandbox],
          ['Workspace', workspace],
          ['Service access', service],
        ] as const) {
          const row = rows
            .getByRole('listitem')
            .filter({ has: page.getByText(label, { exact: true }) });
          await expect(row.getByText('Ready', { exact: true })).toBeVisible();
          await expect(row.getByText(`${seconds}s elapsed`, { exact: true })).toBeVisible();
        }
        const elapsed = detail.getByText(/^Setup elapsed:/);
        const elapsedSeconds = async () =>
          Number((await elapsed.textContent())?.match(/(\d+)s$/)?.[1]);
        await expect.poll(elapsedSeconds).toBeGreaterThanOrEqual(longest);
        const time = summary.locator(`time[datetime="${acceptedAt}"]`);
        await time.focus();
        const before = await elapsedSeconds();
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await page.screenshot({ path: info.outputPath('timeline-running.png'), fullPage: true });
        await page.evaluate(() => {
          Object.defineProperty(document, 'hidden', { configurable: true, value: true });
          document.dispatchEvent(new Event('visibilitychange'));
        });
        await page.clock.setSystemTime(at(-3600));
        await page.clock.runFor(4_000);
        await page.evaluate(() => {
          Object.defineProperty(document, 'hidden', { configurable: true, value: false });
          document.dispatchEvent(new Event('visibilitychange'));
          window.dispatchEvent(new Event('focus'));
        });
        await expect.poll(elapsedSeconds).toBeGreaterThanOrEqual(before + 3);
        await expect(time).toBeFocused();

        const startup = rows.getByRole('listitem').filter({ hasText: 'Agent startup' });
        const startupSeconds = async () =>
          Number(
            (await startup.getByText(/s elapsed$/).textContent())?.match(/(\d+)s elapsed$/)?.[1],
          );
        const beforeLateProgress = await elapsedSeconds();
        const beforeLateStartup = await startupSeconds();
        const late = at(longest + 1);
        local.report('agent_startup', 'running', late);
        await expect(summary.locator(`time[datetime="${late}"]`)).toBeVisible();
        expect(await elapsedSeconds()).toBeGreaterThanOrEqual(beforeLateProgress);
        expect(await startupSeconds()).toBeGreaterThanOrEqual(beforeLateStartup);
        await page.clock.runFor(7_000);
        await expect.poll(elapsedSeconds).toBeGreaterThan(12);
        await expect(time).toBeFocused();
        await page.screenshot({ path: info.outputPath('timeline-delayed.png'), fullPage: true });

        if (desktop) {
          local.report('desktop_preparation', 'ready', at(11));
          local.report('agent_startup', 'ready', at(12));
          local.complete(false);
          await expect(
            preparation.getByRole('heading', { name: 'Cloud computer ready' }),
          ).toBeVisible();
        } else {
          local.report('agent_startup', 'failed', at(12));
          local.fail();
          await expect(
            preparation.getByRole('heading', { name: 'Setup needs attention' }),
          ).toBeVisible();
        }
        await expect(elapsed).toHaveText('Setup elapsed: 12s');
        await page.clock.runFor(5_000);
        await expect(elapsed).toHaveText('Setup elapsed: 12s');
        await expect(time).toBeFocused();
        await page.screenshot({ path: info.outputPath('timeline-terminal.png'), fullPage: true });
        expect(local.creates).toHaveLength(1);
        expect(local.boundary.writes).toEqual([]);
      });
    }
  }
}
