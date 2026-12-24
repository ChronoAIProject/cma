import { expect, test, type Page } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

const agentUrl = '/agents/agt_contract';
const checkStatus = (page: Page) => page.getByRole('button', { name: 'Check status', exact: true });
const stopButton = (page: Page) => page.getByRole('button', { name: 'Stop response', exact: true });
const retryStop = (page: Page) =>
  page.getByRole('button', { name: 'Try stopping again', exact: true });
const waitingNotice = (page: Page) =>
  page.getByRole('status').filter({ hasText: 'Interruption is not confirmed yet.' });
const deliveredText = 'The Stop request was delivered; the reply has not ended yet.';

const later = { response_id: 'resp_followup', command_id: 'cmd_followup', turn_sequence: 3 };

function appendFollowup(fixture: LocalAgentV2) {
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  fixture.append({ type: 'turn_started', turn_sequence: 3 }, later);
}

async function routeFollowupStop(
  page: Page,
  fixture: LocalAgentV2,
  /** A number is the time in seconds that the server names. */
  busyAttempt: (attempt: number) => boolean | number | Promise<boolean>,
  controls: object = {},
) {
  const status = {
    ...commandStatus(fixture.started, true),
    turn_sequence: 3,
    delivery: 'write_confirmed',
  };
  const posts: { path: string; key: string | undefined; body: string | null }[] = [];
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        capabilities: ['view_details', 'view_history', 'operate_agent'],
        policy_revision: 1,
        revalidate_at: null,
      },
    }),
  );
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
          ...controls,
        },
      });
    }
    posts.push({
      path: new URL(request.url()).pathname,
      key: request.headers()['idempotency-key'],
      body: request.postData(),
    });
    const busy = await busyAttempt(posts.length);
    if (busy)
      return route.fulfill({
        status: 503,
        headers: { 'Retry-After': String(Number(busy)) },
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
  return posts;
}

for (const viewportWidth of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL follow-up Stop reports retry and recovery at ${viewportWidth}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      appendFollowup(fixture);
      try {
        await page.setViewportSize({ width: viewportWidth, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((scheme) => localStorage.setItem('cma:appearance', scheme), theme);
        const now = Date.now();
        await page.clock.install({ time: now - 60_000 });
        await fixture.route(page, baseURL!);
        const posts = await routeFollowupStop(page, fixture, (attempt) => attempt <= 2);
        await page.goto(agentUrl);
        await expect(stopButton(page)).toBeEnabled();
        // Pause only after the lazy Agent route has finished mounting.
        await page.clock.pauseAt(now);
        await stopButton(page).click();
        await expect.poll(() => posts.length).toBe(1);
        const statuses = page.getByRole('status');
        const ended = statuses.filter({ hasText: /^The reply is still running\.$/ });
        const recover = retryStop(page);
        await expect(recover).toHaveCount(0);
        await page.clock.runFor(999);
        expect(posts).toHaveLength(1);
        await page.clock.runFor(2);
        await expect.poll(() => posts.length).toBe(2);
        expect(posts[0]!.path).toContain('/responses/resp_followup/controls');
        expect(posts[0]!.key).toBeTruthy();
        expect(JSON.parse(posts[0]!.body!)).toMatchObject({
          turn_sequence: 3,
          command: { type: 'cancel' },
        });
        expect(posts[1]).toEqual(posts[0]);
        await expect(ended).toHaveCount(1);
        await expect(page.getByText(/CMA had a problem/)).toHaveCount(0);
        await expect(recover).toBeInViewport();
        await expect(checkStatus(page)).toHaveCount(0);
        await page.screenshot({ path: info.outputPath('recovery.png') });
        await page.clock.fastForward(1_001);
        expect(posts).toHaveLength(2);
        await recover.click();
        await expect.poll(() => posts.length).toBe(3);
        expect(posts[2]).toEqual(posts[0]);
        await expect(ended).toHaveCount(0);
        await expect(statuses.filter({ hasText: /^Stopping…$/ })).toHaveCount(1);
        fixture.append({ type: 'turn_cancelled', turn_sequence: 3 });
        await expect(statuses.filter({ hasText: /^Stopping…$/ })).toHaveCount(0);
        await expect(page.getByText(/Response interrupted/)).toHaveCount(0);
        await expect(recover).toHaveCount(0);
        expect(posts).toHaveLength(3);
        expect(fixture.writes).toHaveLength(0);
        expect(fixture.controlReceiptReads).toEqual(
          [posts[0], posts[0]].map((post) => ({
            ...post,
            path: `${post!.path}/lookup`,
            body: JSON.parse(post!.body!),
          })),
        );
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });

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
        const conversation = page.locator('[data-active-conversation]');
        await expect(conversation).toBeVisible();
        await expect(conversation.getByText(/^Response interrupted/)).toHaveCount(0);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

const refusals = [
  {
    controls: { runtime_support: { cancel: false, steer: true, resolve_approval: true } },
    reason: 'This Agent’s runtime does not support stopping this response.',
  },
  { controls: { target_active: false }, reason: 'This response is no longer active.' },
];
for (const width of [390, 1600]) {
  for (const { controls, reason } of refusals) {
    test(`LOCAL a refused press disables Stop for this reply only at ${width}px: ${reason}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      appendFollowup(fixture);
      try {
        await page.setViewportSize({ width, height: 900 });
        await fixture.route(page, baseURL!);
        const posts = await routeFollowupStop(page, fixture, () => false, controls);
        await page.goto(agentUrl);
        await expect(stopButton(page)).toBeEnabled();
        await stopButton(page).click();
        const notice = page.getByRole('status').filter({ hasText: reason });
        await expect(notice).toHaveCount(1);
        await expect(notice).toBeInViewport({ ratio: 1 });
        await expect(stopButton(page)).toBeDisabled();
        await expect(stopButton(page)).toHaveAccessibleDescription(reason);
        await page.screenshot({ path: info.outputPath('refused.png') });
        await page.getByRole('textbox', { name: 'Message', exact: true }).press('Escape');
        await expect(stopButton(page)).toBeDisabled();
        fixture.append({ type: 'turn_completed', turn_sequence: 3 });
        const next = { response_id: 'resp_next', command_id: 'cmd_next', turn_sequence: 5 };
        fixture.append({ type: 'turn_started', turn_sequence: 5 }, next);
        await expect(stopButton(page)).toBeEnabled();
        await expect(notice).toHaveCount(0);
        expect(posts).toEqual([]);
        expect(fixture.writes).toEqual([]);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }

  test(`LOCAL "Check status" says that it is checking until the conversation is there at ${width}px`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'assistant', content: 'Recorded part of the reply' });
    try {
      await page.setViewportSize({ width, height: 900 });
      await page.clock.install();
      await fixture.route(page, baseURL!);
      await page.goto(agentUrl);
      await expect(stopButton(page)).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await stopButton(page).click();
      await expect.poll(() => fixture.writes.length).toBe(1);
      await page.clock.fastForward(30_001);
      await expect(checkStatus(page)).toBeEnabled();
      await page.screenshot({ path: info.outputPath('before.png') });
      const { snapshots } = fixture;
      fixture.holdSnapshot = true;
      await checkStatus(page).click();
      const checking = page.getByRole('button', { name: 'Checking…', exact: true });
      await expect(checking).toBeDisabled();
      await expect(checking).toBeInViewport({ ratio: 1 });
      await expect(waitingNotice(page)).toHaveCount(1);
      await expect(page.getByText('Recorded part of the reply', { exact: true })).toBeVisible();
      await expect.poll(() => fixture.snapshotPending).toBe(true);
      await page.screenshot({ path: info.outputPath('checking.png') });
      await checking.click({ force: true });
      fixture.releaseSnapshot();
      await expect(checkStatus(page)).toBeEnabled();
      await expect(checking).toHaveCount(0);
      // One reading of two pages, whatever was pressed meanwhile.
      expect(fixture.snapshots).toBe(snapshots + 2);
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL "Try stopping again" counts the named time down and then works by itself at 390px', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  appendFollowup(fixture);
  try {
    await page.setViewportSize({ width: 390, height: 900 });
    const now = Date.now();
    await page.clock.install({ time: now - 60_000 });
    await fixture.route(page, baseURL!);
    // The page repeats the first request by itself. After the second refusal a person decides.
    const posts = await routeFollowupStop(page, fixture, (attempt) => [1, 5][attempt - 1] ?? false);
    await page.goto(agentUrl);
    await expect(stopButton(page)).toBeEnabled();
    // Pause only after the lazy Agent route has finished mounting.
    await page.clock.pauseAt(now);
    await stopButton(page).click();
    await expect.poll(() => posts.length).toBe(1);
    await page.clock.runFor(1_001);
    await expect.poll(() => posts.length).toBe(2);

    const recover = retryStop(page);
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    const countdown = (seconds: number) =>
      page.getByText(`The server is busy. You can try stopping again in ${seconds}s.`, {
        exact: true,
      });
    await expect(recover).toBeDisabled();
    await expect(countdown(5)).toBeVisible();
    const box = (await page.locator('.agent-composer__box').boundingBox())!;
    for (const item of [recover, countdown(5)]) {
      await expect(item).toBeInViewport({ ratio: 1 });
      const bounds = (await item.boundingBox())!;
      expect(bounds.y + bounds.height).toBeLessThanOrEqual(box.y);
    }
    await expect(field).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath('waiting.png') });

    await page.clock.runFor(3_000);
    await expect(countdown(2)).toBeVisible();
    await recover.click({ force: true });
    await field.press('Escape');
    await page.clock.runFor(1_999);
    await expect(recover).toBeDisabled();
    expect(posts).toHaveLength(2);

    await page.clock.runFor(1);
    await expect(recover).toBeEnabled();
    await expect(countdown(1)).toHaveCount(0);
    await expect(recover).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath('usable.png') });
    expect(posts).toHaveLength(2);
    await recover.click();
    await expect.poll(() => posts.length).toBe(3);
    expect(posts[2]).toEqual(posts[0]);
    await expect(page.getByRole('status').filter({ hasText: /^Stopping…$/ })).toHaveCount(1);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL a follow-up Stop recovers busy on its original request and both tabs replay its terminal', async ({
  page,
  context,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const second = await context.newPage();
  try {
    appendFollowup(fixture);
    await fixture.route(page, baseURL!);
    await fixture.route(second, baseURL!);
    const posts = await routeFollowupStop(page, fixture, (attempt) => attempt === 1);
    await page.clock.install();
    await second.goto(agentUrl);
    await expect(stopButton(second)).toBeEnabled();
    await page.bringToFront();
    await page.goto(agentUrl);
    await expect(stopButton(page)).toBeEnabled();
    await expect.poll(() => fixture.streams.size).toBe(2);
    await stopButton(page).click();
    await expect.poll(() => posts.length).toBe(1);
    await page.clock.fastForward(1_001);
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
      await expect(tab.getByRole('button', { name: /Stop.*response/ })).toHaveCount(0);
      await expect(tab.getByText(/Response interrupted/)).toHaveCount(0);
      await expect(waitingNotice(tab)).toHaveCount(0);
    }
    expect(posts).toHaveLength(2);
    expect(fixture.writes).toHaveLength(0);
    expect(fixture.controlReceiptReads).toEqual([
      { ...posts[0], path: `${posts[0]!.path}/lookup`, body: JSON.parse(posts[0]!.body!) },
    ]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  } finally {
    await second.close();
    await fixture.close(page);
  }
});

for (const failed of [false, true]) {
  test(`LOCAL live gap keeps Stop feedback visible through ${failed ? 'failed delivery' : 'the deadline'}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    let submitted = false;
    try {
      await page.clock.install();
      await fixture.route(page, baseURL!);
      await page.route('**/responses/resp_1/controls', async (route) => {
        if (route.request().method() === 'POST') {
          submitted = true;
          await held;
        }
        return route.fallback();
      });
      if (failed) {
        await page.route('**/api/v2/commands/cmd_control', (route) =>
          route.fulfill({
            json: {
              ...commandStatus(fixture.started, true),
              status: 'failed',
              delivery: 'runtime_lost',
              failure: 'runtime_lost',
            },
          }),
        );
      }
      await page.goto(agentUrl);
      await expect(stopButton(page)).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      fixture.gap(1);
      await expect(
        page
          .locator('.agent-surface')
          .getByText('Live reply may be incomplete. Waiting for recorded output.', { exact: true }),
      ).toBeVisible();
      await stopButton(page).click();
      await expect.poll(() => submitted).toBe(true);
      const stopping = page.getByRole('status').filter({ hasText: /^Stopping…$/ });
      const stopPending = page.getByRole('button', { name: 'Stopping response', exact: true });
      await expect(stopping).toHaveCount(1);
      await expect(stopping).toBeVisible();
      await expect(stopPending).toBeDisabled();
      release();
      await expect.poll(() => fixture.writes.length).toBe(1);
      if (!failed) {
        await expect(stopping).toHaveCount(1);
        await expect(stopping).toBeVisible();
        await expect(stopPending).toBeDisabled();
        await page.clock.fastForward(30_001);
      }
      const feedback = failed
        ? page
            .getByRole('status')
            .filter({ hasText: /^The Stop request could not be delivered\.$/ })
        : waitingNotice(page);
      await expect(feedback).toHaveCount(1);
      await expect(feedback).toBeVisible();
      await expect(stopping).toHaveCount(0);
      await expect(checkStatus(page)).toBeEnabled();
      const composer = page.locator('.agent-composer__box');
      const box = (await composer.boundingBox())!;
      for (const item of [feedback, checkStatus(page)]) {
        await expect(item).toBeInViewport({ ratio: 1 });
        const bounds = (await item.boundingBox())!;
        expect(bounds.y + bounds.height).toBeLessThanOrEqual(box.y);
      }
      if (failed) await expect(stopButton(page)).toBeEnabled();
      else await expect(stopPending).toBeDisabled();
    } finally {
      release();
      await fixture.close(page);
    }
  });
}
