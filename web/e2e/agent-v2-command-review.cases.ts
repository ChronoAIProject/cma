import { test, expect } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const outcome of ['parked', 'healthy', 'denied', 'wrong response', 'wrong turn'] as const) {
  test(`LOCAL: fresh-tab command review with ${outcome} status evidence`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const input = 'The previously admitted message';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: input });
    const commandPath = '/api/v2/commands/cmd_1';
    const command = commandStatus(fixture.started);
    const reads: string[] = [];
    try {
      await fixture.route(page, baseURL!);
      await page.addInitScript(() =>
        Reflect.set(window, '__initialSessionEntries', sessionStorage.length),
      );
      await page.route('**' + commandPath, (route) => {
        reads.push(route.request().method());
        return outcome === 'denied'
          ? route.fulfill({
              status: 404,
              json: {
                error: {
                  type: 'invalid_request_error',
                  code: 'response_not_found',
                  message: 'Unavailable',
                  param: null,
                },
              },
            })
          : route.fulfill({
              json: {
                ...command,
                receipt: {
                  ...command.receipt,
                  response_id: outcome === 'wrong response' ? 'resp_other' : 'resp_1',
                },
                turn_sequence: outcome === 'wrong turn' ? 2 : 1,
                observed_cursor: null,
                delivery: 'dispatch_fenced',
                review_required: outcome !== 'healthy',
              },
            });
      });

      const checked = page.waitForResponse(
        (response) => new URL(response.url()).pathname === commandPath,
      );
      await page.goto('/agents/agt_contract');
      await (await checked).finished();
      expect(await page.evaluate(() => Reflect.get(window, '__initialSessionEntries'))).toBe(0);
      await expect(page.getByText(input, { exact: true })).toHaveCount(1);
      const review = page.getByText('Needs review', { exact: true });
      if (outcome === 'parked') await expect(review).toBeVisible();
      else await expect(review).toHaveCount(0);
      expect(reads).toEqual(['GET']);
      expect(fixture.reads.filter((path) => path.startsWith('/api/v2/responses/'))).toEqual([]);
      expect(fixture.writes).toEqual([]);
      expect(fixture.receiptReads).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
