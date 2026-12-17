import { expect, test, type Locator } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { noEffects } from './resource-lifecycle.fixture';

async function expectOneCoreLimit(machine: Locator) {
  const resources = machine.getByRole('region', { name: 'Resources & runtime', exact: true });
  // CPU uses the delta between two readings. Advance only after the first
  // reading has reached the page, so the real polling path gets exercised.
  await expect(resources.getByText('measuring', { exact: true })).toBeVisible();
  await machine.page().clock.runFor(5000);
  await expect(resources.getByText('0.01 cores / 1 core', { exact: true })).toBeVisible();
  await expect(resources.getByRole('progressbar', { name: 'CPU', exact: true })).toHaveAttribute(
    'aria-valuetext',
    '0.01 cores of 1 core',
  );
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL one-core CPU limit on Machine reached from the Environment and the Agent at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      let samples = 0;
      await page.route(`**/api/v1/agents/${boundary.agent.id}/resources`, (route) => {
        const sample = ++samples;
        return route.fulfill({
          json: {
            agent_id: boundary.agent.id,
            sandbox_id: boundary.sandbox.id,
            uptime_ms: sample * 5000,
            cpu_usage_usec: sample * 50000,
            cpu_millis_limit: 1000,
            memory_bytes_used: 1048576,
            memory_bytes_limit: 8388608,
            memory_bytes_peak: null,
            stall_permille: null,
            ceiling_hits: null,
            allocation_failures: null,
            kills: null,
            received_bytes: 100,
            sent_bytes: 50,
          },
        });
      });

      await page.clock.install();
      await page.goto(`/sandboxes/${boundary.sandbox.id}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.getByRole('tab', { name: 'Machine', exact: true }).click();
      const machine = page.getByRole('tabpanel', { name: 'Machine', exact: true });
      await expectOneCoreLimit(machine);
      expect(samples).toBe(2);

      await page.goto(`/agents/${boundary.agent.id}`);
      await page.getByRole('link', { name: /^Sandbox ·/ }).press('Enter');
      await page.getByRole('tab', { name: 'Machine', exact: true }).click();
      await expectOneCoreLimit(machine);
      expect(samples).toBe(4);
      noEffects(boundary);
    });
  }
}
