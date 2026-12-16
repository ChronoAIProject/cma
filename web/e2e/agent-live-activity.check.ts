import { expect, test } from '@playwright/test';
import { binding, cursor, LocalAgentV2 } from './agent-v2.fixture';
import { emulateHidden, heldResponse } from './fe-auth-reads.fixture';

const cases = [
  'held history',
  'history completes',
  'tab return',
  'tab return with live text',
  'running tool updates',
  'history unavailable',
  'turn ends',
  'stream disconnected',
] as const;

for (const scenario of cases) {
  test(`LOCAL verified live activity with ${scenario}`, async ({ page, baseURL }) => {
    const fixture = new LocalAgentV2();
    const history = heldResponse();
    const stream = heldResponse();
    const request = 'Recorded request while older activity loads';
    const command = 'Check the synthetic fixture';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: request });
    const snapshot = [...fixture.items];
    const incarnation = 'a'.repeat(64);
    const base = {
      schema_version: 1,
      agent_id: 'agt_contract',
      incarnation,
      through_cursor: cursor(snapshot.length),
    };
    let continuationReads = 0;
    let latestHead = base.through_cursor;
    let observedHead: string | undefined;
    let transcriptThrough = snapshot.length;
    let holdStream = false;
    try {
      if (scenario === 'turn ends')
        fixture.boundary.agent = { ...fixture.boundary.agent, status: 'working' };
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/events?*', async (route) => {
        if (holdStream) await stream.ready;
        await route.fallback();
      });
      await page.route('**/api/v2/agents/agt_contract/events/head', (route) => {
        observedHead = latestHead;
        return route.fulfill({
          json: {
            ...base,
            through_cursor: latestHead,
            object: 'cma.agent.event_head',
            active_turn: snapshot[0],
          },
        });
      });
      await page.route('**/api/v1/agents/agt_contract/transcript', (route) =>
        route.fulfill({
          json: {
            agent_id: 'agt_contract',
            through_seq: transcriptThrough,
            turns: [
              {
                turn_sequence: 1,
                started_at: fixture.started,
                owner_message: request,
                messages: [
                  { sequence: 2, role: 'user', content: request, appended_at: fixture.started },
                ],
                agent_messages: [],
                outcome: { type: 'active' },
              },
            ],
          },
        }),
      );
      await page.route('**/api/v2/agents/agt_contract/events/snapshot**', async (route) => {
        const pageCursor = new URL(route.request().url()).searchParams.get('page_cursor');
        const continuation = pageCursor !== null;
        const through = continuation
          ? Number(pageCursor.split('.').at(-2))
          : Math.max(transcriptThrough, Number(latestHead.split('.').at(-1)));
        if (continuation) {
          continuationReads++;
          await history.ready;
          if (scenario === 'history unavailable')
            return route.fulfill({
              status: 503,
              json: {
                error: {
                  type: 'server_error',
                  code: 'agent_read_unavailable',
                  message: 'Synthetic temporary history failure',
                  param: null,
                },
              },
            });
        }
        return route.fulfill({
          json: {
            ...base,
            through_cursor: cursor(through),
            object: 'cma.agent.event_page',
            items: continuation ? fixture.items.slice(1, through) : snapshot.slice(0, 1),
            next_page_cursor: continuation ? null : `ags1.${incarnation}.${through}.1`,
          },
        });
      });
      await page.goto('/agents/agt_contract');
      const main = page.getByRole('main');
      const task = page
        .getByRole('tree', { name: 'Personal Agents' })
        .getByRole('treeitem')
        .first();
      const header = main.locator('.agent-toolbar__status');
      const loading = main.getByText('Loading conversation activity.', { exact: true });
      const activity = main.getByRole('button', { name: 'View activity', exact: true });
      const activityPanel = main.getByRole('region', {
        name: 'What the agent is working through',
      });
      const running = activityPanel.getByText(`execute - ${command} - running - ongoing`, {
        exact: true,
      });
      const openActivity = async () => {
        await expect(activity).toBeVisible();
        if ((await activity.getAttribute('aria-expanded')) !== 'true') await activity.click();
        await expect(activity).toHaveAttribute('aria-expanded', 'true');
      };
      const observeText = async () => {
        fixture.live('text_delta', 'Fresh reply text');
        await expect(main.getByText('Fresh reply text', { exact: true })).toBeVisible();
        await expect(header.getByText('Working', { exact: true })).toBeVisible();
        await expect(task).toHaveAccessibleName(/Working/);
        await openActivity();
        await expect(running).toHaveCount(0);
      };
      await expect.poll(() => continuationReads).toBe(1);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(main.getByText(request, { exact: true })).toBeVisible();
      await expect(loading).toBeAttached();
      await expect(header.getByText('Working', { exact: true })).toBeVisible();
      await expect(task).toHaveAccessibleName(/Working/);
      fixture.append({
        type: 'tool_started',
        call_id: 'live-command',
        title: command,
        kind: 'execute',
        status: 'running',
      });
      await expect(activity).toHaveAttribute('aria-expanded', 'false');
      await expect(main.getByText(command, { exact: true })).toHaveCount(0);
      await openActivity();
      await expect(running).toHaveCount(1);
      await expect(running).toBeVisible();

      if (scenario === 'history completes') {
        history.release();
        await expect(loading).toHaveCount(0);
        await expect(running).toHaveCount(1);
        await expect(running).toBeVisible();
      }
      if (
        scenario === 'tab return' ||
        scenario === 'tab return with live text' ||
        scenario === 'running tool updates'
      ) {
        latestHead = cursor(fixture.items.length);
        await emulateHidden(page, true);
        await expect.poll(() => fixture.streams.size).toBe(0);
        holdStream = true;
        if (scenario === 'tab return')
          fixture.append({
            type: 'tool_updated',
            call_id: 'live-command',
            title: null,
            status: 'completed',
          });
        transcriptThrough = fixture.items.length;
        await emulateHidden(page, false);
        await expect.poll(() => observedHead).toBe(latestHead);
        await expect.poll(() => continuationReads).toBe(2);
        await expect(loading).toBeAttached();
        await expect(header.getByText('Loading activity', { exact: true })).toBeVisible();
        await expect(task).toHaveAccessibleName(/Loading activity/);
        await expect(activity).toHaveCount(0);
        stream.release();
        await expect.poll(() => fixture.streams.size).toBe(1);
        if (scenario === 'tab return') {
          fixture.append({
            type: 'tool_started',
            call_id: 'next-command',
            title: 'Read the result',
            kind: 'execute',
            status: 'running',
          });
          await expect(header.getByText('Working', { exact: true })).toBeVisible();
          await openActivity();
          await expect(activityPanel.getByText(/Read the result - running/)).toBeVisible();
          await expect(running).toHaveCount(0);
        }
        if (scenario === 'tab return with live text') await observeText();
        if (scenario === 'running tool updates') {
          fixture.append({
            type: 'tool_updated',
            call_id: 'live-command',
            title: null,
            status: 'running',
          });
          await expect(header.getByText('Working', { exact: true })).toBeVisible();
          await expect(task).toHaveAccessibleName(/Working/);
          await openActivity();
          await expect(running).toBeVisible();
        }
      }
      if (scenario === 'stream disconnected') {
        holdStream = true;
        fixture.endTails();
        await expect(
          main.getByText('Live updates are reconnecting. Recorded activity is retained.'),
        ).toBeVisible();
        await expect(activity).toHaveCount(0);
        await expect(header.getByText('Loading activity', { exact: true })).toBeVisible();
        await expect(task).toHaveAccessibleName(/Loading activity/);
        stream.release();
        await expect.poll(() => fixture.streams.size).toBe(1);
        await observeText();
      }
      if (scenario === 'history unavailable') {
        history.release();
        await expect(
          main.getByText('Earlier activity could not be loaded. Retrying…'),
        ).toBeVisible();
        await expect(header.getByText('Working', { exact: true })).toBeVisible();
        await expect(task).toHaveAccessibleName(/Working/);
        await expect(running).toHaveCount(1);
        await expect(running).toBeVisible();
      }
      if (scenario === 'turn ends') {
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await expect(loading).toBeAttached();
        await expect(running).toHaveCount(0);
        await expect(activity).toHaveCount(0);
        await expect(header.getByText('Ready', { exact: true })).toBeVisible();
        await expect(task).toHaveAccessibleName(/Turn ended/);
        history.release();
        await expect(loading).toHaveCount(0);
        await expect(running).toHaveCount(0);
      }
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    } finally {
      stream.release();
      history.release();
      await fixture.close(page);
    }
  });
}
