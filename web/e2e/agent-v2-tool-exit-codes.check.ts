import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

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
          await page.getByRole('button', { name: /Ran 3 commands/ }).click();
          for (const { title, code } of commands) {
            const tool = page.getByRole('article', { name: `Tool call: ${title}`, exact: true });
            await expect(tool.getByRole('img', { name: 'Failed', exact: true })).toBeVisible();
            const details = tool.getByRole('button', { name: new RegExp(title) });
            await details.click();
            const dialog = page.getByRole('dialog', { name: title, exact: true });
            await expect(dialog.getByLabel('Recorded output')).toHaveText(output);
            if (code === undefined) await expect(dialog.getByText(/Exit code/)).toHaveCount(0);
            else await expect(dialog.getByText(`Exit code ${code}`, { exact: true })).toBeVisible();
            await page.keyboard.press('Escape');
            await expect(dialog).toHaveCount(0);
            await expect(details).toBeFocused();
          }
          await page.getByRole('button', { name: 'Show Agent computer', exact: true }).click();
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
