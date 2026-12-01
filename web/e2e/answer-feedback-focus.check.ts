import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL durable conversation updates reconcile Helpful at ${width}px in ${theme}`, async ({
      browser,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const answer = 'This answer is ready for feedback.';
      fixture.append({ type: 'turn_started', turn_sequence: 1 });
      fixture.append({ type: 'message', role: 'assistant', content: answer });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });

      let vote: 'up' | null = null;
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
      const pages = await Promise.all(contexts.map((context) => context.newPage()));
      try {
        const [first, second] = await Promise.all(
          pages.map(async (page, index) => {
            const session = index === 0 ? 'first' : 'second';
            let reads = 0;
            await page.addInitScript(
              (value) => localStorage.setItem('cma:appearance', value),
              theme,
            );
            await fixture.route(page, baseURL!);
            await page.route('**/api/v1/agents/agt_contract/message-feedback?*', (route) => {
              reads += 1;
              return route.fulfill({
                json: { items: vote === null ? [] : [{ message_id: 'event:2', vote }], next: null },
              });
            });
            await page.route('**/api/v1/agents/agt_contract/messages/*/feedback', (route) => {
              expect(route.request().method()).toBe('PUT');
              expect(decodeURIComponent(new URL(route.request().url()).pathname)).toMatch(
                /\/messages\/event:2\/feedback$/,
              );
              vote = (route.request().postDataJSON() as { vote: typeof vote }).vote;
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
            return { page, helpful, reads: () => reads };
          }),
        );
        await expect.poll(() => fixture.streams.size).toBe(2);
        await first!.helpful.click();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'true');
        const secondReads = second!.reads();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'false');

        fixture.append({ type: 'conversation_available' });
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        await expect(second!.helpful).toBeEnabled();
        expect(second!.reads()).toBe(secondReads + 1);
        await second!.page.screenshot({ path: info.outputPath('remote-helpful.png') });
        await second!.helpful.click();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'false');
        const firstReads = first!.reads();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'true');

        fixture.append({ type: 'conversation_available' });
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'false');
        await expect(first!.helpful).toBeEnabled();
        expect(first!.reads()).toBe(firstReads + 1);
        expect(writes).toEqual([
          { session: 'first', vote: 'up' },
          { session: 'second', vote: null },
        ]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await Promise.all(contexts.map((context) => context.close()));
        await fixture.close(pages[0]!);
      }
    });

    test(`LOCAL reconciles helpful votes across sessions at ${width}px in ${theme}`, async ({
      browser,
      baseURL,
    }, info) => {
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
      let releaseFreshRead: (() => void) | undefined;
      let holdFreshRead = false;
      let failSecondRead = false;
      let releaseWrite: (() => void) | undefined;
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
                } else if (holdFreshRead) {
                  holdFreshRead = false;
                  await new Promise<void>((resolve) => {
                    releaseFreshRead = resolve;
                  });
                } else if (failSecondRead) {
                  failSecondRead = false;
                  return route.fulfill({ status: 503 });
                }
              }
              await route.fulfill({ json: { items, next: null } });
            });
            await page.route('**/api/v1/agents/agt_contract/messages/*/feedback', async (route) => {
              const request = route.request();
              expect(request.method()).toBe('PUT');
              expect(decodeURIComponent(new URL(request.url()).pathname)).toMatch(
                /\/messages\/event:2\/feedback$/,
              );
              const requested = (request.postDataJSON() as { vote: typeof vote }).vote;
              writes.push({ session, vote: requested });
              await new Promise<void>((resolve) => {
                releaseWrite = resolve;
              });
              vote = requested;
              return route.fulfill({ json: { message_id: 'event:2', vote: requested } });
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
              page,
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
        await expect.poll(() => writes.length).toBe(1);
        await expect(first!.helpful).toBeDisabled();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'false');
        expect(vote).toBeNull();
        releaseWrite!();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'true');
        await second!.returnToForeground();
        expect(secondReads).toBe(initialReads + 1);
        holdFreshRead = true;
        releaseStaleRead!();
        await expect.poll(() => releaseFreshRead !== undefined).toBe(true);
        await expect(second!.helpful).toBeDisabled();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'false');
        releaseFreshRead!();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        expect(secondReads).toBe(initialReads + 2);

        failSecondRead = true;
        await second!.returnToForeground();
        const retry = second!.page.getByRole('button', { name: 'Retry feedback' });
        await expect(retry).toBeVisible();
        await expect(second!.helpful).toBeDisabled();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        await retry.click();
        await expect(second!.helpful).toBeEnabled();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        await second!.page.screenshot({ path: info.outputPath('saved-helpful.png') });

        await second!.helpful.click();
        await expect.poll(() => writes.length).toBe(2);
        await expect(second!.helpful).toBeDisabled();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'true');
        expect(vote).toBe('up');
        releaseWrite!();
        await expect(second!.helpful).toHaveAttribute('aria-pressed', 'false');
        await first!.returnToForeground();
        await expect(first!.helpful).toHaveAttribute('aria-pressed', 'false');
        await first!.page.screenshot({ path: info.outputPath('cleared-helpful.png') });
        expect(writes).toEqual([
          { session: 'first', vote: 'up' },
          { session: 'second', vote: null },
        ]);
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      } finally {
        releaseStaleRead?.();
        releaseFreshRead?.();
        releaseWrite?.();
        await Promise.all(contexts.map((context) => context.close()));
      }
    });
  }
}
