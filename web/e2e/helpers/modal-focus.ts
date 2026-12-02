import { expect, type Locator, type Page } from '@playwright/test';

export async function focusAndTab(page: Page, current: Locator, next: Locator, backwards = false) {
  await expect(current).toBeFocused();
  await page.keyboard.press(backwards ? 'Shift+Tab' : 'Tab');
  await expect(next).toBeFocused();
}
