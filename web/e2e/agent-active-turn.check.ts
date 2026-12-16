import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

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
