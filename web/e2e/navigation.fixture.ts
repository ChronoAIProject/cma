import type { Page } from '@playwright/test';

/** Opens a page in the running application where the test has no link to follow. */
export function openInApp(page: Page, path: string) {
  return page.evaluate((path) => {
    window.history.pushState(null, '', path);
    window.dispatchEvent(new PopStateEvent('popstate'));
  }, path);
}

/** Playwright's own reload hides the state of the entry from Firefox. */
export const reload = (page: Page) =>
  Promise.all([
    page.waitForEvent('load'),
    page.evaluate(() => setTimeout(() => location.reload())),
  ]);
