import { expect, test, type Page } from '@playwright/test';
import type { Launch, TriggerPreview } from '@cma/client';
import { recorded } from './agent-startup-fixtures';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { verifiedEntryHeaders } from './public-entry-binding.fixture';

const reply = '- First item\n- **Last item**';

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`LOCAL one streaming turn presentation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const start = new Date(fixture.started);
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      const now = new Date(start.getTime() + 21_000);
      try {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        // The installed clock runs until pauseAt. Put the target beyond the test's real-time budget.
        await page.clock.install({ time: now.getTime() - 60_000 });
        await page.clock.pauseAt(now);
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        await expect.poll(() => fixture.streams.size).toBe(1);
        const status = page.getByRole('region', { name: 'What the agent is working through' });
        await expect(status.getByRole('status')).toHaveText('Working');

        fixture.live('text_delta', '- First item\n');
        const assistant = page.getByRole('article', { name: 'Chrono Agent' });
        await expect(assistant.getByRole('listitem')).toHaveCount(1);
        fixture.live('text_delta', '- **Last item**');
        await expect(assistant.getByRole('listitem')).toHaveCount(2);
        await expect(assistant.getByRole('group', { name: 'Message actions' })).toHaveCount(0);
        await expect(assistant.locator('time')).toHaveCount(0);
        await expect(assistant.locator('.message__avatar')).toHaveCount(1);
        await expect(status).toHaveCount(1);
        await expect(status.getByRole('status')).toHaveText('Responding');
        await expect(page.locator('[data-tone=active] time')).toHaveText('21s');
        await expect(status.locator('.agent-mascot')).toHaveCount(0);
        await expect(page.getByRole('heading', { name: 'Working on it' })).toHaveCount(0);
        await expect(page.getByText(/Still waiting|No new activity seen here/)).toHaveCount(0);

        const caret = assistant.locator('[data-streaming-caret]');
        await expect(caret).toHaveCount(1);
        await expect(caret).toHaveAttribute('aria-hidden', 'true');
        await expect(caret).toHaveCSS('animation-name', 'none');
        await expect
          .poll(() =>
            caret.evaluate((node) => {
              const block = node.parentElement;
              const text = block?.querySelector('strong')?.firstChild;
              if (!text || !text.textContent) return false;
              const last = document.createRange();
              last.setStart(text, text.textContent.length - 1);
              last.setEnd(text, text.textContent.length);
              const character = last.getBoundingClientRect();
              const cursor = node.getBoundingClientRect();
              const conversation = node.closest('.agent-surface__conversation');
              return (
                character.right <= cursor.left &&
                cursor.top < character.bottom &&
                cursor.bottom > character.top &&
                document.documentElement.scrollWidth <= innerWidth + 1 &&
                !!conversation &&
                conversation.scrollWidth <= conversation.clientWidth + 1
              );
            }),
          )
          .toBe(true);

        const activity = status.getByRole('button', { name: 'View activity' });
        await activity.focus();
        await page.keyboard.press('Enter');
        const panel = page.getByRole('dialog', { name: 'Activity' });
        await expect(panel.getByRole('button', { name: 'Close' })).toBeFocused();
        await page.keyboard.press('Escape');
        await expect(activity).toHaveAttribute('aria-expanded', 'false');
        await expect(activity).toBeFocused();
        await page.screenshot({ path: info.outputPath(`streaming-${theme}-${width}.png`) });

        await page.clock.fastForward(299_000);
        await expect(status.getByRole('status')).toHaveText('Responding');
        await page.clock.fastForward(1000);
        await expect(status.getByRole('status')).toHaveText('No new activity seen here');
        await expect(status).toContainText('for 5m');
        fixture.live('text_delta', ' updated');
        await expect(status.getByRole('status')).toHaveText('Responding');

        fixture.append({ type: 'message', role: 'assistant', content: `${reply} updated` });
        await expect(caret).toHaveCount(0);
        await expect(assistant.getByRole('group', { name: 'Message actions' })).toHaveCount(0);
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await expect(assistant.getByRole('button', { name: 'Copy content' })).toBeEnabled();
        await expect(status).toHaveCount(0);
        await expect(page.locator('.message-stream').getByText('Turn ended')).toHaveCount(0);
        await page.reload();
        await expect(assistant.getByRole('button', { name: 'Copy content' })).toBeEnabled();
        expect(fixture.writes).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

test('LOCAL confirmed Stop keeps the same turn active until durable cancellation', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'assistant', content: 'Recorded partial result' });
  try {
    await fixture.route(page, baseURL!);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    const stop = page.getByRole('button', { name: 'Stop response', exact: true });
    await expect(stop).toBeEnabled();
    const completedCommand = page.waitForResponse((response) =>
      new URL(response.url()).pathname.endsWith('/commands/cmd_control'),
    );
    const accepted = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' &&
        new URL(response.url()).pathname.endsWith('/controls'),
    );
    await stop.click();
    expect((await accepted).status()).toBe(202);
    expect(await (await completedCommand).json()).toMatchObject({ status: 'completed' });
    const progress = page.locator('.thinking');
    await expect(progress.getByRole('status')).toHaveText('Stopping…');
    const interrupted = page.getByRole('status').filter({ hasText: /^Response interrupted/ });
    await expect(interrupted).toHaveCount(0);
    const answer = page.getByRole('article', { name: 'Chrono Agent' });
    const incomplete = answer.getByRole('status').filter({ hasText: /^Reply incomplete$/ });
    await expect(incomplete).toHaveCount(0);
    await expect(answer.getByRole('group', { name: 'Message actions' })).toHaveCount(0);

    fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
    await expect(progress).toHaveCount(0);
    await expect(incomplete).toBeVisible();
    await expect(interrupted).toHaveCount(0);
    await expect(answer.getByRole('button', { name: 'Copy content' })).toBeEnabled();
    await expect(answer.getByRole('button', { name: /^(Helpful|Needs improvement)$/ })).toHaveCount(
      0,
    );
    const next = fixture.items.length + 1;
    fixture.append(
      { type: 'turn_started', turn_sequence: next },
      {
        command_id: 'cmd_next',
        response_id: 'resp_next',
        turn_sequence: next,
      },
    );
    await expect(progress.getByRole('status')).toHaveText('Working');
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });
    fixture.live('text_delta', 'Next turn only', next);
    await expect(page.getByText('Next turn only', { exact: true })).toBeVisible();
    await expect(progress.getByRole('status')).toHaveText('Responding');
    await expect(interrupted).toHaveCount(0);
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL a recorded partial answer survives Stop and reload', async ({ page, baseURL }) => {
  if (baseURL === undefined) throw new Error('A loopback preview is required.');
  const fixture = new LocalAgentV2();
  const task = 'Summarize the checklist.';
  const partial = 'The first item is to confirm the schedule.';
  const agentPath = `/agents/${fixture.boundary.agent.id}`;
  const operation = 'stop-reload-task';
  const creations: unknown[] = [];
  const cancellationRequests: string[] = [];
  const progress = page.getByRole('region', { name: 'What the agent is working through' });
  const partialReply = page.getByRole('article', { name: 'Chrono Agent' }).filter({
    has: page.getByText(partial, { exact: true }),
  });
  const answer = partialReply.getByText(partial, { exact: true });
  const composer = page.getByRole('textbox', { name: 'Message', exact: true });
  const stop = page.getByRole('button', { name: 'Stop response', exact: true });
  const header = page.locator('[data-agent-toolbar]');

  try {
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === 'POST' && /\/responses\/[^/]+\/controls$/.test(path)) {
        cancellationRequests.push(path);
      }
    });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await fixture.route(page, baseURL);
    await page.route(/\/api\/v1\/(sandboxes|agents)(\?.*)?$/, (route) => {
      if (route.request().method() === 'GET' && creations.length === 0) {
        return route.fulfill({ json: { items: [] } });
      }
      return route.fallback();
    });
    await page.route('**/api/v2/ui/task-experience', (route) =>
      route.fulfill({
        json: {
          object: 'cma.ui.task_experience',
          schema_version: 1,
          account_id: fixture.owner,
          capabilities: {
            task_home_admission: true,
            desktop_enable: false,
            suggested_followup_admission: false,
            browser_takeover: false,
            replay_presentation: false,
          },
        },
      }),
    );
    await page.route('**/api/agent-manager/v1/agents', (route) => {
      if (route.request().method() !== 'POST') return route.fallback();
      expect(fixture.snapshots).toBe(0);
      creations.push(route.request().postDataJSON());
      fixture.boundary.agent = {
        ...fixture.boundary.agent,
        status: 'working',
        first_message: {
          state: 'execution_observed',
          purpose: 'task',
          queued_at: fixture.started,
          turn_sequence: 1,
        },
      };
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: task });
      return route.fulfill({ status: 202, json: { id: operation, status: 'queued' } });
    });
    await page.route(`**/api/agent-manager/v1/agent-lifecycle/${operation}`, (route) =>
      route.fulfill({
        json: {
          id: operation,
          status: 'succeeded',
          phase: 'agent_startup',
          agent_id: fixture.boundary.agent.id,
          events: [],
        },
      }),
    );

    await test.step('Start a task from Home', async () => {
      await page.goto('/agent-manager');
      await page.getByLabel('Your task', { exact: true }).fill(task);
      await page.getByRole('button', { name: 'Start task', exact: true }).click();
      await expect(page).toHaveURL(new URL(agentPath, baseURL).href);
      expect(creations).toEqual([expect.objectContaining({ initial_message: task })]);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(header.getByText('Working', { exact: true })).toBeVisible();
    });

    await test.step('Receive part of the answer', async () => {
      fixture.live('text_delta', partial);
      await expect(answer).toBeVisible();
      await expect(progress.getByRole('status')).toHaveText('Responding');
    });

    await test.step('Stop that answer and wait for durable cancellation', async () => {
      await stop.click();
      await expect(progress.getByRole('status')).toHaveText('Stopping…');
      await expect
        .poll(() => fixture.writes)
        .toEqual([
          expect.objectContaining({
            path: '/api/v2/agents/agt_contract/responses/resp_1/controls',
            key: expect.any(String),
            body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
          }),
        ]);
      fixture.append({ type: 'message', role: 'assistant', content: partial });
      fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
      fixture.boundary.agent = { ...fixture.boundary.agent, status: 'ready' };
      fixture.append({ type: 'status_changed', from: 'working', to: 'ready' });
      await expect(progress).toHaveCount(0);
      await expect(answer).toBeVisible();
      await expect(header.getByText('Ready', { exact: true })).toBeVisible();
    });

    await test.step('Reload and copy the recorded partial answer', async () => {
      const snapshots = fixture.snapshots;
      await page.reload();
      await expect.poll(() => fixture.snapshots).toBeGreaterThan(snapshots);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(answer).toHaveCount(1);
      await expect(answer).toBeVisible();
      await expect(header.getByText('Ready', { exact: true })).toBeVisible();
      await expect(progress).toHaveCount(0);
      await expect(stop).toHaveCount(0);
      await expect(composer).toBeEditable();
      const copy = partialReply.getByRole('button', { name: 'Copy content', exact: true });
      await answer.hover();
      await copy.click();
      await expect(copy).toHaveAttribute('title', 'Copied');
      await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(partial);
      expect(cancellationRequests).toEqual([
        '/api/v2/agents/agt_contract/responses/resp_1/controls',
      ]);
      expect(fixture.writes).toHaveLength(1);
      expect(creations).toHaveLength(1);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
    });
  } finally {
    await fixture.close(page);
  }
});

const triggerNow = Date.parse('2026-12-16T12:00:00Z');
const triggerTask = 'Review the example';
const triggerAnswer = 'The review is complete.';

function triggerTurn(ageMs: number) {
  const fixture = new LocalAgentV2();
  const { boundary } = fixture;
  const started = new Date(triggerNow - ageMs).toISOString();
  const created = new Date(triggerNow - 2 * 60 * 60_000).toISOString();
  boundary.sandbox = {
    ...boundary.sandbox,
    status: 'active',
    created_at: created,
    last_activity_at: created,
    updated_at: created,
  };
  boundary.agent = {
    ...boundary.agent,
    title: triggerTask,
    created_at: created,
    status: 'working',
    sandbox: { ...boundary.agent.sandbox, status: 'active' },
  };
  const summary = boundary.workspace.agents.find(({ id }) => id === boundary.agent.id);
  if (!summary) throw new Error('Missing task list fixture');
  boundary.workspace = {
    ...boundary.workspace,
    agents: [
      {
        ...summary,
        title: triggerTask,
        status: 'working',
        task_status: 'working',
        task_started_at: started,
        task_activity_at: started,
      },
    ],
  };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding, started);
  fixture.append({ type: 'message', role: 'user', content: triggerTask }, null, started);
  return fixture;
}

async function enterTrigger({
  page,
  baseURL,
  fixture,
  resolution,
}: {
  page: Page;
  baseURL: string;
  fixture: LocalAgentV2;
  resolution: 'created' | 'reused';
}) {
  const { boundary } = fixture;
  const launch: Launch = {
    ...recorded<Launch>('launches.json', 'launch-immediate-create'),
    first_message: resolution === 'reused' ? 'completed' : 'queued',
  };
  const ready: Launch = {
    ...launch,
    state: 'ready',
    revision: launch.revision + 1,
    first_message: resolution === 'reused' ? 'completed' : 'execution_observed',
    resolution: {
      choice_required: false,
      sandbox: { state: 'reused', id: boundary.sandbox.id },
      workspace: { state: resolution, id: boundary.workspace.id },
      agent: { state: resolution, id: boundary.agent.id },
    },
  };
  await page.clock.setFixedTime(triggerNow);
  await fixture.route(page, baseURL);
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: fixture.owner,
        visitor: false,
        capabilities: ['launch_triggers', 'use_own_sandboxes'],
      },
    }),
  );
  await page.route('**/api/v1/triggers/public/public_contract', (route) =>
    route.fulfill({
      json: {
        ...recorded<TriggerPreview>('triggers.json', 'triggers-preview'),
        always_review: true,
      },
    }),
  );
  await page.route('**/api/v2/triggers/public/public_contract/launches', (route) =>
    route.fulfill({
      status: 202,
      headers: verifiedEntryHeaders(route.request(), fixture.owner),
      json: launch,
    }),
  );
  await page.route(`**/api/v1/launches/${launch.id}`, (route) => route.fulfill({ json: ready }));
  await page.goto('/t/public_contract');
  await page.getByRole('button', { name: 'Try it', exact: true }).click();
  await expect(page).toHaveURL(new URL(`/agents/${boundary.agent.id}`, baseURL).href);
}

function triggerTimers(page: Page) {
  return {
    header: page.locator('[data-agent-toolbar]').locator('time[datetime^="PT"]'),
    task: page
      .getByRole('tree', { name: 'Personal Agents' })
      .getByRole('treeitem', { name: /^Review the example,/ }),
  };
}

async function expectRunningTime(page: Page, times: { headerTime: string; taskTime: string }) {
  const { header, task } = triggerTimers(page);
  await expect(header).toHaveText(times.headerTime);
  await expect(header).toBeVisible();
  await expect(task.getByText(times.taskTime, { exact: true })).toBeVisible();
  await expect(task).toHaveAccessibleName(`${triggerTask}, Working, ${times.taskTime}`);
}

for (const scenario of [
  { resolution: 'created', age: 15_000, headerTime: '15s', taskTime: '<1m' },
  { resolution: 'reused', age: 110 * 60_000, headerTime: '1h 50m', taskTime: '1h 50m' },
] satisfies ReadonlyArray<{
  resolution: 'created' | 'reused';
  age: number;
  headerTime: string;
  taskTime: string;
}>) {
  test(`LOCAL Trigger shows the recorded start of a ${scenario.resolution} conversation after reload`, async ({
    page,
    baseURL,
  }) => {
    if (baseURL === undefined) throw new Error('A loopback preview is required.');
    const fixture = triggerTurn(scenario.age);
    try {
      await enterTrigger({ page, baseURL, fixture, resolution: scenario.resolution });
      await expectRunningTime(page, scenario);

      const snapshots = fixture.snapshots;
      await page.reload();
      await expect.poll(() => fixture.snapshots).toBeGreaterThan(snapshots);
      await expectRunningTime(page, scenario);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const visibility of ['open', 'closed']) {
  test(`LOCAL Trigger timers stop when the turn completes with the page ${visibility}`, async ({
    page,
    baseURL,
  }) => {
    if (baseURL === undefined) throw new Error('A loopback preview is required.');
    const fixture = triggerTurn(15_000);
    const { boundary } = fixture;
    const agentPath = `/agents/${boundary.agent.id}`;
    let conversation = page;
    try {
      await enterTrigger({ page, baseURL, fixture, resolution: 'created' });
      await expectRunningTime(page, { headerTime: '15s', taskTime: '<1m' });
      await expect.poll(() => fixture.streams.size).toBe(1);
      if (visibility === 'closed') {
        await page.close();
        await expect.poll(() => fixture.streams.size).toBe(0);
      }

      const finishedAt = new Date(triggerNow).toISOString();
      boundary.agent = { ...boundary.agent, status: 'ready' };
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.map((agent) => ({
          ...agent,
          status: 'ready',
          task_status: 'completed',
          task_started_at: undefined,
          task_activity_at: finishedAt,
        })),
      };
      fixture.append(
        { type: 'message', role: 'assistant', content: triggerAnswer },
        null,
        finishedAt,
      );
      fixture.append({ type: 'turn_completed', turn_sequence: 1 }, null, finishedAt);
      fixture.append({ type: 'status_changed', from: 'working', to: 'ready' }, null, finishedAt);

      if (visibility === 'closed') {
        conversation = await page.context().newPage();
        await conversation.clock.setFixedTime(triggerNow + 2 * 60_000);
        await fixture.route(conversation, baseURL);
        await conversation.goto(agentPath);
      }
      const timers = triggerTimers(conversation);
      const expectFinished = async () => {
        await expect(conversation.getByText(triggerAnswer, { exact: true })).toBeVisible();
        await expect(timers.header).toHaveCount(0);
        await expect(timers.task.locator('.task-running__time')).toHaveCount(0);
        const activityTime = timers.task.locator('time');
        await expect(activityTime).toHaveCount(1);
        await expect(activityTime).toBeVisible();
        await expect(timers.task).toHaveAccessibleName(
          /^Review the example, Turn ended, (?:[01]\d|2[0-3]):[0-5]\d$/,
        );
      };
      await expectFinished();
      await conversation.clock.setFixedTime(triggerNow + 3 * 60_000);
      await expectFinished();
      await conversation.reload();
      await expectFinished();
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
    } finally {
      await fixture.close(conversation);
    }
  });
}
