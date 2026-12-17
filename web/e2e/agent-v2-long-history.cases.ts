import { setTimeout as delay } from 'node:timers/promises';
import { expect, test, type Route } from '@playwright/test';
import { binding, cursor, LocalAgentV2 } from './agent-v2.fixture';

const agent = 'agt_contract';
const through = 10_016;
const failure = { class: 'upstream_timeout', detail: 'Example turn failure.' };
const latest = 'The second saved reply before stopping.';
const completed = 'The earlier task completed.';
const readFailure = {
  error: {
    type: 'server_error',
    code: 'agent_read_unavailable',
    message: 'This read is temporarily unavailable.',
    param: null,
  },
};

function savedHistory(fixture: LocalAgentV2) {
  const at = fixture.started;
  const messages = (sequence: number, role: 'user' | 'assistant', content: string) => ({
    sequence,
    role,
    content,
    appended_at: at,
  });
  const turns = [
    {
      turn_sequence: 8,
      messages: [messages(9, 'user', 'Try the first task.')],
      outcome: { type: 'failed', at, failure },
    },
    {
      turn_sequence: 12,
      messages: [messages(13, 'user', 'Try a second task.'), messages(14, 'assistant', completed)],
      outcome: { type: 'completed', at },
    },
    {
      turn_sequence: through - 14,
      messages: [
        messages(through - 13, 'user', 'Run the next task.'),
        messages(through - 12, 'assistant', 'The first saved reply before stopping.'),
        messages(through - 3, 'assistant', latest),
      ],
      outcome: { type: 'interrupted', at },
    },
  ];
  const kinds = new Map<number, Record<string, unknown>>();
  for (const turn of turns) {
    kinds.set(turn.turn_sequence, { type: 'turn_started', turn_sequence: turn.turn_sequence });
    for (const message of turn.messages)
      kinds.set(message.sequence, {
        type: 'message',
        role: message.role,
        content: message.content,
      });
  }
  kinds.set(10, { type: 'turn_failed', turn_sequence: 8, failure });
  kinds.set(15, { type: 'turn_completed', turn_sequence: 12 });
  for (let tool = 0; tool < 8; tool++)
    kinds.set(through - 11 + tool, {
      type: 'tool_started',
      call_id: `tool_${tool}`,
      title: `Example tool ${tool + 1}`,
      kind: 'execute',
      status: 'running',
    });
  kinds.set(through - 2, { type: 'turn_cancelled', turn_sequence: through - 14 });
  kinds.set(through - 1, { type: 'status_changed', from: 'working', to: 'ready' });
  return {
    kinds,
    turns: turns.map((turn) => ({
      ...turn,
      started_at: at,
      owner_message: turn.messages[0]!.content,
      agent_messages: turn.messages
        .filter((message) => message.role === 'assistant')
        .map((message) => message.content),
    })),
  };
}

