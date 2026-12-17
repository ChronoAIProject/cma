import { expect, test, type Page } from '@playwright/test';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';

const agentId = 'agt_contract';
const original = 'Review the sample release notes.';
const draft = 'Check the new links only.';
const failure = { class: 'upstream_timeout', detail: 'Example turn failure.' };

function readyAfterFailure(fixture: LocalAgentV2, turn?: number) {
  const detail = fixture.boundary.agent;
  fixture.boundary.agent = {
    ...detail,
    status: 'ready',
    sandbox: { ...detail.sandbox, status: 'active' },
    first_message: {
      purpose: 'task',
      state: 'failed',
      queued_at: fixture.started,
      failed_at: fixture.started,
      turn_sequence: turn,
    },
  };
}

const composer = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true });
const send = (page: Page) => page.getByRole('button', { name: 'Send message', exact: true });
const notice = (page: Page, text = 'First task failed') => page.getByText(text, { exact: true });

for (const history of [
  'empty',
  'empty without an assigned turn',
  'slow second page',
  'unavailable second page',
] as const) {
  test(`LOCAL: a ready Agent accepts a new message after a failed first task with ${history}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const hasTurn = history !== 'empty without an assigned turn';
    const failureTitle = hasTurn ? 'First task failed' : 'First message failed';
    readyAfterFailure(fixture, hasTurn ? 1 : undefined);
    if (history === 'slow second page' || history === 'unavailable second page') {
      fixture.append({ type: 'first_message_changed', state: 'queued' });
      fixture.append({ type: 'first_message_changed', state: 'failed' });
      fixture.holdSnapshot = true;
    }
    try {
      await fixture.route(page, baseURL!);
      let failedPage = 0;
      if (history === 'unavailable second page') {
        await page.route('**/api/v2/agents/agt_contract/events/snapshot?*', (route) => {
          if (!new URL(route.request().url()).searchParams.has('page_cursor'))
            return route.fallback();
          failedPage++;
          return route.fulfill({
            status: 503,
            json: {
              error: {
                type: 'server_error',
                code: 'agent_read_unavailable',
                message: 'History unavailable.',
                param: null,
              },
            },
          });
        });
      }
      await page.goto(`/agents/${agentId}`);
      if (history === 'slow second page')
        await expect.poll(() => fixture.snapshotPending).toBe(true);
      if (history === 'unavailable second page')
        await expect.poll(() => failedPage).toBeGreaterThan(0);
      await expect(notice(page, failureTitle)).toBeVisible();
      await composer(page).fill(draft);
      await expect(send(page)).toBeEnabled();
      if (history === 'slow second page') {
        fixture.releaseSnapshot();
      }
      if (history !== 'unavailable second page')
        await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(notice(page, failureTitle)).toBeVisible();
      await expect(composer(page)).toHaveValue(draft);
      expect(fixture.writes).toEqual([]);
      await page.reload();
      await expect(notice(page, failureTitle)).toBeVisible();
      await expect(composer(page)).toHaveValue(draft);
      expect(fixture.writes).toEqual([]);
      await send(page).click();
      await expect.poll(() => fixture.writes.map(({ body }) => body.input)).toEqual([draft]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL: a ready Agent opens while a long failed first turn is still loading', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  const nextDraft = 'Keep this second follow-up.';
  const viewport = info.project.use.viewport || { width: 320, height: 568 };
  await page.setViewportSize(viewport);
  const through = 384 * 32;
  readyAfterFailure(fixture, 1);
  const outcome = { type: 'failed', at: fixture.started, failure };
  const turn = {
    turn_sequence: 1,
    started_at: fixture.started,
    owner_message: original,
    agent_messages: [],
    outcome,
  };
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  let pages = 0;
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/agents/agt_contract/transcript*', async (route) => {
      const query = new URL(route.request().url()).searchParams;
      if (!query.has('limit'))
        return route.fulfill({
          status: 400,
          json: { code: 'transcript_pagination_required', detail: 'Use pages.' },
        });
      const after = Number(query.get('after') ?? 0);
      const limit = Number(query.get('limit'));
      expect(limit).toBe(32);
      pages++;
      if (after === limit) await held;
      const end = Math.min(after + limit, through);
      return route.fulfill({
        json: {
          agent_id: agentId,
          through_seq: through,
          turns: [
            {
              ...turn,
              messages:
                after === 0
                  ? [{ sequence: 2, role: 'user', content: original, appended_at: fixture.started }]
                  : [],
            },
          ],
          ...(end < through ? { next: { turn: 1, after: end, through, limit } } : {}),
        },
      });
    });
    const incarnation = cursor(0).split('.')[1]!;
    await page.route('**/api/v2/agents/agt_contract/events/snapshot?*', (route) => {
      const query = new URL(route.request().url()).searchParams;
      const after = Number(query.get('page_cursor')?.split('.').at(-1) ?? 0);
      const limit = Number(query.get('limit'));
      const end = Math.min(after + limit, through);
      return route.fulfill({
        json: {
          object: 'cma.agent.event_page',
          schema_version: 1,
          agent_id: agentId,
          incarnation,
          through_cursor: cursor(through),
          items: Array.from({ length: end - after }, (_, index) => {
            const sequence = after + index + 1;
            return {
              sequence,
              cursor: cursor(sequence),
              appended_at: fixture.started,
              response_binding: null,
              kind:
                sequence === 1
                  ? { type: 'turn_started', turn_sequence: 1 }
                  : sequence === through
                    ? { type: 'turn_failed', turn_sequence: 1, failure }
                    : null,
            };
          }),
          next_page_cursor: end < through ? `ags1.${incarnation}.${through}.${end}` : null,
        },
      });
    });
    await page.goto(`/agents/${agentId}`);
    await expect.poll(() => pages).toBe(2);
    await expect(notice(page)).toBeVisible();
    await expect(notice(page, 'Check for partial results before retrying.')).toBeVisible();
    await composer(page).fill(draft);
    await expect(send(page)).toBeEnabled();
    const before = await send(page).boundingBox();
    if (!before) throw new Error('Send is missing while history loads');
    expect(before.x).toBeGreaterThanOrEqual(0);
    expect(before.y).toBeGreaterThanOrEqual(0);
    expect(before.x + before.width).toBeLessThanOrEqual(viewport.width);
    expect(before.y + before.height).toBeLessThanOrEqual(viewport.height);
    expect(
      await send(page).evaluate((button) => {
        const box = button.getBoundingClientRect();
        const points = [
          [0.5, 0.5],
          [0.2, 0.2],
          [0.8, 0.2],
          [0.2, 0.8],
          [0.8, 0.8],
        ] as const;
        return points.every(([x, y]) =>
          button.contains(
            document.elementFromPoint(box.left + x * box.width, box.top + y * box.height),
          ),
        );
      }),
    ).toBe(true);
    await expect(composer(page)).toBeFocused();
    expect(fixture.writes).toEqual([]);
    await info.attach('history-pending', {
      body: await page.screenshot({ fullPage: true }),
      contentType: 'image/png',
    });
    await send(page).click();
    await expect.poll(() => fixture.writes.map(({ body }) => body.input)).toEqual([draft]);
    await expect(composer(page)).toHaveValue('');
    await composer(page).fill(nextDraft);
    await expect.poll(() => send(page).boundingBox()).toEqual(before);
    expect(pages).toBe(2);
    release();
    await expect(page.getByText(original, { exact: true })).toBeVisible({ timeout: 20_000 });
    expect(pages).toBe(through / 32);
    await expect(page.getByRole('article', { name: 'Service request timed out' })).toHaveCount(1);
    await expect(notice(page)).toHaveCount(0);
    await expect(composer(page)).toHaveValue(nextDraft);
    await expect(composer(page)).toBeFocused();
    await expect.poll(() => send(page).boundingBox()).toEqual(before);
    await info.attach('history-settled', {
      body: await page.screenshot({ fullPage: true }),
      contentType: 'image/png',
    });
    expect(fixture.writes.map(({ body }) => body.input)).toEqual([draft]);
    expect(fixture.boundary.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    release();
    await fixture.close(page);
  }
});
