import { expect, type Locator, type Page } from '@playwright/test';

export async function expectFocusAndNextTab(page: Page, focus: Locator, next: Locator) {
  await expect(focus).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(next).toBeFocused();
}
