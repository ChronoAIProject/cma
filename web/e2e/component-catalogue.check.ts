import { expect, test } from '@playwright/test';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`catalogue at ${String(width)}px in ${theme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/_dev/components?theme=${theme}`);
      await expect(
        page.getByRole('heading', { name: 'Component catalogue', exact: true }),
      ).toBeVisible();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.evaluate(() => document.fonts.ready.then(() => undefined));

      const samples = page.locator('#Button');
      const button = samples.getByRole('button', { name: 'Primary', exact: true });
      await page.locator('a[href="#Button"]').press('Enter');
      await page.keyboard.press('Tab');
      await expect(button).toBeFocused();
      await expect(button).toHaveCSS('outline-style', 'none');
      await expect(button).not.toHaveCSS('box-shadow', 'none');
      await expect(samples.getByRole('button', { name: 'Disabled' })).toBeDisabled();
      await test.info().attach('buttons-focused', {
        body: await samples.screenshot({ animations: 'disabled' }),
        contentType: 'image/png',
      });

      const modal = page.getByRole('button', { name: 'Open dialog', exact: true });
      await modal.press('Enter');
      await expect(page.getByRole('dialog', { name: 'Example dialog' })).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(modal).toBeFocused();

      const action = page.locator('#ActionButton');
      await action.getByRole('button', { name: 'Start save' }).press('Enter');
      await expect(action.getByRole('button', { name: 'Saving…' })).toHaveAttribute(
        'aria-busy',
        'true',
      );
      await action.getByRole('button', { name: 'Reject' }).press('Enter');
      await expect(action.getByRole('alert')).toHaveText('Could not save sample');

      const menu = page.getByRole('button', { name: 'Open menu', exact: true });
      await menu.evaluate((button) =>
        button.scrollIntoView({ block: 'center', behavior: 'instant' }),
      );
      await menu.focus();
      await expect(menu).toBeFocused();
      await page.keyboard.press('Enter');
      const choices = page.getByRole('menu', { name: 'Example menu', exact: true });
      await expect(choices).toBeVisible();
      await expect(choices.getByRole('menuitemradio', { name: /Publish/ })).toHaveAttribute(
        'aria-disabled',
        'true',
      );
      await page.keyboard.press('Escape');
      await expect(menu).toBeFocused();

      const search = page.locator('#ShareRecipientSearch');
      const query = search.getByRole('textbox').and(search.locator('input:enabled'));
      await query.fill('pending');
      await expect(search.getByText('Finding people…')).toBeVisible();
      await query.fill('failed');
      await expect(search.getByRole('alert')).toBeVisible();
      await query.fill('sample');
      await expect(search.getByText('Sample Reviewer')).toBeVisible();
      expect(await page.locator('main').evaluate((main) => main.scrollWidth)).toBeLessThanOrEqual(
        width,
      );
    });
  }
}
