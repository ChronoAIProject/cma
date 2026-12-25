import './agent-foreground-layout.cases';
import './agent-model-limits.cases';
import './agent-v2-tool-timing.cases';
import './agent-v2-first-task.cases';
import './agent-v2-sandbox-refresh.cases';
import { test, expect, type Page, type Route } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import {
  activityAnchors,
  checkActivityLayout,
  expectStableActivity,
  observeActivityShifts,
} from './turn-activity-layout';
import { traceOpeningReads, openingReads } from './agent-v2-reads.fixture';

const message = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true });
const thinking = (page: Page) => page.getByRole('status').filter({ hasText: /^Running a tool$/ });
const recover = (page: Page) => page.getByRole('button', { name: 'Recover pending request' });
function clean(fixture: LocalAgentV2) {
  expect(fixture.boundary.writes).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
  expect(fixture.boundary.errors).toEqual([]);
  expect(fixture.errors).toEqual([]);
}
async function open(page: Page, fixture: LocalAgentV2, baseURL: string) {
  await fixture.route(page, baseURL);
  await page.goto('/agents/agt_contract');
  await expect(message(page)).toBeVisible();
}

for (const theme of ['light', 'dark']) {
  test(`LOCAL ${theme}: independent input receipt and rich replay preserve accessible chronology`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.holdInput = true;
    try {
      await open(page, fixture, baseURL!);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await page.evaluate(() => {
        document.body.dataset.recoveryPanelSeen = 'false';
        const observe = (node: Node) => {
          if (
            node instanceof Element &&
            (node.matches('.agent-pending-panel') || node.querySelector('.agent-pending-panel'))
          )
            document.body.dataset.recoveryPanelSeen = 'true';
        };
        new MutationObserver((records) => {
          for (const record of records) for (const node of record.addedNodes) observe(node);
        }).observe(document.body, { childList: true, subtree: true });
      });
      await message(page).fill('Inspect the repository.');
      await page.getByRole('button', { name: 'Send message', exact: true }).click();
      await expect.poll(() => fixture.writes.length).toBe(1);
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: 'Inspect the repository.' });
      fixture.append({
        type: 'tool_started',
        call_id: 'slow',
        title: 'Run tests',
        kind: 'execute',
        status: 'running',
      });
      fixture.append({
        type: 'tool_started',
        call_id: 'fast',
        title: 'Read package',
        kind: 'read',
        status: 'running',
      });
      fixture.live('reasoning_summary_delta', 'Inspecting dependencies');
      const toggle = page.getByRole('button', { name: 'View activity', exact: true });
      await expect(thinking(page)).toBeVisible();
      await expect(toggle).toBeVisible();
      await expect(page.locator('.thinking__elapsed')).toHaveText(/^2m \d+s$/);
      await toggle.focus();
      await page.keyboard.press('Enter');
      await expect(toggle).toBeFocused();
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
      const body = await toggle.getAttribute('aria-controls');
      expect(body).toBeTruthy();
      expect(await page.evaluate((id) => document.getElementById(id!) !== null, body)).toBe(true);
      await expect(page.locator('.thinking__reasoning')).toHaveText('Inspecting dependencies');
      await expect(page.locator('.thinking__activity')).toHaveCount(2);
      const tools = page.getByRole('article', { name: /^Tool call: / });
      const command = page.getByRole('article', { name: 'Tool call: Run tests', exact: true });
      await expect(tools).toHaveCount(1);
      await expect(command.getByRole('img', { name: 'In progress', exact: true })).toBeVisible();
      await expect(message(page)).toHaveValue('');
      await expect(page.locator('.message--user').filter({ hasText: 'Sending…' })).toContainText(
        'Inspect the repository.',
      );
      await expect(recover(page)).toHaveCount(0);
      await expect(page.getByLabel('Pending request')).toHaveCount(0);
      expect(fixture.streams.size).toBe(1);
      fixture.acceptInput();
      await expect(message(page)).toHaveValue('');
      await expect(recover(page)).toHaveCount(0);
      await expect(page.locator('body')).toHaveAttribute('data-recovery-panel-seen', 'false');
      const beforeGrowth = await activityAnchors(page);
      const text = 'Live progress remains readable.\n\n'.repeat(70);
      fixture.live('text_delta', text);
      await expect(page.locator('.message--assistant')).toContainText(
        'Live progress remains readable.',
      );
      await expectStableActivity(page, beforeGrowth);
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      await checkActivityLayout(page, info, `agent-v2-${theme}`);
      const toolAnchors = await activityAnchors(page);
      const checkShifts = await observeActivityShifts(page);
      fixture.append({ type: 'tool_updated', call_id: 'fast', status: 'completed', title: null });
      await expect(page.locator('.thinking__activity')).toHaveCount(1);
      await expectStableActivity(page, toolAnchors);
      await page.locator('.tool-calls__toggle[aria-expanded="false"]').click();
      await expect(page.locator('.tool-call__literal')).toHaveText(['Run tests', 'Read package']);
      await expect(command.getByRole('img', { name: 'In progress', exact: true })).toBeVisible();
      fixture.append({ type: 'tool_updated', call_id: 'slow', status: 'failed', title: null });
      await expect(page.locator('.thinking__activity')).toHaveCount(0);
      await expectStableActivity(page, toolAnchors);
      await expect(page.locator('.tool-call__literal')).toHaveText(['Run tests', 'Read package']);
      await expect(command.getByRole('img', { name: 'Failed', exact: true })).toBeVisible();
      await checkShifts();
      fixture.append({ type: 'message', role: 'assistant', content: text });
      await page.reload();
      await expect(toggle).toBeVisible();
      await expect(page.locator('.thinking__reasoning')).toHaveCount(0);
      const replayedTools = page.getByRole('button', {
        name: /^Ran 1 command · Read 1 file.*· 1 failed$/,
      });
      await expect(replayedTools).toHaveAttribute('aria-expanded', 'false');
      await replayedTools.press('Enter');
      await expect(replayedTools).toHaveAttribute('aria-expanded', 'true');
      await expect(page.locator('.tool-call__literal')).toHaveText(['Read package', 'Run tests']);
      await expect.poll(() => fixture.streams.size).toBe(1);
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(toggle).toHaveCount(0);
      await expect(tools).toHaveCount(2);
      expect(fixture.writes).toHaveLength(1);
      clean(fixture);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL: explicit input recovery after reload keeps its body, key and selected transport', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.loseInput = true;
  fixture.revealInputReceipt = false;
  try {
    await open(page, fixture, baseURL!);
    await message(page).fill('First line\nSecond line 🛰️');
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    await expect(recover(page)).toBeEnabled();
    await expect(page.getByLabel('Pending request').getByRole('alert')).toContainText(
      'We can’t confirm this message arrived',
    );
    expect(fixture.writes).toHaveLength(1);
    fixture.enabled = false;
    await page.reload();
    await expect(recover(page)).toBeEnabled();
    expect(fixture.writes).toHaveLength(1);
    fixture.revealInputReceipt = true;
    await recover(page).click();
    await expect(recover(page)).toHaveCount(0);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.writes[0]!.key).toBeTruthy();
    expect(fixture.receiptReads.length).toBeGreaterThanOrEqual(2);
    for (const lookup of fixture.receiptReads) {
      expect(lookup).toEqual({ ...fixture.writes[0], path: `${fixture.writes[0]!.path}/receipt` });
    }
    expect(fixture.writes[0]!.body).toEqual({ input: 'First line\nSecond line 🛰️', stream: true });
    await expect.poll(() => fixture.streams.size).toBe(1);
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

for (const outcome of [
  'fresh',
  'admitted',
  'changed turn',
  'lost permission',
  'unclear',
] as const) {
  test(`LOCAL Stop conflict in one press: ${outcome}`, async ({ page, baseURL }) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    const path = '**/responses/resp_1/controls';
    const retry = page.getByRole('button', { name: 'Try stopping again', exact: true });
    const stop = page.getByRole('button', { name: 'Stop response', exact: true });
    const posts: { body: string | null; key: string | undefined }[] = [];
    let reads = 0;
    let lookups = 0;
    let streams = 0;
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === '/api/v2/agents/agt_contract/events') streams += 1;
    });
    const receipt = (revision: number) => ({
      object: 'cma.response.control',
      control: commandStatus(fixture.started, true),
      target: { response_id: 'resp_1', turn_sequence: 1 },
      expected_agent_revision: revision,
    });
    try {
      await page.clock.install();
      await fixture.route(page, baseURL!);
      await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
        route.fulfill({
          json: {
            capabilities: [
              'view_details',
              'view_history',
              ...(outcome === 'lost permission' && posts.length > 0 ? [] : ['operate_agent']),
            ],
            policy_revision: 1,
            revalidate_at: null,
          },
        }),
      );
      await page.route(`${path}/lookup`, (route) => {
        lookups += 1;
        return route.fulfill({
          json:
            outcome === 'admitted'
              ? { state: 'admitted', control: receipt(10) }
              : { state: 'unknown' },
        });
      });
      await page.route(path, (route) => {
        const request = route.request();
        if (request.method() === 'GET') {
          reads += 1;
          const changed = outcome === 'changed turn' && posts.length > 0;
          return route.fulfill({
            json: {
              object: 'cma.response.controls',
              response: commandStatus(fixture.started),
              target: { response_id: 'resp_1', turn_sequence: 1 },
              agent_revision: posts.length > 0 ? 12 : 10,
              target_active: !changed,
              runtime_support: { cancel: true, steer: true, resolve_approval: true },
            },
          });
        }
        posts.push({
          body: request.postData(),
          key: request.headers()['idempotency-key'],
        });
        if (outcome === 'fresh' && posts.length === 3)
          return route.fulfill({ status: 202, json: receipt(12) });
        const code =
          outcome === 'fresh' && posts.length === 2
            ? 'response_control_not_admitted'
            : 'response_control_conflict';
        return route.fulfill({
          status: 409,
          json: {
            error: { type: 'invalid_request_error', code, message: 'Conflict', param: null },
          },
        });
      });
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      await stop.click();

      if (outcome === 'fresh' || outcome === 'admitted') {
        await expect(page.getByRole('button', { name: 'Stopping response' })).toBeDisabled();
        await expect.poll(() => fixture.reads).toContain('/api/v2/commands/cmd_control');
      } else if (outcome === 'changed turn') {
        const over = page
          .getByRole('status')
          .filter({ hasText: 'This response is no longer active.' });
        await expect(over).toHaveCount(1);
        await expect(stop).toBeDisabled();
        // The open stream has not brought the end, so a new one asks for it.
        await expect.poll(() => streams).toBe(2);
        await expect.poll(() => fixture.streams.size).toBe(1);
        // It does not bring the end either, and nothing else is tried without a person.
        await page.clock.runFor(10_000);
        await expect(over).toHaveCount(1);
        await expect(stop).toBeDisabled();
        expect(streams).toBe(2);
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await expect(stop).toHaveCount(0);
        const next = { response_id: 'resp_next', command_id: 'cmd_next', turn_sequence: 3 };
        fixture.append({ type: 'turn_started', turn_sequence: 3 }, next);
        await expect(stop).toBeEnabled();
        await expect(over).toHaveCount(0);
      } else {
        await expect(retry).toBeVisible();
      }

      expect(lookups).toBe(1);
      expect(reads).toBe(outcome === 'fresh' ? 3 : outcome === 'admitted' ? 1 : 2);
      expect(posts).toHaveLength(outcome === 'fresh' ? 3 : outcome === 'unclear' ? 2 : 1);
      expect(posts[0]!.key).toBeTruthy();
      if (outcome === 'fresh' || outcome === 'unclear') expect(posts[1]).toEqual(posts[0]);
      if (outcome === 'fresh') {
        expect(posts[2]!.key).toBeTruthy();
        expect(posts[2]!.key).not.toBe(posts[0]!.key);
        expect(JSON.parse(posts[2]!.body!)).toEqual({
          turn_sequence: 1,
          expected_agent_revision: 12,
          command: { type: 'cancel' },
        });
      }
      if (outcome === 'unclear') {
        await page.reload();
        await expect(retry).toBeEnabled();
        expect(lookups).toBe(2);
        expect(posts).toHaveLength(2);
      }
      clean(fixture);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const reopen of ['copied tab', 'same tab'] as const) {
  test(`LOCAL: Stop in flight can be replayed after reloading the ${reopen}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    type StopRequest = { key: string | undefined; body: unknown };
    let capture!: (request: StopRequest) => void;
    const pending = new Promise<StopRequest>((resolve) => {
      capture = resolve;
    });
    let intercepted = false;
    let held: Route | undefined;
    let reopened = page;
    try {
      await open(page, fixture, baseURL!);
      await page.route('**/responses/resp_1/controls', async (route) => {
        if (!intercepted && route.request().method() === 'POST') {
          intercepted = true;
          held = route;
          capture({
            key: route.request().headers()['idempotency-key'],
            body: route.request().postDataJSON(),
          });
          return;
        }
        await route.fallback();
      });
      await page.getByRole('button', { name: 'Stop response', exact: true }).click();
      const original = await pending;
      expect(original.key).toBeTruthy();
      if (reopen === 'copied tab') {
        const popup = page.waitForEvent('popup');
        await page.evaluate(() => {
          window.open('about:blank', '_blank');
        });
        reopened = await popup;
        await fixture.route(reopened, baseURL!);
        await reopened.goto('/agents/agt_contract');
        await expect(
          reopened.getByRole('button', { name: /^(Check status|Try stopping again)$/ }),
        ).toBeEnabled();
        await held!.abort();
        held = undefined;
        await page.close();
      } else {
        // Preserve the bytes from before teardown can report the canceled fetch.
        const inFlight = await page.evaluate(() => Object.entries(sessionStorage));
        await held!.abort();
        held = undefined;
        await page.addInitScript((entries) => {
          for (const [key, value] of entries) sessionStorage.setItem(key, value);
        }, inFlight);
      }
      await reopened.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
        route.fulfill({
          json: {
            capabilities: ['view_details', 'view_history', 'operate_agent'],
            policy_revision: 1,
            revalidate_at: null,
          },
        }),
      );
      await reopened.reload();
      const retry = reopened.getByRole('button', { name: 'Try stopping again' });
      await expect(retry).toBeEnabled({ timeout: 5000 });
      expect(fixture.writes).toEqual([]);
      expect(fixture.controlReceiptReads.at(-1)).toMatchObject(original);
      await retry.click();
      await expect(retry).toHaveCount(0);
      await expect.poll(() => fixture.reads).toContain('/api/v2/commands/cmd_control');
      expect(fixture.writes).toEqual([
        {
          ...original,
          path: '/api/v2/agents/agt_contract/responses/resp_1/controls',
        },
      ]);
      clean(fixture);
    } finally {
      await held?.abort().catch(() => {});
      await fixture.close(reopened);
    }
  });
}

test('LOCAL: incomplete snapshots permit input while the tail waits for the final page', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'message', role: 'user', content: 'Recorded request' });
  fixture.append({ type: 'message', role: 'assistant', content: 'Recorded answer' });
  fixture.holdSnapshot = true;
  try {
    await open(page, fixture, baseURL!);
    await expect.poll(() => fixture.snapshots).toBe(2);
    await message(page).fill('Next request');
    await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
    expect(fixture.streams.size).toBe(0);
    await message(page).press('Enter');
    await expect.poll(() => fixture.writes.length).toBe(1);
    await expect(message(page)).toHaveValue('');
    fixture.releaseSnapshot();
    await expect(page.locator('.message--assistant')).toContainText('Recorded answer');
    await expect.poll(() => fixture.streams.size).toBe(1);
    expect(fixture.writes).toHaveLength(1);
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL: newest transcript and sending stay available during history loading and cached return', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 250;
  const previousReply = 'The newest recorded answer is visible before history finishes.';
  const nextInput = 'Continue while older activity is loading.';
  const nextReply = 'The new response remains in the cached conversation.';
  const oldBinding = { response_id: 'resp_old', command_id: 'cmd_old', turn_sequence: 1 };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, oldBinding);
  fixture.append({ type: 'message', role: 'user', content: 'Previous request' });
  fixture.append({ type: 'message', role: 'assistant', content: previousReply });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  fixture.holdSnapshot = true;
  let releaseUsage!: () => void;
  let releaseReturnTranscript!: () => void;
  const usageGate = new Promise<void>((resolve) => (releaseUsage = resolve));
  const returnGate = new Promise<void>((resolve) => (releaseReturnTranscript = resolve));
  let usageReads = 0;
  let returning = false;
  const transcript = {
    agent_id: 'agt_contract',
    through_seq: 4,
    turns: [
      {
        turn_sequence: 1,
        started_at: fixture.started,
        owner_message: 'Previous request',
        agent_messages: [previousReply],
        messages: [
          { sequence: 2, role: 'user', content: 'Previous request', appended_at: fixture.started },
          { sequence: 3, role: 'assistant', content: previousReply, appended_at: fixture.started },
        ],
        outcome: { type: 'completed', at: fixture.started },
      },
    ],
  };
  try {
    await traceOpeningReads(page);
    await page.clock.install();
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/agents/agt_contract/transcript', async (route) => {
      if (returning) await returnGate;
      await route.fulfill({ json: transcript });
    });
    await page.route('**/api/v1/agents/agt_contract/usage', async (route) => {
      usageReads += 1;
      await usageGate;
      await route.fulfill({
        json: {
          agent_id: 'agt_contract',
          through_seq: 4,
          input_tokens: 12,
          output_tokens: 24,
          context_used: 36,
        },
      });
    });
    const latest = page.getByText(previousReply, { exact: true });
    const snapshotReads = async () =>
      (await openingReads(page)).filter((read) => read.kind === 'snapshot');
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    await page.goto('/agents/agt_contract');
    await test.step('Newest recorded reply is visible while usage and older history are held', async () => {
      await expect(latest).toBeVisible();
      await expect.poll(() => usageReads).toBe(1);
      await expect(page.locator('.active-thinking')).toHaveCount(0);
    });
    await test.step('Snapshot pages start in cursor order while usage is held', async () => {
      await expect.poll(() => fixture.snapshotPending).toBe(true);
      expect(fixture.snapshots).toBe(2);
      expect(await snapshotReads()).toEqual([
        { kind: 'snapshot', page: 'first', phases: expect.arrayContaining(['consumed']) },
        { kind: 'snapshot', page: 'next', phases: ['started'] },
      ]);
    });
    await test.step('Send works while both usage and the next page are held', async () => {
      await message(page).fill(nextInput);
      await expect(send).toBeEnabled();
      await send.click();
      await expect.poll(() => fixture.writes.length).toBe(1);
      expect(fixture.writes[0]!.body).toEqual({ input: nextInput, stream: true });
      await expect(message(page)).toHaveValue('');
      await expect(page.locator('.message--user').filter({ hasText: nextInput })).toContainText(
        'Sent',
      );
      expect(fixture.snapshotPending).toBe(true);
    });
    await message(page).fill('Keep this unsent follow-up.');
    await expect(latest).toBeVisible();
    const replyTop = (await latest.boundingBox())!.y;
    await test.step('Usage completion neither reloads a page nor moves the newest reply', async () => {
      releaseUsage();
      expect(fixture.snapshotPending).toBe(true);
      fixture.releaseSnapshot();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(latest).toBeVisible();
      await expect.poll(async () => (await latest.boundingBox())?.y).toBeCloseTo(replyTop, 0);
      expect(usageReads).toBe(1);
      expect(fixture.snapshots).toBe(2);
      expect((await snapshotReads()).map((read) => read.page)).toEqual(['first', 'next']);
    });
    await expect(message(page)).toHaveValue('Keep this unsent follow-up.');
    await expect(page.locator('.message--user').filter({ hasText: nextInput })).toHaveCount(1);
    fixture.append({ type: 'turn_started', turn_sequence: 5 }, { ...binding, turn_sequence: 5 });
    fixture.append({ type: 'message', role: 'user', content: nextInput });
    fixture.append({ type: 'message', role: 'assistant', content: nextReply });
    fixture.append({ type: 'turn_completed', turn_sequence: 5 });
    await expect(page.getByText(nextReply, { exact: true })).toBeVisible();
    await expect(page.locator('.message--user').filter({ hasText: nextInput })).toHaveCount(1);
    await expect(page.locator('.message__delivery')).toHaveCount(0);
    await expect(message(page)).toHaveValue('Keep this unsent follow-up.');
    await page.screenshot({
      path: info.outputPath('nonblocking-history.png'),
      animations: 'disabled',
    });
    await test.step('Cached return keeps the newest reply visible and starts no pagination', async () => {
      const completedReads = (await openingReads(page)).length;
      await page.clock.pauseAt(new Date(Date.now() + 1000));
      returning = true;
      await page.getByRole('link', { name: 'CMA home', exact: true }).click();
      await expect(page).toHaveURL(new URL('/agent-manager', baseURL!).href);
      await expect.poll(() => fixture.streams.size).toBe(0);
      await page.goBack();
      await expect(page).toHaveURL(/\/agents\/agt_contract$/);
      // One authorized opening batch may prepare a transcript and first page.
      // The conversation is complete, so it is there without them and can be written to.
      await expect(page.getByText(nextReply, { exact: true })).toBeVisible();
      await expect(message(page)).toHaveValue('Keep this unsent follow-up.');
      await expect(send).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      const returnReads = () => openingReads(page).then((reads) => reads.slice(completedReads));
      const transcripts = async () =>
        (await returnReads()).filter((read) => read.kind === 'transcript');
      // The transcript is still held. If its read has begun, it ends unused, at once or when it
      // expires, and nothing asks for it again.
      await page.clock.fastForward(5001);
      await expect
        .poll(async () => (await transcripts()).every((read) => read.phases.includes('aborted')))
        .toBe(true);
      const trace = await returnReads();
      expect(trace.filter((read) => read.page === 'next')).toHaveLength(0);
      expect(trace.filter((read) => read.kind === 'snapshot').length).toBeLessThanOrEqual(1);
      const prepared = await transcripts();
      expect(prepared.length).toBeLessThanOrEqual(1);
      expect(prepared.flatMap((read) => read.phases)).not.toContain('consumed');
      await expect(page.getByText(nextReply, { exact: true })).toBeVisible();
      await info.attach('cached-return-read-lifecycle', {
        body: JSON.stringify(trace),
        contentType: 'application/json',
      });
    });
    await test.step('The sent message appears once and is submitted once after return', async () => {
      await expect(page.locator('.message--user').filter({ hasText: nextInput })).toHaveCount(1);
      await expect(message(page)).toHaveValue('Keep this unsent follow-up.');
      await expect(page.locator('.active-thinking')).toHaveCount(0);
      expect(fixture.writes).toHaveLength(1);
    });
    clean(fixture);
  } finally {
    releaseUsage();
    releaseReturnTranscript();
    await fixture.close(page);
  }
});

test('LOCAL: flag reversal preserves an existing AG-UI selection', async ({ page, baseURL }) => {
  const fixture = new LocalAgentV2();
  fixture.enabled = false;
  try {
    await open(page, fixture, baseURL!);
    expect(fixture.snapshots).toBe(0);
    fixture.enabled = true;
    await page.reload();
    await expect(message(page)).toBeVisible();
    expect(fixture.snapshots).toBe(0);
    expect(fixture.streams.size).toBe(0);
    const selected = await page.evaluate(() =>
      Object.keys(sessionStorage)
        .filter((key) => key.endsWith(':local-owner:agt_contract'))
        .map((key) => JSON.parse(sessionStorage.getItem(key)!).transport),
    );
    expect(selected).toEqual(['agui']);
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL: reconnect account revalidation clears the previous account conversation', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'message', role: 'assistant', content: 'Previous account conversation' });
  try {
    await open(page, fixture, baseURL!);
    await expect(page.locator('.message--assistant')).toContainText(
      'Previous account conversation',
    );
    await expect.poll(() => fixture.streams.size).toBe(1);
    fixture.owner = 'another-owner';
    fixture.endTails();
    await expect(
      page.getByText('Your sign-in changed. Open the Agent again to continue.'),
    ).toBeVisible();
    await expect(page.locator('.message--assistant')).toHaveCount(0);
    await expect(message(page)).toHaveCount(0);
    expect(fixture.reads.filter((path) => path.includes('/events?'))).toHaveLength(1);
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});
