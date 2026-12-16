import { writeFile } from 'node:fs/promises';
import { setTimeout as delay } from 'node:timers/promises';
import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

test('starts, approves and stops a conversation, then reloads and copies', async ({
  page,
  baseURL,
}, info) => {
  const theme = info.project.use.colorScheme === 'dark' ? 'dark' : 'light';
  if (baseURL === undefined) throw new Error('A loopback preview is required.');
  const fixture = new LocalAgentV2();
  fixture.externalApprovals = true;
  fixture.streamKeepAliveMs = 500;
  const task = 'Summarize the checklist.';
  const partial = 'The first item is to confirm the schedule.';
  const agentPath = `/agents/${fixture.boundary.agent.id}`;
  const operation = 'stop-reload-task';
  const creations: unknown[] = [];
  const cancellationRequests: string[] = [];
  let releaseStop!: () => void;
  const pendingStop = new Promise<void>((resolve) => {
    releaseStop = resolve;
  });
  const progress = page.getByRole('region', { name: 'What the agent is working through' });
  const partialReply = page.getByRole('article', { name: 'Chrono Agent' }).filter({
    has: page.getByText(partial, { exact: true }),
  });
  const answer = partialReply.getByText(partial, { exact: true });
  const composer = page.getByRole('textbox', { name: 'Message', exact: true });
  const stop = page.getByRole('button', { name: 'Stop response', exact: true });
  const stopping = page.getByRole('button', { name: 'Stopping response', exact: true });
  const header = page.locator('[data-agent-toolbar]');
  const video = page.video();
  const pageErrors: string[] = [];
  const telemetry: string[] = [];
  page.on('pageerror', (error) => pageErrors.push(error.message));

  const frames: Record<string, number> = {};
  const startedAt = performance.now();
  function flushFixtureStream() {
    for (const stream of fixture.streams) stream.write(': ' + ' '.repeat(4096) + '\n\n');
  }
  async function frame(name: string, hold = 1000) {
    frames[name] = Math.round(performance.now() - startedAt);
    await page.evaluate((phase) => {
      document.documentElement.dataset.capturePhase = phase;
    }, name);
    await page.screenshot({ path: info.outputPath(name + '.png'), animations: 'disabled' });
    await delay(hold);
  }

  try {
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === 'POST' && /\/responses\/[^/]+\/controls$/.test(path)) {
        cancellationRequests.push(path);
      }
    });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    if (info.project.use.browserName === 'chromium')
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await page.addInitScript((selectedTheme) => {
      localStorage.setItem('cma:appearance', selectedTheme);
      const nativeWriteText = navigator.clipboard?.writeText.bind(navigator.clipboard);
      if (nativeWriteText)
        Object.defineProperty(navigator.clipboard, 'writeText', {
          value: async (text: string) => {
            await nativeWriteText(text);
            document.documentElement.dataset.copiedText = text;
          },
        });
    }, theme);
    await page.context().route('https://identity.example.test/**', (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: '<title>Review access</title><button>Approve</button>',
      }),
    );
    await fixture.route(page, baseURL);
    await page.route('**/responses/resp_1/controls', async (route) => {
      if (route.request().method() === 'POST') await pendingStop;
      await route.fallback();
    });
    await page.route('**/api/v1/telemetry/browser', (route) => {
      const request = route.request();
      if (request.method() !== 'POST') return route.fallback();
      telemetry.push(request.postData() ?? '');
      return route.fulfill({ status: 204 });
    });
    await page.addInitScript(() => {
      const observe = (message: string, stack?: string) => {
        const key = 'conversation-capture-errors';
        const prior = JSON.parse(sessionStorage.getItem(key) ?? '[]') as string[];
        sessionStorage.setItem(
          key,
          JSON.stringify([
            ...prior,
            { message, stack, phase: document.documentElement.dataset.capturePhase },
          ]),
        );
      };
      window.addEventListener('error', (event) => observe(event.message, event.error?.stack));
      window.addEventListener('unhandledrejection', (event) =>
        observe(String(event.reason), event.reason?.stack),
      );
    });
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
      await expect
        .poll(() => page.locator('body').getAttribute('data-ds-dark-theme'))
        .toBe(theme === 'dark' ? '' : null);
      await frame('01-start');
      await page.getByRole('button', { name: 'Start task', exact: true }).click();
      await expect(page).toHaveURL(new URL(agentPath, baseURL).href);
      expect(creations).toEqual([expect.objectContaining({ initial_message: task })]);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(header.getByText('Working', { exact: true })).toBeVisible();
      await expect(progress.getByRole('status')).toHaveText('Working');
      await frame('02-working');
    });

    await test.step('Review approval and resume the same turn', async () => {
      const approval = {
        approval_id: 'ea_fixture',
        provider: 'nyxid',
        turn_sequence: 1,
      };
      const url = 'https://identity.example.test/assistant/approvals';
      fixture.append({
        ...approval,
        type: 'external_approval_requested',
        revision: 1,
        waiting_since: fixture.started,
        deadline_at: new Date(Date.parse(fixture.started) + 300_000).toISOString(),
        approve_url: url,
      });
      flushFixtureStream();
      const wait = page.getByRole('heading', { name: 'Waiting for your approval' });
      await expect(wait).toBeVisible();
      await frame('03-approval');
      const popupOpened = page.waitForEvent('popup');
      await page.getByRole('link', { name: 'Review and approve' }).click();
      const popup = await popupOpened;
      await expect(popup).toHaveURL(url);
      await popup.getByRole('button', { name: 'Approve' }).click();
      await popup.close();
      await page.bringToFront();
      await expect.poll(() => fixture.streams.size).toBe(1);
      fixture.append({
        ...approval,
        type: 'external_approval_resolved',
        revision: 2,
        resolution: 'approved',
      });
      flushFixtureStream();
      await expect(wait).toHaveCount(0);
      await expect(progress.getByRole('status')).toHaveText('Working');
      await frame('04-approved-working');
    });

    await test.step('Receive part of the answer', async () => {
      fixture.live('text_delta', partial);
      flushFixtureStream();
      await expect(answer).toBeVisible();
      await expect(progress.getByRole('status')).toHaveText('Responding');
      await frame('05-responding');
    });

    await test.step('Stop that answer and wait for durable cancellation', async () => {
      await stop.click();
      await expect(progress.getByRole('status')).toHaveText('Stopping…');
      await expect(stopping).toBeDisabled();
      await expect(page.getByText('Draft only', { exact: true })).toBeVisible();
      await expect
        .poll(() =>
          stopping.evaluate((button) => {
            const composer = button.closest('.agent-composer__box')!.getBoundingClientRect();
            const rect = button.getBoundingClientRect();
            return (
              rect.left >= Math.max(0, composer.left) &&
              rect.right <= Math.min(window.innerWidth, composer.right) &&
              rect.top >= Math.max(0, composer.top) &&
              rect.bottom <= Math.min(window.innerHeight, composer.bottom)
            );
          }),
        )
        .toBe(true);
      await frame('06-stopping');
      releaseStop();
      await expect
        .poll(() => fixture.writes)
        .toEqual([
          expect.objectContaining({
            path: '/api/v2/agents/agt_contract/responses/resp_1/controls',
            key: expect.any(String),
            body: {
              turn_sequence: 1,
              expected_agent_revision: 10,
              command: { type: 'cancel' },
            },
          }),
        ]);
      fixture.append({ type: 'message', role: 'assistant', content: partial });
      fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
      fixture.boundary.agent = { ...fixture.boundary.agent, status: 'ready' };
      fixture.append({ type: 'status_changed', from: 'working', to: 'ready' });
      flushFixtureStream();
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
      await frame('07-reloaded');
      const copy = partialReply.getByRole('button', { name: 'Copy content', exact: true });
      await answer.hover();
      await copy.click();
      await expect(copy).toHaveAttribute('title', 'Copied');
      await expect(page.locator('html')).toHaveAttribute('data-copied-text', partial);
      await frame('08-copied', 350);
      await delay(Math.max(0, 15_500 - (performance.now() - startedAt)));
      expect(cancellationRequests).toEqual([
        '/api/v2/agents/agt_contract/responses/resp_1/controls',
      ]);
      expect(fixture.writes).toHaveLength(1);
      expect(creations).toHaveLength(1);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(pageErrors).toEqual([]);
      const errors = await page.evaluate(() =>
        sessionStorage.getItem('conversation-capture-errors'),
      );
      expect(errors ?? '').not.toMatch(/useEffectEvent|React error #440/);
    });
  } catch (cause) {
    await page.screenshot({ path: info.outputPath('failure.png'), animations: 'disabled' });
    throw cause;
  } finally {
    releaseStop();
    await writeFile(info.outputPath('frames.json'), JSON.stringify(frames, null, 2));
    const windowErrors = await page
      .evaluate(() => sessionStorage.getItem('conversation-capture-errors'))
      .catch(() => null);
    await writeFile(info.outputPath('telemetry.json'), JSON.stringify({ telemetry, windowErrors }));
    await fixture.close(page);
    await video?.saveAs(info.outputPath('conversation.webm'));
    await writeFile(info.outputPath('page-errors.json'), JSON.stringify(pageErrors));
  }
});
