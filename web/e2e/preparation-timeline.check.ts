import { createServer } from 'node:http';
import { setTimeout as delay } from 'node:timers/promises';
import { expect, test } from '@playwright/test';
import { acceptedAt, preparationFixture } from './preparation-simplification.fixture';

const at = (seconds: number) => new Date(Date.parse(acceptedAt) + seconds * 1000).toISOString();

function secondsOfElapsed(text: string | null) {
  const match = text?.match(/(?:(\d+)m )?(\d+)s$/);
  return match ? Number(match[1] ?? 0) * 60 + Number(match[2]) : NaN;
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600] as const) {
    test(`LOCAL setup elapsed survives status interruption and Agent retry at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.clock.install({ time: at(7) });
      const local = await preparationFixture(page, baseURL!, at(7), async () =>
        new Date(await page.evaluate(() => Date.now())).toUTCString(),
      );
      const agentPath = `/agents/${local.boundary.agent.id}`;
      let unavailable = false;
      await page.route(`**/api/v1${agentPath}`, (route) =>
        unavailable
          ? route.fulfill({ status: 404, json: { code: 'resource_not_found' } })
          : route.fallback(),
      );

      await page.goto('/agent-manager');
      await page.getByLabel('Your task', { exact: true }).fill('Synthetic setup recovery');
      await page.getByRole('button', { name: 'Start task', exact: true }).press('Enter');
      const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
      const setupDetails = preparation.getByText('Setup details', { exact: true });
      await setupDetails.click();
      const elapsed = preparation.getByText(/^Setup elapsed:/);
      await expect(elapsed).toBeVisible();
      local.bind();
      await expect(page).toHaveURL(agentPath);
      await expect(
        preparation.getByText('Synthetic setup recovery', { exact: true }),
      ).toBeVisible();
      await setupDetails.click();
      await page.clock.fastForward(209_000);
      await expect
        .poll(async () => secondsOfElapsed(await elapsed.textContent()))
        .toBeGreaterThanOrEqual(216);
      const before = secondsOfElapsed(await elapsed.textContent());

      const frozen = preparation.getByText(/^Setup elapsed at interruption:/);
      const lastProgress = preparation.getByText(/^Last progress/).locator('time');
      await expect(lastProgress).toHaveAttribute('datetime', at(7));
      const statusPath = '/api/agent-manager/v1/agent-lifecycle/preparation-operation';
      const statusURL = new URL(statusPath, baseURL).href;
      await using slowStatus = createServer((_request, response) => {
        response.writeHead(503, { 'Content-Type': 'application/json', 'Content-Length': '22' });
        response.write('{"code":');
      });
      await new Promise<void>((resolve) => slowStatus.listen(0, '127.0.0.1', resolve));
      const address = slowStatus.address();
      if (!address || typeof address === 'string') throw new Error('Missing local fixture port');
      let atInterruption: number;
      try {
        await page.route(statusURL, (route) =>
          route.continue({ url: `http://127.0.0.1:${address.port}${statusPath}` }),
        );
        await expect(
          preparation.getByRole('heading', { name: 'Setup updates interrupted' }),
        ).toBeVisible();
        await expect(frozen).toBeVisible();
        atInterruption = secondsOfElapsed(await frozen.textContent());
        expect(atInterruption).toBeGreaterThanOrEqual(before);
        await delay(1_100);
        expect(secondsOfElapsed(await frozen.textContent())).toBe(atInterruption);
        await expect(lastProgress).toHaveAttribute('datetime', at(7));
        await page.screenshot({ path: info.outputPath('timeline-interrupted.png') });
      } finally {
        await page.unroute(statusURL);
        slowStatus.closeAllConnections();
      }

      unavailable = true;
      await page.reload();
      await expect(page.getByRole('heading', { name: 'Agent unavailable' })).toBeVisible();
      await expect(preparation.getByText(/^Setup elapsed/)).toHaveCount(0);
      unavailable = false;
      await page.getByRole('button', { name: 'Try again', exact: true }).press('Enter');
      await expect(page).toHaveURL(agentPath);
      await setupDetails.click();
      await expect(preparation.locator(`time[datetime="${acceptedAt}"]`)).toBeVisible();
      await expect
        .poll(async () => secondsOfElapsed(await elapsed.textContent()))
        .toBeGreaterThanOrEqual(atInterruption);
      const restored = secondsOfElapsed(await elapsed.textContent());
      await page.clock.runFor(2_000);
      await expect
        .poll(async () => secondsOfElapsed(await elapsed.textContent()))
        .toBeGreaterThan(restored);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      expect(local.creates).toHaveLength(1);
      expect(local.boundary.writes).toEqual([]);
    });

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
        const disclosure = preparation.locator('details').filter({
          has: page.getByText('Setup details', { exact: true }),
        });
        await disclosure.locator('summary').click();
        const detail = preparation.getByRole('region', { name: 'Agent provisioning progress' });
        await expect(disclosure.getByText('Cloud computer ready', { exact: true })).toBeVisible();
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
        const time = disclosure.locator(`time[datetime="${acceptedAt}"]`);
        await time.focus();
        const before = await elapsedSeconds();
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await page.screenshot({ path: info.outputPath('timeline-running.png'), fullPage: true });
        await page.evaluate(() => {
          Object.defineProperty(document, 'hidden', { configurable: true, value: true });
          document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
        });
        await page.clock.setSystemTime(at(-3600));
        await page.clock.runFor(4_000);
        await page.evaluate(() => {
          Object.defineProperty(document, 'hidden', { configurable: true, value: false });
          document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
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
        await expect(disclosure.locator(`time[datetime="${late}"]`)).toBeVisible();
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
