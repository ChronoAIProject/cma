import { expect, test } from '@playwright/test';
import { setup } from '../channel-setup.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Channel protects a dirty draft at ${width}px in ${theme}`, async ({ page, baseURL }) => {
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const writes = await setup(page, baseURL!);
      const name = page.getByLabel('Channel name', { exact: true });
      await name.fill('Unsubmitted channel');
      const navigate = async () => {
        const navigation = page.getByRole('navigation', { name: 'Event Gateway navigation' });
        if (width === 390 && !(await navigation.isVisible())) {
          await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
        }
        await expect(navigation).toBeVisible();
        await navigation.getByRole('button', { name: 'Consumers', exact: true }).press('Enter');
      };
      await navigate();
      const confirmation = page.getByRole('dialog', { name: 'Leave without saving?' });
      await expect(confirmation).toBeVisible();
      await confirmation.getByRole('button', { name: 'Stay', exact: true }).press('Enter');
      await expect(confirmation).toBeHidden();
      await expect(name).toHaveValue('Unsubmitted channel');
      await navigate();
      await confirmation
        .getByRole('button', { name: 'Leave without saving', exact: true })
        .press('Enter');
      await expect(page.getByRole('heading', { name: 'An agent for every event' })).toBeVisible();
      expect(writes).toHaveLength(0);
    });
  }
}
