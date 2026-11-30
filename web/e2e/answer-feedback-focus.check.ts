import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL reconciles helpful votes across sessions at ${width}px in ${theme}`, async ({
      browser,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const answer = 'The final answer is ready.';
      boundary.events = [
        { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
        { seq: 2, appended_at: localTime, kind: { type: 'agent_message', content: answer } },
        { seq: 3, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 1 } },
      ];
      let vote: 'up' | null = null;
      let holdSecondRead = false;
      let secondReads = 0;
      let releaseStaleRead: (() => void) | undefined;
      const writes: { session: string; vote: 'up' | null }[] = [];
      const contexts = await Promise.all(
        ['first', 'second'].map(() =>
          browser.newContext({
            baseURL,
            viewport: { width, height: 900 },
            serviceWorkers: 'block',
          }),
        ),
      );
      try {
        const [first, second] = await Promise.all(
          contexts.map(async (context, index) => {
            const session = index === 0 ? 'first' : 'second';
            const page = await context.newPage();
            await page.addInitScript(
              (value) => localStorage.setItem('cma:appearance', value),
              theme,
            );
            await boundary.route(page, baseURL!);
            await page.route('**/api/v1/agents/agt_contract/message-feedback?*', async (route) => {
              const items = vote === null ? [] : [{ message_id: 'event:2', vote }];
              if (session === 'second') {
                secondReads += 1;
                if (holdSecondRead) {
                  holdSecondRead = false;
                  await new Promise<void>((resolve) => {
                    releaseStaleRead = resolve;
                  });
                }
              }
              await route.fulfill({ json: { items, next: null } });
            });
            await page.route('**/api/v1/agents/agt_contract/messages/*/feedback', (route) => {
              const request = route.request();
              expect(request.method()).toBe('PUT');
              expect(decodeURIComponent(new URL(request.url()).pathname)).toMatch(
                /\/messages\/event:2\/feedback$/,
              );
              vote = (request.postDataJSON() as { vote: typeof vote }).vote;
              writes.push({ session, vote });
              return route.fulfill({ json: { message_id: 'event:2', vote } });
            });
            await page.goto('/agents/agt_contract');
            await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
            const helpful = page
              .getByRole('article')
              .filter({ hasText: answer })
              .getByRole('button', { name: 'Helpful', exact: true });
            await expect(helpful).toBeEnabled();
            await expect(helpful).toHaveAttribute('aria-pressed', 'false');
            return {
              helpful,
              // Drive the focus event explicitly since headless targets may all remain visible.
              focus: () => page.evaluate(() => window.dispatchEvent(new Event('focus'))),
              returnToForeground: () =>
                page.evaluate(() => {
                  window.dispatchEvent(new Event('blur'));
                  window.dispatchEvent(new Event('focus'));
                }),
            };
          }),
        );
        const initialReads = secondReads;
        holdSecondRead = true;
        await second!.focus();
        await expect.poll(() => releaseStaleRead !== undefined).toBe(true);
        await expect(second!.helpful).toBeDisabled();
        await first!.helpful.click();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'true');
        await second!.returnToForeground();
        expect(secondReads).toBe(initialReads + 1);
        releaseStaleRead!();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        expect(secondReads).toBe(initialReads + 2);
        await second!.helpful.click();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'false');
        await first!.focus();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'false');
        expect(writes).toEqual([
          { session: 'first', vote: 'up' },
          { session: 'second', vote: null },
        ]);
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      } finally {
        releaseStaleRead?.();
        await Promise.all(contexts.map((context) => context.close()));
      }
    });
  }
}