for (const heldRead of ['transcript', 'event replay'] as const) {
  const faults =
    heldRead === 'transcript'
      ? ['none']
      : ['transcript', 'middle page', 'authorization', 'rate limited'];
  for (const fault of faults) {
    test(`LOCAL shows saved replies after an interruption while ${heldRead} waits (${fault})`, async ({
      page,
      baseURL,
    }, info) => {
      test.setTimeout(45_000);
      const fixture = new LocalAgentV2();
      fixture.streamKeepAliveMs = 15_000;
      fixture.boundary.agent = {
        ...fixture.boundary.agent,
        updated_at: fixture.started,
        status: 'ready',
        sandbox: { ...fixture.boundary.agent.sandbox, status: 'active' },
        first_message: {
          purpose: 'task',
          state: 'failed',
          queued_at: fixture.started,
          failed_at: fixture.started,
          turn_sequence: 8,
        },
      };
      const { kinds, turns } = savedHistory(fixture);
      const incarnation = cursor(0).split('.')[1]!;
      let release!: () => void;
      const held = new Promise<void>((resolve) => {
        release = resolve;
      });
      let waiting = false;
      let injected = false;
      let sessionRefused = false;
      let authArmed = false;
      const snapshots: number[] = [];
      const transcriptReads: (string | null)[] = [];
      const heldResponse = async (route: Route, json: unknown) => {
        waiting = true;
        await held;
        return route.fulfill({ json });
      };
      try {
        await fixture.route(page, baseURL!);
        await page.route('**/auth/session', (route) => {
          if (
            (fault !== 'authorization' && fault !== 'rate limited') ||
            !authArmed ||
            sessionRefused
          )
            return route.fallback();
          sessionRefused = true;
          if (fault === 'authorization') injected = true;
          if (fault === 'rate limited')
            return route.fulfill({ status: 429, headers: { 'Retry-After': '1' }, json: {} });
          return route.fulfill({
            status: 503,
            headers: { 'Retry-After': '1' },
            json: {
              code: 'identity_unavailable',
              detail: 'Sign-in verification unavailable.',
              retryable: true,
            },
          });
        });
        await page.route(`**/api/v1/agents/${agent}/transcript*`, (route) => {
          const search = new URL(route.request().url()).searchParams;
          const after = search.get('after');
          transcriptReads.push(after);
          if (fault === 'transcript' && !injected) {
            injected = true;
            return route.fulfill({ status: 503, json: readFailure });
          }
          if (heldRead === 'event replay')
            return route.fulfill({ json: { agent_id: agent, through_seq: through, turns } });
          if (!search.has('limit')) {
            return route.fulfill({
              status: 400,
              json: { code: 'transcript_pagination_required', detail: 'Use pages.' },
            });
          }
          const position = Number(after ?? 0);
          const lastPage = 343 * 29;
          const transcriptThrough = through;
          const next = { turn: 8, after: position + 29, through: transcriptThrough, limit: 32 };
          const json = {
            agent_id: agent,
            through_seq: transcriptThrough,
            turns: position === 0 ? turns.slice(0, 2) : position === lastPage ? turns.slice(2) : [],
            ...(position === lastPage ? {} : { next }),
          };
          return position === lastPage ? heldResponse(route, json) : route.fulfill({ json });
        });
        await page.route(`**/api/v2/agents/${agent}/events/head*`, (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.event_head',
              schema_version: 1,
              agent_id: agent,
              incarnation,
              through_cursor: cursor(through),
              active_turn: null,
            },
          }),
        );
        await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
          const query = new URL(route.request().url()).searchParams;
          const after = Number(query.get('page_cursor')?.split('.').at(-1) ?? 0);
          expect(query.get('limit')).toBe('200');
          snapshots.push(after);
          await delay(40);
          if (
            (fault === 'middle page' || fault === 'rate limited') &&
            after === 4800 &&
            !injected
          ) {
            injected = true;
            if (fault === 'rate limited')
              return route.fulfill({
                status: 429,
                headers: { 'Retry-After': '1' },
                json: readFailure,
              });
            return route.fulfill({ status: 503, json: readFailure });
          }
          if (fault === 'rate limited' && after === 4800) authArmed = true;
          if (fault === 'authorization' && after === 4800 && !injected) authArmed = true;
          const end = Math.min(after + 200, through);
          const json = {
            object: 'cma.agent.event_page',
            schema_version: 1,
            agent_id: agent,
            incarnation,
            through_cursor: cursor(through),
            items: Array.from({ length: end - after }, (_, index) => {
              const sequence = after + index + 1;
              const kind = kinds.get(sequence) ?? null;
              return {
                sequence,
                cursor: cursor(sequence),
                appended_at: fixture.started,
                response_binding:
                  kind?.type === 'turn_started' && sequence === through - 14
                    ? { ...binding, turn_sequence: sequence }
                    : null,
                kind,
              };
            }),
            next_page_cursor: end === through ? null : `ags1.${incarnation}.${through}.${end}`,
          };
          return heldRead === 'event replay' && end === through
            ? heldResponse(route, json)
            : route.fulfill({ json });
        });

        await page.addInitScript((reply) => {
          let seen = false;
          const observe = () => {
            const visible = document
              .querySelector('[data-active-conversation]')
              ?.textContent?.includes(reply);
            if (seen && !visible) document.documentElement.dataset.savedReplyDisappeared = 'true';
            if (visible) seen = true;
          };
          new MutationObserver(observe).observe(document, {
            childList: true,
            subtree: true,
            characterData: true,
          });
        }, latest);
        await page.goto(`/agents/${agent}`);
        await expect.poll(() => waiting, { timeout: 25_000 }).toBe(true);
        await expect(page.getByText(latest, { exact: true })).toBeVisible({ timeout: 20_000 });
        await expect(page.getByText(completed, { exact: true })).toBeVisible();
        await expect(page.getByText('First task failed', { exact: true })).toHaveCount(0);
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
        await expect(
          page.locator('[data-agent-toolbar]').getByText('Ready', { exact: true }),
        ).toBeVisible();
        const task = page
          .getByRole('tree', { name: 'Personal Agents' })
          .getByRole('treeitem', { name: /Ready/ });
        await expect(task).toBeVisible();
        expect(injected).toBe(fault !== 'none');
        expect(sessionRefused).toBe(fault === 'authorization' || fault === 'rate limited');
        expect(snapshots).toHaveLength(
          fault === 'middle page' || fault === 'rate limited' ? 52 : 51,
        );
        expect(snapshots.filter((after) => after === 0)).toHaveLength(1);
        if (fault === 'middle page' || fault === 'rate limited')
          expect(snapshots.filter((after) => after === 4800)).toHaveLength(2);
        expect(transcriptReads).toHaveLength(
          heldRead === 'transcript' ? 345 : fault === 'transcript' ? 2 : 1,
        );
        await info.attach('opening', {
          body: await page.screenshot({ fullPage: true }),
          contentType: 'image/png',
        });
        release();
        await expect(page.getByText('Loading conversation activity.', { exact: true })).toHaveCount(
          0,
          { timeout: 15_000 },
        );
        await expect(page.getByText(latest, { exact: true })).toHaveCount(1);
        await expect(page.getByText(completed, { exact: true })).toHaveCount(1);
        expect(await page.locator('html').getAttribute('data-saved-reply-disappeared')).toBeNull();
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        release();
        await fixture.close(page);
      }
    });
  }
}
