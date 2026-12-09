import type { Page } from '@playwright/test';

export const limitFocusLayouts = [
  { width: 390, theme: 'light' },
  { width: 390, theme: 'dark' },
  { width: 1600, theme: 'light' },
  { width: 1600, theme: 'dark' },
] as const;

export async function limitFocusLayout(
  page: Page,
  { width, theme }: (typeof limitFocusLayouts)[number],
) {
  await page.setViewportSize({ width, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}
