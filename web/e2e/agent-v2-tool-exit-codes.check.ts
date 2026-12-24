import { test, expect } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL replays distinct terminal exit codes at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      const commands = [
        { id: 'first', title: 'First command', code: 7 },
        { id: 'second', title: 'Second command', code: 23 },
        { id: 'unknown', title: 'Third command', code: undefined },
      ];
      const output = 'identical command output';
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        fixture.append({ type: 'turn_started', turn_sequence: 1 });
        for (const { id, title, code } of commands) {
          fixture.append({
            type: 'tool_started',
            call_id: id,
            title,
            kind: 'execute',
            status: 'in_progress',
          });
          fixture.append({
            type: 'tool_updated',
            call_id: id,
            title: null,
            status: 'failed',
            output: { text: output, truncated: false },
          });
          if (code !== undefined)
            fixture.append({ type: 'tool_exit_code_reported', call_id: id, exit_code: code });
        }
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await fixture.route(page, baseURL!);
        await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) =>
          route.fulfill({ json: { path: '', entries: [] } }),
        );
        await page.goto('/agents/agt_contract');
        for (const visit of ['initial', 'reload']) {
          if (visit === 'reload') await page.reload();
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          await page.getByRole('button', { name: 'View activity' }).click();
          const dialog = page.getByRole('dialog', { name: 'Activity', exact: true });
          for (const [index, { title, code }] of commands.entries()) {
            const tool = dialog.getByRole('article', { name: `Command ${index + 1}`, exact: true });
            const details = tool.getByRole('button', { name: /Failed$/ });
            await expect(details).toBeVisible();
            await details.press('Enter');
            await expect(tool.getByText(title, { exact: true })).toBeVisible();
            await expect(tool.getByLabel('Recorded output')).toHaveText(output);
            if (code === undefined) await expect(tool.getByText(/Exit code/)).toHaveCount(0);
            else await expect(tool.getByText(`Exit code ${code}`, { exact: true })).toBeVisible();
            await details.press('Enter');
            await expect(tool.getByLabel('Recorded output')).toHaveCount(0);
            await expect(details).toBeFocused();
          }
          await page.keyboard.press('Escape');
          await page.getByRole('button', { name: 'Terminal output', exact: true }).click();
          const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
          await computer.getByRole('tab', { name: 'Operations', exact: true }).click();
          for (const { title, code } of commands) {
            const operation = computer.getByRole('article', {
              name: `Operation: ${title}`,
              exact: true,
            });
            await expect(operation.getByLabel('Operation name')).toHaveText(title);
            await expect(operation.getByLabel('Recorded output')).toHaveText(output);
            await expect(operation.getByText('Failed', { exact: true })).toBeVisible();
            if (code === undefined) await expect(operation.getByText(/Exit code/)).toHaveCount(0);
            else
              await expect(operation.getByText(`Exit code ${code}`, { exact: true })).toBeVisible();
          }
        }
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const width of [1440, 390]) {
  test(`LOCAL late tool results leave the adjacent plan in place at ${width}px`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const start = '2026-11-05T14:33:00.000Z';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: 'Check the examples.' });
    fixture.append(
      {
        type: 'tool_started',
        call_id: 'first',
        title: 'First example',
        kind: 'execute',
        status: 'completed',
      },
      null,
      start,
    );
    fixture.append({
      type: 'tool_started',
      call_id: 'second',
      title: 'Second example',
      kind: 'execute',
      status: 'failed',
    });
    fixture.append({
      type: 'plan_set',
      entries: [
        { title: 'Choose the examples', status: 'completed' },
        { title: 'Check the examples', status: 'in_progress' },
      ],
    });
    try {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      const plan = page.getByRole('region', { name: 'Plan', exact: true });
      const progress = plan.getByRole('progressbar', { name: 'Reported plan progress' });
      const disclosure = plan.getByRole('button', { name: 'Hide plan', exact: true });
      const summary = page.getByRole('button', { name: 'View activity' });
      await expect(summary).toHaveAttribute('aria-expanded', 'false');
      await expect(progress).toHaveAttribute('aria-valuenow', '1');
      await expect(disclosure).toHaveAttribute('aria-expanded', 'true');
      await expect(plan).toBeInViewport();
      const planTop = () => plan.evaluate((element) => element.getBoundingClientRect().top);
      const collapsedTop = await planTop();
      fixture.append(
        { type: 'tool_updated', call_id: 'first', title: null, status: 'completed' },
        null,
        '2026-11-05T14:33:01.200Z',
      );
      await expect.poll(planTop).toBe(collapsedTop);
      await summary.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Activity', exact: true });
      await expect(dialog.getByRole('button', { name: /^Command 1/ })).toContainText('1.2s');
      const row = dialog.getByRole('article', { name: 'Command 2', exact: true });
      const details = row.getByRole('button', { name: 'Command 2 Failed' });
      await details.focus();
      await page.keyboard.press('Shift+Tab');
      await page.keyboard.press('Tab');
      await expect(details).toBeFocused();
      await expect(details).not.toHaveCSS('box-shadow', 'none');
      expect((await details.boundingBox())!.height).toBe(48);
      const panel = await dialog.boundingBox();
      await details.press('Enter');
      const output = 'Checking the example\n'.repeat(100) + 'Check failed';
      fixture.append({
        type: 'tool_output_reported',
        call_id: 'second',
        output: { text: output, truncated: true },
      });
      fixture.append({ type: 'tool_exit_code_reported', call_id: 'second', exit_code: 7 });
      await expect(dialog.getByLabel('Recorded output')).toContainText('Check failed');
      await expect(dialog.getByText('Output truncated', { exact: true })).toBeVisible();
      await expect(dialog.getByText('Exit code 7', { exact: true })).toBeVisible();
      expect(await dialog.boundingBox()).toEqual(panel);
      await expect(details).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
      await expect(summary).toBeFocused();
      await expect(page.getByText('Check failed')).toHaveCount(0);
      await expect(disclosure).toHaveAttribute('aria-expanded', 'true');
      await expect(progress).toHaveAttribute('aria-valuenow', '1');
      await expect(
        plan.getByText('Current step 2: Check the examples', { exact: true }),
      ).toBeVisible();
      await expect.poll(planTop).toBe(collapsedTop);
      expect(fixture.writes).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
