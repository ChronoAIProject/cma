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

function savedHistory(fixture: LocalAgentV2, through: number) {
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
      const { kinds, turns } = savedHistory(fixture, through);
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
        await expect(page.getByText(/^Loading (more )?messages…$/)).toHaveCount(0, {
          timeout: 15_000,
        });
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

test('LOCAL reopens a used Agent while paginated history is still loading', async ({
  page,
  baseURL,
}) => {
  test.setTimeout(60_000);
  const fixture = new LocalAgentV2();
  fixture.streamKeepAliveMs = 15_000;
  const { boundary } = fixture;
  const through = 11_061;
  const other = {
    ...boundary.agent,
    id: 'agt_next',
    title: 'Another Agent',
    first_message: undefined,
    worktree: { ...boundary.agent.worktree, id: 'wkt_next' },
  };
  boundary.otherAgents = [other];
  boundary.agent = {
    ...boundary.agent,
    title: 'Saved conversation',
    status: 'ready',
    sandbox: { ...boundary.agent.sandbox, status: 'active' },
    first_message: {
      purpose: 'task',
      state: 'write_confirmed',
      queued_at: fixture.started,
      turn_sequence: 8,
    },
  };
  const row = boundary.workspace.agents[0]!;
  boundary.workspace = {
    ...boundary.workspace,
    agents: [
      { ...row, status: 'ready', title: boundary.agent.title },
      { ...row, id: other.id, title: other.title, worktree_id: other.worktree.id },
    ],
  };

  const { kinds, turns } = savedHistory(fixture, through);
  const incarnation = cursor(0).split('.')[1]!;
  const draft = 'Keep this follow-up across navigation.';
  const pages = new Set<number>();
  const delayedPage = 250 * 32;
  const delayedPageRequests: string[] = [];
  let transcriptStarts = 0;
  let transcriptStartsAtRefusal = 0;
  let refused = false;
  let resumed = false;
  let releaseReopen!: () => void;
  const reopenGate = new Promise<void>((resolve) => {
    releaseReopen = resolve;
  });
  let holdSnapshot!: () => void;
  const snapshotGate = new Promise<void>((resolve) => {
    holdSnapshot = resolve;
  });
  let finishTranscript!: () => void;
  const transcriptGate = new Promise<void>((resolve) => {
    finishTranscript = resolve;
  });
  try {
    await fixture.route(page, baseURL!);
    await page.route(`**/api/v2/agents/${other.id}/**`, (route) =>
      route.fulfill({ status: 404, json: { code: 'not_found', detail: 'Optional read.' } }),
    );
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
      const search = new URL(route.request().url()).searchParams;
      const after = Number(search.get('page_cursor')?.split('.').at(-1) ?? 0);
      if (!refused) {
        refused = true;
        return route.fulfill({ status: 503, json: readFailure });
      }
      if (resumed && after === 0) await reopenGate;
      const end = Math.min(after + 200, through);
      if (end === through) await snapshotGate;
      return route.fulfill({
        json: {
          object: 'cma.agent.event_page',
          schema_version: 1,
          agent_id: agent,
          incarnation,
          through_cursor: cursor(through),
          items: Array.from({ length: end - after }, (_, index) => {
            const sequence = after + index + 1;
            return {
              sequence,
              cursor: cursor(sequence),
              appended_at: fixture.started,
              response_binding: null,
              kind: kinds.get(sequence) ?? null,
            };
          }),
          next_page_cursor: end === through ? null : `ags1.${incarnation}.${through}.${end}`,
        },
      });
    });
    await page.route(`**/api/v1/agents/${agent}/transcript*`, async (route) => {
      const search = new URL(route.request().url()).searchParams;
      if (!search.has('limit')) {
        transcriptStarts++;
        return route.fulfill({
          status: 400,
          json: { code: 'transcript_pagination_required', detail: 'Use pages.' },
        });
      }
      expect(search.get('limit')).toBe('32');
      const after = Number(search.get('after') ?? 0);
      if (after === delayedPage) {
        delayedPageRequests.push(search.toString());
        if (delayedPageRequests.length === 1) {
          transcriptStartsAtRefusal = transcriptStarts;
          return route.fulfill({
            status: 429,
            headers: { 'Retry-After': '1' },
            json: readFailure,
          });
        }
      }
      const end = Math.min(after + 32, through);
      if (after > 0) expect(search.get('through')).toBe(String(through));
      pages.add(after);
      if ((!resumed && after === 194 * 32) || end === through) await transcriptGate;
      return route.fulfill({
        json: {
          agent_id: agent,
          through_seq: through,
          turns: turns.filter((turn) => turn.turn_sequence > after && turn.turn_sequence <= end),
          ...(end === through ? {} : { next: { turn: 8, after: end, through, limit: 32 } }),
        },
      });
    });

    await page.goto(`/agents/${agent}`);
    await expect.poll(() => pages.size, { timeout: 30_000 }).toBe(195);
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    await expect(page.getByText(completed, { exact: true })).toBeVisible();
    await expect(page.getByText(latest, { exact: true })).toHaveCount(0);
    await expect(page.getByText('Loading more messages…', { exact: true })).toBeVisible();
    await field.fill(draft);
    await expect(send).toBeEnabled();

    const agents = page.getByRole('tree', { name: 'Personal Agents' });
    await agents.getByRole('link', { name: /Another Agent/ }).click();
    await expect(page).toHaveURL(/\/agents\/agt_next$/);
    resumed = true;
    await agents.getByRole('link', { name: /Saved conversation/ }).click();
    await expect(page).toHaveURL(new RegExp(`/agents/${agent}$`));
    await expect(field).toHaveValue(draft);
    await expect(send).toBeEnabled();
    await expect(page.getByText(completed, { exact: true })).toBeVisible();
    await expect(page.getByText('Loading more messages…', { exact: true })).toBeVisible();

    releaseReopen();
    holdSnapshot();
    await expect(page.getByText(latest, { exact: true })).toBeVisible({ timeout: 20_000 });
    finishTranscript();
    await expect(page.getByText(/^Loading (more )?messages…$/)).toHaveCount(0, {
      timeout: 20_000,
    });
    await expect(page.getByText(latest, { exact: true })).toHaveCount(1);
    await expect(field).toHaveValue(draft);
    await expect(send).toBeEnabled();
    expect(refused).toBe(true);
    expect(pages.size).toBe(Math.ceil(through / 32));
    expect(transcriptStartsAtRefusal).toBeGreaterThanOrEqual(2);
    expect(transcriptStarts).toBe(transcriptStartsAtRefusal);
    expect(delayedPageRequests).toHaveLength(2);
    expect(delayedPageRequests[1]).toBe(delayedPageRequests[0]);
    expect(fixture.writes).toEqual([]);
    expect(boundary.writes).toEqual([]);
    await send.click();
    await expect.poll(() => fixture.writes.map(({ body }) => body.input)).toEqual([draft]);
  } finally {
    releaseReopen();
    holdSnapshot();
    finishTranscript();
    await fixture.close(page);
  }
});

