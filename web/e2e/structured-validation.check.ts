import { expect, test } from '@playwright/test';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`structured Trigger and Channel validation at ${width}px ${theme}`, async ({ page }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto('/e2e/structured-validation.fixture.html');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const trigger = page.getByRole('form', { name: 'Trigger' });
      const title = trigger.getByRole('textbox', { name: 'presentation.title' });
      const later = trigger.getByRole('textbox', { name: 'first_message' });
      const second = trigger.getByRole('textbox', { name: 'quick_messages.1.text' });
      const result = trigger.getByLabel('Result');
      await title.press('Enter');
      await expect(result).toHaveText('Submitted');
      await title.fill('');
      await trigger.getByRole('button', { name: 'Invalidate second row' }).click();
      await trigger.getByRole('button', { name: 'Invalidate later field' }).click();
      await trigger.getByRole('button', { name: 'Validate later field', exact: true }).click();
      await expect(result).toHaveText('false');
      await trigger.getByRole('button', { name: 'Validate step' }).click();
      await expect(result).toHaveText('Step invalid');
      await expect(title).toHaveAttribute('aria-invalid', 'true');
      await expect(second).toHaveAttribute('aria-invalid', 'true');
      await expect(later).toHaveAttribute('aria-invalid', 'true');
      await title.fill('Example Trigger');
      await later.fill('Hello');
      await second.fill('Second message');
      await trigger.getByRole('button', { name: 'Invalidate other step' }).click();
      await trigger.getByRole('button', { name: 'Validate step' }).click();
      await expect(result).toHaveText('Step valid');
      await title.press('Enter');
      await expect(result).toHaveText('Invalid');

      const channel = page.getByRole('form', { name: 'Channel' });
      const model = channel.getByRole('textbox', { name: 'profile.model.model' });
      const source = channel.getByRole('textbox', { name: 'sources.1.bot_id' });
      const first = channel.getByRole('textbox', { name: 'sources.0.bot_id' });
      await model.press('Enter');
      await expect(channel.getByLabel('Result')).toHaveText('Submitted');
      await channel.getByRole('button', { name: 'Invalidate second row' }).click();
      await source.press('Enter');
      await expect(channel.getByLabel('Result')).toHaveText('Invalid');
      await expect(source).toBeFocused();
      await expect(source).toHaveAttribute('aria-invalid', 'true');
      await expect(source).toHaveAccessibleDescription(/Check this value.*positive numeric bot ID/);
      await source.fill('103');
      await source.press('Enter');
      await expect(channel.getByLabel('Result')).toHaveText('Submitted');
      await expect(first).not.toHaveAttribute('aria-invalid', 'true');
      await channel.getByRole('button', { name: 'Apply server error' }).click();
      await expect(source).toHaveAccessibleDescription('Choose another value.');
    });
  }
}
