import { test, expect } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

test('LOCAL: a server without the review route opens the conversation without a question', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const input = 'The previously admitted message';
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'user', content: input });
  try {
    await fixture.route(page, baseURL!);
    const asked = page.waitForResponse('**/api/v2/agents/agt_contract/command-reviews');
    await page.goto('/agents/agt_contract');
    expect((await asked).status()).toBe(404);
    await expect(page.getByText(input, { exact: true })).toHaveCount(1);
    await expect(page.getByRole('region', { name: 'Message status', exact: true })).toHaveCount(0);
    expect(fixture.reads.filter((path) => /^\/api\/v2\/(commands|responses)\//.test(path))).toEqual(
      [],
    );
    expect(fixture.writes).toEqual([]);
    expect(fixture.receiptReads).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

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
      // In the conversation, where the account stands at it. The notice "Needs review" names it too.
      const message = page.getByRole('article', { name: fixture.owner, exact: true });
      await expect(message.getByText('Sent from another tab', { exact: true })).toBeVisible();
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
