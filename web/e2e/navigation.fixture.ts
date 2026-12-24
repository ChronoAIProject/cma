import type { Page } from '@playwright/test';

/** Opens a page in the running application where the test has no link to follow. */
export function openInApp(page: Page, path: string) {
  return page.evaluate((path) => {
    const { cmaNavigation: entry } = window.history.state;
    const next = { cmaNavigation: { session: entry.session, index: entry.index + 1 } };
    window.history.pushState(next, '', path);
    window.dispatchEvent(new PopStateEvent('popstate', { state: next }));
  }, path);
}
