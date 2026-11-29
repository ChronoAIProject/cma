import { expect, test, type Page } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

const agentUrl = '/agents/agt_contract';
const checkStatus = (page: Page) => page.getByRole('button', { name: 'Check status', exact: true });
const stopButton = (page: Page) => page.getByRole('button', { name: 'Stop response', exact: true });
const waitingNotice = (page: Page) =>
  page.getByRole('status').filter({ hasText: 'Interruption is not confirmed yet.' });
const deliveredText = 'The Stop request was delivered; the reply has not ended yet.';

for (const viewportWidth of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Stop confirmation is single, read-only and reload-safe at ${viewportWidth}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      try {
        await page.setViewportSize({ width: viewportWidth, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((scheme) => localStorage.setItem('cma:appearance', scheme), theme);
        await page.clock.install();
        await fixture.route(page, baseURL!);
        await page.goto(agentUrl);
        await expect(stopButton(page)).toBeEnabled();
        await expect.poll(() => fixture.streams.size).toBe(1);
        const [tail] = fixture.streams;
        await stopButton(page).click();
        const pendingStop = page.getByRole('button', { name: 'Stopping response', exact: true });
        await expect(pendingStop).toBeDisabled();
        await expect(page.getByRole('status').filter({ hasText: /^Stopping…$/ })).toHaveCount(1);
        await expect(checkStatus(page)).toHaveCount(0);
        await page.getByRole('button', { name: 'View activity' }).click();
        await expect(page.getByText(deliveredText)).toBeVisible();

        await page.clock.fastForward(30_001);
        await expect(waitingNotice(page)).toHaveCount(1);
        await expect(checkStatus(page)).toBeInViewport();
        await expect(page.getByRole('status').filter({ hasText: /^Stopping…$/ })).toHaveCount(0);
        await expect(pendingStop).toHaveAccessibleDescription('Stopping…');
        expect(fixture.streams.has(tail!)).toBe(true);

        const snapshots = fixture.snapshots;
        await checkStatus(page).evaluate((button: HTMLButtonElement) => {
          button.click();
          button.click();
        });
        await expect.poll(() => fixture.snapshots).toBe(snapshots + 1);
        await expect(waitingNotice(page)).toHaveCount(1);
        expect(fixture.writes.map(({ body }) => body.command)).toEqual([{ type: 'cancel' }]);

        await page.reload();
        await expect(pendingStop).toBeDisabled();
        await expect(checkStatus(page)).toHaveCount(0);
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await expect(pendingStop).toHaveCount(0);
        await expect(waitingNotice(page)).toHaveCount(0);
        await expect(page.getByText(/^Response interrupted/)).toHaveCount(0);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

test('LOCAL a follow-up Stop recovers busy on its original request and both tabs replay its terminal', async ({
  page,
  context,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const second = await context.newPage();
  const later = { response_id: 'resp_followup', command_id: 'cmd_followup', turn_sequence: 3 };
  const status = {
    ...commandStatus(fixture.started, true),
    turn_sequence: 3,
    delivery: 'write_confirmed',
  };
  const posts: { path: string; key: string | undefined; body: string | null }[] = [];
  try {
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    fixture.append({ type: 'turn_started', turn_sequence: 3 }, later);
    await fixture.route(page, baseURL!);
    await fixture.route(second, baseURL!);
    await page.route('**/api/v2/commands/cmd_control', (route) => route.fulfill({ json: status }));
    await page.route('**/responses/resp_followup/controls', async (route) => {
      const request = route.request();
      if (request.method() === 'GET') {
        return route.fulfill({
          json: {
            object: 'cma.response.controls',
            response: {
              ...commandStatus(fixture.started),
              receipt: {
                ...commandStatus(fixture.started).receipt,
                command_id: later.command_id,
                response_id: later.response_id,
              },
              turn_sequence: 3,
            },
            target: { response_id: later.response_id, turn_sequence: 3 },
            agent_revision: 10,
            target_active: true,
            runtime_support: { cancel: true, steer: true, resolve_approval: true },
          },
        });
      }
      posts.push({
        path: new URL(request.url()).pathname,
        key: request.headers()['idempotency-key'],
        body: request.postData(),
      });
      if (posts.length === 1)
        return route.fulfill({
          status: 503,
          headers: { 'Retry-After': '1' },
          json: {
            error: {
              type: 'server_error',
              code: 'response_control_busy',
              message: 'Busy',
              param: null,
            },
          },
        });
      return route.fulfill({
        status: 202,
        json: {
          object: 'cma.response.control',
          control: status,
          target: { response_id: later.response_id, turn_sequence: 3 },
          expected_agent_revision: 10,
        },
      });
    });
    await page.clock.install();
    await second.goto(agentUrl);
    await expect(stopButton(second)).toBeEnabled();
    await page.bringToFront();
    await page.goto(agentUrl);
    await expect(stopButton(page)).toBeEnabled();
    await expect.poll(() => fixture.streams.size).toBe(2);
    await stopButton(page).click();
    await expect.poll(() => posts.length).toBe(2);
    expect(posts[0]!.path).toBe('/api/v2/agents/agt_contract/responses/resp_followup/controls');
    expect(posts[0]!.key).toBeTruthy();
    expect(posts[1]).toEqual(posts[0]);
    expect(JSON.parse(posts[0]!.body!)).toMatchObject({
      command: { type: 'cancel' },
      turn_sequence: 3,
    });
    await expect(
      page.getByRole('button', { name: 'Stopping response', exact: true }),
    ).toBeDisabled();
    await page.getByRole('button', { name: 'View activity' }).click();
    await expect(page.getByText(deliveredText)).toBeVisible();
    await page.clock.fastForward(30_001);
    await expect(waitingNotice(page)).toHaveCount(1);
    await expect(stopButton(second)).toBeEnabled();
    await expect(checkStatus(second)).toHaveCount(0);
    fixture.append({ type: 'turn_cancelled', turn_sequence: 3 });
    for (const tab of [page, second]) {
      await expect(
        tab.getByRole('status').filter({ hasText: /Response interrupted/ }),
      ).toBeVisible();
      await expect(waitingNotice(tab)).toHaveCount(0);
    }
    expect(posts).toHaveLength(2);
    expect(fixture.writes).toHaveLength(0);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  } finally {
    await second.close();
    await fixture.close(page);
  }
});
