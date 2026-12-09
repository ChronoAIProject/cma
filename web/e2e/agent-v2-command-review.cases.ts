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
      if (outcome === 'parked') {
        const status = page.getByRole('region', { name: 'Message status', exact: true });
        await expect(status.getByText('Needs review', { exact: true })).toBeVisible();
      } else {
        await expect(review).toHaveCount(0);
      }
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

for (const permitted of [true, false]) {
  test(`LOCAL: ledger-only command review is ${permitted ? 'visible to its owner' : 'hidden on denial'}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const input = 'A replacement turn with a reused sequence';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: input });
    const endpoint = '/api/v2/agents/agt_contract/command-reviews';
    const calls: (string | null)[] = [];
    const older = '9007199254740992';
    const newer = '9007199254740993';
    try {
      await fixture.route(page, baseURL!);
      await page.route(`**${endpoint}*`, (route) => {
        const after = new URL(route.request().url()).searchParams.get('after');
        calls.push(after);
        expect(route.request().method()).toBe('GET');
        if (!permitted)
          return route.fulfill({
            status: 404,
            json: {
              error: {
                type: 'invalid_request_error',
                code: 'response_not_found',
                message: 'Unavailable',
                param: null,
              },
            },
          });
        return route.fulfill({
          json: {
            object: 'cma.agent.command_reviews',
            agent_id: 'agt_contract',
            data:
              after === newer
                ? [
                    {
                      command_id: 'cmd_parked',
                      response_id: 'resp_parked',
                      status: 'in_progress',
                      delivery: 'dispatch_fenced',
                      review_required: true,
                    },
                  ]
                : [],
            next_after: after === null ? older : after === older ? newer : null,
          },
        });
      });
      const observed = page.waitForResponse(
        (response) => new URL(response.url()).pathname === endpoint,
      );
      await page.goto('/agents/agt_contract');
      await (await observed).finished();
      await expect(page.getByText(input, { exact: true })).toHaveCount(1);
      if (permitted) {
        const review = page.getByRole('article', { name: 'Previously submitted message' });
        await expect(review.getByText('Needs review')).toBeVisible();
        expect(calls).toEqual([null, older, newer]);
      } else {
        await expect(page.getByText('Needs review', { exact: true })).toHaveCount(0);
        expect(calls).toEqual([null]);
      }
      expect(
        fixture.reads.filter((path) => /^\/api\/v2\/(commands|responses)\//.test(path)),
      ).toEqual([]);
      expect(fixture.writes).toEqual([]);
      expect(fixture.receiptReads).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const permitted of [true, false]) {
  test(`LOCAL: a binding arriving after an empty review page ${permitted ? 'reveals a park' : 'respects denial'}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const endpoint = '/api/v2/agents/agt_contract/command-reviews';
    let requests = 0;
    const item = {
      command_id: binding.command_id,
      response_id: binding.response_id,
      status: 'in_progress',
      delivery: 'dispatch_fenced',
      review_required: true,
    };
    try {
      await fixture.route(page, baseURL!);
      await page.route(`**${endpoint}`, (route) => {
        requests += 1;
        expect(route.request().method()).toBe('GET');
        if (requests > 1 && !permitted)
          return route.fulfill({
            status: 404,
            json: {
              error: {
                type: 'invalid_request_error',
                code: 'response_not_found',
                message: 'Unavailable',
                param: null,
              },
            },
          });
        return route.fulfill({
          json: {
            object: 'cma.agent.command_reviews',
            agent_id: 'agt_contract',
            data: requests === 1 ? [] : [item],
            next_after: null,
          },
        });
      });
      const reviewsResponse = (response: { url(): string }) =>
        new URL(response.url()).pathname === endpoint;
      const opened = page.waitForResponse(reviewsResponse);
      await page.goto('/agents/agt_contract');
      await (await opened).finished();
      await expect.poll(() => fixture.streams.size).toBe(1);
      const label = page.getByText('Needs review', { exact: true });
      await expect(label).toHaveCount(0);
      expect(requests).toBe(1);

      const refreshed = page.waitForResponse(reviewsResponse);
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: 'Sent from another tab' });
      await (await refreshed).finished();
      await expect(page.getByText('Sent from another tab', { exact: true })).toBeVisible();
      if (permitted) {
        const status = page.getByRole('region', { name: 'Message status', exact: true });
        await expect(status.getByText('Needs review', { exact: true })).toBeVisible();
      } else {
        await expect(label).toHaveCount(0);
      }
      expect(requests).toBe(2);
      expect(
        fixture.reads.filter((path) => /^\/api\/v2\/(commands|responses)\//.test(path)),
      ).toEqual([]);
      expect(fixture.writes).toEqual([]);
      expect(fixture.receiptReads).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
