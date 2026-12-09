import { expect, test } from '@playwright/test';
import { publisherFixture } from './public-journeys.fixture';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL Your Triggers picker keeps its mobile typography in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    await publisherFixture(page, baseURL!, 'owner');
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: theme });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    await page.goto('/triggers/manage');

    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    const picker = page
      .getByRole('navigation', { name: 'Your Triggers' })
      .getByRole('button', { name: 'Your Triggers', exact: true });
    await expect(picker).toHaveCSS('font-weight', '500');
  });
}
