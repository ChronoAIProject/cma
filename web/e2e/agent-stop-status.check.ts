import { expect, test, type Page } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

const agentUrl = '/agents/agt_contract';
const checkStatus = (page: Page) => page.getByRole('button', { name: 'Check status', exact: true });
const stopButton = (page: Page) => page.getByRole('button', { name: 'Stop response', exact: true });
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
  busyAttempt: (attempt: number) => boolean | Promise<boolean>,
  { target = later, deliveryFails = false } = {},
) {
  const status = {
    ...commandStatus(fixture.started, true),
    turn_sequence: target.turn_sequence,
    ...(deliveryFails
      ? { status: 'failed', delivery: 'runtime_lost', failure: 'runtime_lost' }
      : { delivery: 'write_confirmed' }),
  };
  const posts: { path: string; key: string | undefined; body: string | null }[] = [];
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
              command_id: target.command_id,
              response_id: target.response_id,
            },
            turn_sequence: target.turn_sequence,
          },
          target: { response_id: target.response_id, turn_sequence: target.turn_sequence },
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
    if (await busyAttempt(posts.length))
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
        target: { response_id: target.response_id, turn_sequence: target.turn_sequence },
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
      let releaseFirst!: () => void;
      const heldFirst = new Promise<void>((resolve) => {
        releaseFirst = resolve;
      });
      let releaseLookup!: () => void;
      const heldLookup = new Promise<void>((resolve) => {
        releaseLookup = resolve;
      });
      let releaseRetry!: () => void;
      const heldRetry = new Promise<void>((resolve) => {
        releaseRetry = resolve;
      });
      appendFollowup(fixture);
      try {
        await page.setViewportSize({ width: viewportWidth, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((scheme) => localStorage.setItem('cma:appearance', scheme), theme);
        const now = Date.now();
        await page.clock.install({ time: now - 60_000 });
        await fixture.route(page, baseURL!);
        await page.route('**/responses/resp_followup/controls/lookup', async (route) => {
          await heldLookup;
          return route.fallback();
        });
        const posts = await routeFollowupStop(page, fixture, async (attempt) => {
          if (attempt === 1) await heldFirst;
          if (attempt === 2) await heldRetry;
          return attempt <= 2;
        });
        await page.goto(agentUrl);
        await expect(stopButton(page)).toBeEnabled();
        // Pause only after the lazy Agent route has finished mounting.
        await page.clock.pauseAt(now);
        await stopButton(page).click();
        await expect.poll(() => posts.length).toBe(1);
        await expect(page.getByText('We can’t confirm this response action')).toHaveCount(0);
        releaseFirst();
        const statuses = page.getByRole('status');
        const waiting = statuses.filter({ hasText: /^Stop is waiting to retry…$/ });
        const retrying = statuses.filter({ hasText: /^Retrying Stop…$/ });
        const ended = statuses.filter({ hasText: /^The reply is still running\.$/ });
        await expect(waiting).toHaveCount(1);
        await expect(statuses.filter({ hasText: /^Stopping…$/ })).toHaveCount(0);
        expect(posts).toHaveLength(1);
        await page.screenshot({ path: info.outputPath('waiting.png') });
        await page.clock.fastForward(1_001);
        await expect(retrying).toHaveCount(1);
        await expect(waiting).toHaveCount(0);
        // Retry status can render while the receipt lookup still precedes the POST.
        expect(posts).toHaveLength(1);
        releaseLookup();
        await expect.poll(() => posts.length).toBe(2);
        expect(posts[0]!.path).toContain('/responses/resp_followup/controls');
        expect(posts[0]!.key).toBeTruthy();
        expect(JSON.parse(posts[0]!.body!)).toMatchObject({
          turn_sequence: 3,
          command: { type: 'cancel' },
        });
        expect(posts[1]).toEqual(posts[0]);
        await page.screenshot({ path: info.outputPath('retrying.png') });

        releaseRetry();
        await expect(ended).toHaveCount(1);
        await expect(retrying).toHaveCount(0);
        await expect(statuses.filter({ hasText: /Working|Checking Stop request/ })).toHaveCount(0);
        await expect(page.getByText(/CMA had a problem/)).toHaveCount(0);
        await expect(page.getByText('Recovery may resend the original Stop request.')).toHaveCount(
          0,
        );
        const recover = page.getByRole('button', { name: 'Try stopping again', exact: true });
        await expect(recover).toBeInViewport();
        await expect(checkStatus(page)).toHaveCount(0);
        await page.screenshot({ path: info.outputPath('ended.png') });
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
        releaseFirst();
        releaseLookup();
        releaseRetry();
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

test('LOCAL Stop failure appears in earlier activity and Review focuses the current turn', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 250;
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({
    type: 'tool_started',
    call_id: 'earlier-step',
    title: 'Check the earlier draft',
    kind: 'execute',
    status: 'running',
  });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  const current = { ...later, turn_sequence: fixture.items.length + 1 };
  fixture.append({ type: 'turn_started', turn_sequence: current.turn_sequence }, current);

  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  let submitted = false;
  try {
    await page.setViewportSize({ width: 320, height: 568 });
    await fixture.route(page, baseURL!);
    const posts = await routeFollowupStop(
      page,
      fixture,
      async () => {
        submitted = true;
        await held;
        return false;
      },
      { target: current, deliveryFails: true },
    );
    await page.goto(agentUrl);
    const entries = page.getByRole('button', { name: 'View activity', exact: true });
    await expect(entries).toHaveCount(2);
    await stopButton(page).click();
    await expect.poll(() => submitted).toBe(true);
    await entries.first().press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Activity' });
    const earlierCommand = dialog.getByRole('button', { name: /^Command 1\b/ });
    await expect(earlierCommand).toBeVisible();
    const earlierBox = await earlierCommand.boundingBox();
    release();
    await expect(dialog.getByRole('alert')).toHaveText('Current turn: Stop failed');
    expect(await earlierCommand.boundingBox()).toEqual(earlierBox);
    await dialog.getByRole('button', { name: 'Review', exact: true }).press('Enter');
    await expect(dialog).toHaveCount(0);
    const currentFeedback = page.locator('.thinking__key').getByRole('status');
    await expect(currentFeedback).toBeFocused();
    await expect(currentFeedback.getByText('Stop delivery failed')).toBeInViewport({ ratio: 1 });
    expect(posts).toHaveLength(1);
  } finally {
    release();
    await fixture.close(page);
  }
});

for (const [width, height] of [
  [195, 422],
  [240, 480],
  [257, 480],
  [280, 480],
  [320, 568],
  [360, 640],
  [390, 844],
] as const) {
  for (const failed of [false, true]) {
    test(`LOCAL live gap keeps Stop feedback visible through ${failed ? 'failed delivery' : 'the deadline'} at ${width}px`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ reducedMotion: 'reduce' });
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
            .getByText('Live reply may be incomplete. Waiting for recorded output.', {
              exact: true,
            }),
        ).toBeVisible();
        await stopButton(page).click();
        await expect.poll(() => submitted).toBe(true);
        const stopping = page.getByRole('status').filter({ hasText: /^Stopping…$/ });
        const stopPending = page.getByRole('button', { name: 'Stopping response', exact: true });
        await expect(stopping).toHaveCount(1);
        await expect(stopping).toBeVisible();
        await expect(stopPending).toBeDisabled();
        const entry = page.getByRole('button', { name: 'View activity', exact: true });
        const strip = page.locator('.thinking__key');
        const original = await entry.boundingBox();
        await entry.press('Enter');
        release();
        await expect.poll(() => fixture.writes.length).toBe(1);
        if (!failed) {
          await expect(stopping).toHaveCount(1);
          await expect(stopping).toBeVisible();
          await expect(stopPending).toBeDisabled();
          await page.clock.fastForward(30_001);
        }
        const dialog = page.getByRole('dialog', { name: 'Activity' });
        const expected = failed
          ? 'The Stop request could not be delivered.'
          : 'Interruption is not confirmed yet.';
        await expect(dialog.getByRole('alert').filter({ hasText: expected })).toBeInViewport({
          ratio: 1,
        });
        await page.screenshot({ path: info.outputPath('stop-in-activity.png') });
        await page.keyboard.press('Escape');
        await expect(dialog).toHaveCount(0);
        const feedback = strip.getByRole('status');
        const label = failed
          ? width >= 320
            ? 'Stop delivery failed'
            : 'Stop failed'
          : width >= 320
            ? 'Stop unconfirmed'
            : 'Stop pending';
        const visibleLabel = feedback.getByText(label, { exact: true });
        await expect(visibleLabel).toBeVisible();
        await expect(feedback).toContainText(expected);
        await page.screenshot({ path: info.outputPath('stop-in-conversation.png') });
        expect(await entry.boundingBox()).toEqual(original);
        expect((await strip.boundingBox())?.height).toBe(44);
        const { clip, lines } = await visibleLabel.evaluate((element) => {
          const text = document.createRange();
          text.selectNodeContents(element);
          return {
            clip: element.closest('.thinking__key')!.getBoundingClientRect().toJSON(),
            lines: Array.from(text.getClientRects(), (line) => line.toJSON()),
          };
        });
        expect(lines.length).toBeLessThanOrEqual(2);
        const [entryBox, checkBox] = await Promise.all([
          entry.boundingBox(),
          checkStatus(page).boundingBox(),
        ]);
        for (const line of lines) {
          expect(line.left).toBeGreaterThanOrEqual(entryBox!.x + entryBox!.width + 12);
          expect(line.right).toBeLessThanOrEqual(checkBox!.x - 12);
          expect(line.top).toBeGreaterThanOrEqual(clip.top);
          expect(line.bottom).toBeLessThanOrEqual(clip.bottom);
        }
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
}

for (const [width, height] of [
  [195, 422],
  [320, 568],
  [390, 844],
] as const) {
  for (const panelTurn of ['current', 'earlier'] as const) {
    for (const notice of ['approval', 'failure', 'failed Stop'] as const) {
      test(`LOCAL ${notice} keeps Command 2 under the pointer in ${panelTurn} Activity at ${width}px`, async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalAgentV2();
        fixture.streamKeepAliveMs = 250;
        const current = { ...later, turn_sequence: panelTurn === 'current' ? 1 : 7 };
        const first = panelTurn === 'current' ? current : binding;
        fixture.append({ type: 'turn_started', turn_sequence: first.turn_sequence }, first);
        for (const step of [1, 2]) {
          fixture.append({
            type: 'tool_started',
            call_id: `step-${step}`,
            title: `Review sample ${step}`,
            kind: 'execute',
            status: 'running',
          });
          fixture.append({
            type: 'tool_updated',
            call_id: `step-${step}`,
            title: null,
            status: 'completed',
            output: { text: `Output from command ${step}`, truncated: false },
          });
        }
        if (panelTurn === 'earlier') {
          fixture.append({ type: 'turn_completed', turn_sequence: first.turn_sequence });
          fixture.append({ type: 'turn_started', turn_sequence: current.turn_sequence }, current);
        }

        let release!: () => void;
        const held = new Promise<void>((resolve) => {
          release = resolve;
        });
        let submitted = false;
        try {
          await page.setViewportSize({ width, height });
          await fixture.route(page, baseURL!);
          const posts =
            notice === 'failed Stop'
              ? await routeFollowupStop(
                  page,
                  fixture,
                  async () => {
                    submitted = true;
                    await held;
                    return false;
                  },
                  { target: current, deliveryFails: true },
                )
              : [];
          await page.goto(agentUrl);
          await expect.poll(() => fixture.streams.size).toBe(1);
          if (notice === 'failed Stop') {
            await stopButton(page).click();
            await expect.poll(() => submitted).toBe(true);
          }
          const entry = page.getByRole('button', { name: 'View activity', exact: true }).first();
          await entry.press('Enter');
          const dialog = page.getByRole('dialog', { name: 'Activity' });
          const row = dialog.getByRole('button', { name: /^Command 2\b/ });
          await expect(row).toBeInViewport({ ratio: 1 });
          const before = (await row.boundingBox())!;
          const x = before.x + before.width / 2;
          const y = before.y + before.height / 2;
          await page.mouse.move(x, y);

          let message: string;
          if (notice === 'approval') {
            fixture.append({
              type: 'approval_requested',
              approval_id: 'sample',
              action: 'Publish the sample?',
              detail: 'Share it with reviewers.',
            });
            message = 'Approval needed';
          } else if (notice === 'failure') {
            fixture.append({
              type: 'turn_failed',
              turn_sequence: current.turn_sequence,
              failure: { class: 'agent_turn_timeout', detail: 'Synthetic timeout' },
            });
            message = 'Agent run failed';
          } else {
            release();
            message =
              panelTurn === 'current'
                ? 'The Stop request could not be delivered.'
                : 'Current turn: Stop failed';
          }
          await expect(dialog.getByRole('alert')).toHaveText(message);
          expect(await row.boundingBox()).toEqual(before);
          expect(
            await row.evaluate(
              (button, point) => button.contains(document.elementFromPoint(...point)),
              [x, y] as const,
            ),
          ).toBe(true);
          await page.mouse.click(x, y);
          await expect(dialog.getByLabel('Recorded output')).toHaveText('Output from command 2');
          expect(posts).toHaveLength(notice === 'failed Stop' ? 1 : 0);
        } finally {
          release();
          await fixture.close(page);
        }
      });
    }
  }
}
