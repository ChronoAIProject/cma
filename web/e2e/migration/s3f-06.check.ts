import { expect, test } from '@playwright/test';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Event Worker Profile validation and submit at ${width}px in ${theme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme });
      await page.goto('/e2e/event-worker-form.fixture.html');

      const name = page.getByRole('textbox', { name: 'Name' });
      await name.press('Enter');
      await expect(name).toBeFocused();
      await expect(name).toHaveAccessibleDescription(/up to 80 bytes/);
      await name.fill('Example worker');
      await page.getByRole('button', { name: 'Back to profiles' }).press('Enter');
      const confirmation = page.getByRole('dialog', { name: 'Leave without saving?' });
      await expect(confirmation).toBeVisible();
      await confirmation.getByRole('button', { name: 'Stay' }).click();
      await expect(name).toHaveValue('Example worker');
      await name.press('Enter');
      const sandbox = page.getByRole('region', { name: 'Sandbox environment' });
      await expect(sandbox).toBeFocused();
      await expect(sandbox).toHaveAccessibleDescription('Select a published profile revision.');
      for (const title of ['Sandbox environment', 'Workspace', 'Agent configuration']) {
        await page
          .getByRole('region', { name: title })
          .getByRole('button', { name: /^Select / })
          .press('Enter');
      }
      await name.press('Enter');
      await expect(page.getByText('Worker profile saved', { exact: true })).toBeVisible();
    });
  }
}
