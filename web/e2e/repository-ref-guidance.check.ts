import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { taskAdmission } from './resource-lifecycle.fixture';

const defaultBranch = 'Leave blank to use the repository’s default branch.';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL repository ref guidance stays visible and associated at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      await boundary.route(page, baseURL!);
      await taskAdmission(page);
      await page.goto('/agent-manager');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const open = page.getByRole('button', { name: 'Add git repo' });
      await expect(open).toBeEnabled();
      await open.press('Enter');

      const dialog = page.getByRole('dialog', { name: 'Add git repo' });
      const repository = dialog.getByRole('textbox', { name: 'GitHub repository' });
      const ref = dialog.getByRole('textbox', { name: 'Repository ref' });
      const save = dialog.getByRole('button', { name: 'Add repo', exact: true });
      const helper = dialog.getByText(defaultBranch, { exact: false });
      await expect(repository).toBeFocused();
      await repository.fill('owner/project');
      await page.keyboard.press('Tab');
      await expect(ref).toBeFocused();
      await expect(dialog.getByText('Optional', { exact: true })).toBeVisible();

      const states = [
        { label: 'blank', value: '', valid: true },
        { label: 'valid', value: 'feature/example', valid: true },
        { label: 'invalid', value: 'invalid ref', valid: false },
        { label: 'empty-path-component', value: 'dev//main', valid: false },
        { label: 'lock-suffix', value: 'feature/test.lock', valid: false },
      ];
      for (const { label, value, valid } of states) {
        await ref.fill(value);
        await expect(ref).toBeFocused();
        await expect(helper).toBeVisible();
        const guidance = await helper.innerText();
        if (valid) {
          await expect(ref).toHaveAccessibleDescription(guidance);
          await expect(save).toBeEnabled();
        } else {
          await expect(save, `Reject repository ref ${label}`).toBeDisabled();
          const error = dialog.getByRole('alert');
          await expect(error).toBeVisible();
          await expect(ref).toHaveAccessibleDescription(`${await error.innerText()} ${guidance}`);
          await ref.press('Enter');
          await expect(ref).toBeFocused();
        }
        await page.screenshot({
          path: info.outputPath(`ref-${label}.png`),
          animations: 'disabled',
        });
      }
      await ref.fill('');
      await expect(dialog.getByRole('alert')).toHaveCount(0);
      await ref.press('Escape');
      await expect(open).toBeFocused();
      expect(boundary.writes).toEqual([]);
    });
  }
}
