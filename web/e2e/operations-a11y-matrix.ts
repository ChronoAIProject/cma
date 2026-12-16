import { expect, test, type Page, type TestInfo } from '@playwright/test';

type Scenario = (
  fixtures: { page: Page; baseURL: string | undefined },
  info: TestInfo,
) => Promise<void>;

export function operationsAccessibilityTest(
  title: string,
  scenario: Scenario,
  motions: readonly ('reduce' | 'no-preference')[] = ['reduce'],
) {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      for (const motion of motions) {
        const motionLabel = motions.length > 1 ? `, ${motion}` : '';
        test(`${title} (${width}px, ${theme}${motionLabel})`, async ({ page, baseURL }, info) => {
          await page.setViewportSize({ width, height: 900 });
          await page.emulateMedia({ colorScheme: theme, reducedMotion: motion });
          await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
          await scenario({ page, baseURL }, info);
          await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
            theme === 'dark' ? 1 : 0,
          );
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          expect(
            await page.evaluate(() => document.documentElement.scrollWidth),
          ).toBeLessThanOrEqual(width + 1);
        });
      }
    }
  }
}

export async function openSettingsSection(page: Page, name: string) {
  const navigation = page.getByRole('navigation', { name: 'Platform settings sections' });
  if (await navigation.isVisible()) {
    await navigation.getByRole('link', { name, exact: true }).press('Enter');
    return;
  }
  const picker = page.getByRole('button', { name: /Find a setting or section/ });
  await picker.press('Enter');
  const search = page.getByRole('textbox', { name: /Search find a setting or section/i });
  await expect(search).toBeFocused();
  await search.fill(name);
  await expect(page.getByRole('option')).toHaveAccessibleName(name);
  await search.press('ArrowDown');
  await search.press('Enter');
  await expect(picker).toBeFocused();
  await expect(picker).toContainText(name);
}