for (const state of ['queued', 'recovery_required', 'dispatch_fenced'] as const) {
  test(`LOCAL protects a ${state} first task without a matching recorded result`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.boundary.agent = {
      ...fixture.boundary.agent,
      status: 'ready',
      first_message: {
        purpose: 'task',
        state,
        queued_at: fixture.started,
        ...(state === 'queued' ? {} : { turn_sequence: 1 }),
        ...(state === 'recovery_required' ? { failed_at: fixture.started } : {}),
      },
    };
    // A later result cannot settle an uncertain original attempt.
    if (state !== 'queued') {
      fixture.append({ type: 'first_message_changed', state });
      fixture.append({ type: 'turn_started', turn_sequence: 2 });
      fixture.append({ type: 'message', role: 'assistant', content: 'A separate saved result.' });
      fixture.append({ type: 'turn_completed', turn_sequence: 2 });
    }
    try {
      await fixture.route(page, baseURL!);
      await page.goto(`/agents/${agent}`);
      if (state !== 'queued')
        await expect(page.getByText('A separate saved result.')).toBeVisible();
      const field = page.getByRole('textbox', {
        name: state === 'queued' ? 'Follow-up message' : 'Message',
        exact: true,
      });
      await field.fill('Keep this unsent draft.');
      await expect(
        page.getByRole('button', {
          name: state === 'queued' ? 'Send' : 'Send message',
          exact: true,
        }),
      ).toBeDisabled();
      await field.press('Control+Enter');
      await expect(field).toHaveValue('Keep this unsent draft.');
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL keeps Stop available for the verified first turn while follow-ups are locked', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    status: 'working',
    first_message: {
      purpose: 'task',
      state: 'dispatch_fenced',
      queued_at: fixture.started,
      turn_sequence: 1,
    },
  };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'assistant', content: 'Recorded partial reply.' });
  try {
    await fixture.route(page, baseURL!);
    await page.goto(`/agents/${agent}`);
    const stop = page.getByRole('button', { name: 'Stop response', exact: true });
    await expect(stop).toBeEnabled();
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    await field.fill('Keep this follow-up.');
    await expect(page.getByRole('button', { name: /^(Send|Queue) message$/ })).toBeDisabled();
    await field.press('Control+Enter');
    await stop.click();
    await expect
      .poll(() => fixture.writes.map(({ path, body }) => ({ path, body })))
      .toEqual([
        {
          path: `/api/v2/agents/${agent}/responses/resp_1/controls`,
          body: expect.objectContaining({ command: { type: 'cancel' }, turn_sequence: 1 }),
        },
      ]);
    await expect(field).toHaveValue('Keep this follow-up.');
    expect(fixture.boundary.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL retries both history reads from preparation without repeating the first task', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    status: 'ready',
    first_message: {
      purpose: 'task',
      state: 'queued',
      queued_at: fixture.started,
    },
  };
  let allowReads = false;
  let transcripts = 0;
  let snapshots = 0;
  try {
    await fixture.route(page, baseURL!);
    await page.route(`**/api/v1/agents/${agent}/transcript*`, (route) => {
      transcripts++;
      return allowReads
        ? route.fulfill({ json: { agent_id: agent, through_seq: 0, turns: [] } })
        : route.fulfill({ status: 503, json: readFailure });
    });
    await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, (route) => {
      snapshots++;
      return allowReads ? route.fallback() : route.fulfill({ status: 503, json: readFailure });
    });
    await page.goto(`/agents/${agent}`);
    const field = page.getByRole('textbox', { name: 'Follow-up message', exact: true });
    const send = page.getByRole('button', { name: 'Send', exact: true });
    await field.fill('Keep this draft after the history retry.');
    await expect(page.getByText('Conversation updates interrupted.', { exact: false })).toBeVisible(
      { timeout: 12_000 },
    );
    expect(transcripts).toBe(3);
    expect(snapshots).toBe(3);
    await expect(send).toBeDisabled();
    allowReads = true;
    await page.getByRole('button', { name: 'Try again', exact: true }).click();
    await expect(page.getByText('Conversation updates interrupted.', { exact: false })).toHaveCount(
      0,
    );
    expect(transcripts).toBe(4);
    expect(snapshots).toBe(4);
    await expect(field).toHaveValue('Keep this draft after the history retry.');
    await expect(send).toBeDisabled();
    expect(fixture.writes).toEqual([]);
    expect(fixture.boundary.writes).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL retains a saved reply when the live head returns before the replacement transcript', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  const { turns } = savedHistory(fixture, through);
  let returning = false;
  let releaseHead!: () => void;
  let releaseHistory!: () => void;
  const headGate = new Promise<void>((resolve) => {
    releaseHead = resolve;
  });
  const historyGate = new Promise<void>((resolve) => {
    releaseHistory = resolve;
  });
  try {
    await fixture.route(page, baseURL!);
    await page.route(`**/api/v1/agents/${agent}/transcript*`, async (route) => {
      if (returning) await historyGate;
      return route.fulfill({ json: { agent_id: agent, through_seq: through, turns } });
    });
    await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
      await historyGate;
      return route.fallback();
    });
    await page.route(`**/api/v2/agents/${agent}/events/head*`, async (route) => {
      if (!returning) return route.fulfill({ status: 503, json: readFailure });
      await headGate;
      return route.fulfill({
        json: {
          object: 'cma.agent.event_head',
          schema_version: 1,
          agent_id: agent,
          incarnation: cursor(0).split('.')[1],
          through_cursor: cursor(through),
          active_turn: null,
        },
      });
    });
    await page.goto(`/agents/${agent}`);
    const reply = page.getByText(latest, { exact: true });
    await expect(reply).toBeVisible();
    await page.getByRole('link', { name: 'CMA home', exact: true }).click();
    await expect(page).toHaveURL(new URL('/agent-manager', baseURL!).href);
    returning = true;
    await page.goBack();
    await expect(reply).toBeVisible();
    await page.getByRole('textbox', { name: 'Message', exact: true }).fill('Keep this note.');
    releaseHead();
    await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
    await expect(reply).toBeVisible();
    expect(fixture.writes).toEqual([]);
    expect(fixture.boundary.writes).toEqual([]);
  } finally {
    releaseHead();
    releaseHistory();
    await fixture.close(page);
  }
});
