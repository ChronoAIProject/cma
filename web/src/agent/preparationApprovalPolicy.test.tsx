import { render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import fixture from '../test/externalApprovalProjection.fixture.json';
import { AGENT_DETAIL } from '../test/agent';
import { openLive } from './live/openLive.fixture';
import type { ConversationState } from './model';
import { MessageStream } from './MessageStream';
import { harness, cursor } from './transport/controller.fixture';
import { pendingApproval } from './transport/controls.fixture';
import { deferred } from './transport/load.test.fixture';
import { foldV2Item, foldV2Frame } from './transport/projection';
import { v2AgentEvent } from '../api-client/agent-events-v2/types';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
const raw = { ...fixture.waiting_snapshot, agent_id: 'agt_1' };
const headers = fixture.response_headers;

async function setup(initiallySupported = true) {
  const h = harness();
  // No SSE handshake is available to repair the published policy in these cases.
  vi.spyOn(h.sdk.agentEventsV2, 'events').mockReturnValue(new Promise(() => {}));
  const starting = { ...AGENT_DETAIL, status: 'starting' as const, firstMessage: undefined };
  const readAgent = vi.spyOn(h.client, 'readAgent').mockResolvedValue(starting);
  h.snapshot.mockResolvedValueOnce(
    Response.json(
      initiallySupported
        ? raw
        : {
            ...raw,
            items: raw.items.slice(0, 8),
            through_cursor: cursor(8),
          },
      { headers: initiallySupported ? headers : {} },
    ),
  );
  const { live, ready, close } = openLive(h.client);
  await advance();
  const { conversation, v2 } = ready();
  const original = v2!.journal.retainControl(pendingApproval());
  const pending = deferred<Response>();
  h.snapshot.mockReset().mockReturnValueOnce(pending.promise);
  readAgent.mockResolvedValue({ ...starting, status: 'ready' });
  await advance(1100);
  expect(h.snapshot).toHaveBeenCalledOnce();
  const complete = async (responseHeaders: HeadersInit = headers) => {
    pending.resolve(Response.json(raw, { headers: responseHeaders }));
    await advance();
    const state = ready();
    expect(state.detail.status).toBe('ready');
    close();
    expect(state.v2?.journal.readControl()).toEqual(original);
    expect(h.post).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
    expect(h.client.runAgent).not.toHaveBeenCalled();
    return state;
  };
  const show = (next: ConversationState) =>
    live.update((state) => (state.status === 'ready' ? { ...state, conversation: next } : state));
  return { ...h, conversation, complete, show, pending, ready, close };
}

it.each([
  ['read-only action', { ...headers, 'CMA-External-Approval-Action': 'none' }],
  [
    'rotated review origin',
    { ...headers, 'CMA-Approval-Review-Origin': 'https://replacement.example.test' },
  ],
  ['missing review origin', { 'Preference-Applied': 'cma-external-approval-v1' }],
] as const)(
  'removes old link authority when preparation refresh has %s and an unchanged cursor',
  async (_, nextHeaders) => {
    const h = await setup();
    const view = render(<MessageStream conversation={h.conversation} onApproval={vi.fn()} />);
    expect(screen.getByRole('link', { name: 'Review and approve' })).toBeVisible();
    const refreshed = await h.complete(nextHeaders);
    view.rerender(<MessageStream conversation={refreshed.conversation} onApproval={vi.fn()} />);
    expect(refreshed.conversation.cursor).toBe(h.conversation.cursor);
    expect(screen.getByRole('heading', { name: 'Waiting for your approval' })).toBeVisible();
    expect(screen.queryByRole('link', { name: 'Review and approve' })).toBeNull();
  },
);

it('uses fresh support before folding the first external receipt onto an older unsupported view', async () => {
  const h = await setup(false);
  const refreshed = await h.complete();
  render(<MessageStream conversation={refreshed.conversation} onApproval={vi.fn()} />);
  expect(screen.getByRole('link', { name: 'Review and approve' })).toHaveAttribute(
    'href',
    fixture.live_requested.data.kind.approve_url,
  );
  expect(refreshed.conversation.responseBinding).toEqual({
    commandId: 'cmd_approval_fixture',
    responseId: 'resp_approval_fixture',
    turnSequence: 3,
  });
});

it('retains a newer terminal observed while the preparation snapshot was pending', async () => {
  const h = await setup();
  const ended = foldV2Item(h.conversation, v2AgentEvent(fixture.live_terminal.data, true));
  h.show(ended);
  const refreshed = await h.complete({ ...headers, 'CMA-External-Approval-Action': 'none' });
  render(<MessageStream conversation={refreshed.conversation} onApproval={vi.fn()} />);
  expect(refreshed.conversation.cursor).toBe(10);
  expect(refreshed.conversation.activeRunId).toBeUndefined();
  expect(refreshed.conversation.turnOutcomes?.['3']).toBe('failed');
  expect(screen.getByText('Send a new message if you still need the action.')).toBeVisible();
  expect(screen.getByText('Synthetic retained partial output.')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Review and approve' })).toBeNull();
});

it('retains uncommitted live output at the same cursor while replacing policy', async () => {
  const h = await setup();
  const live = foldV2Frame(
    h.conversation,
    {
      type: 'cma.agent.live',
      data: {
        agent_id: 'agt_1',
        incarnation: raw.incarnation,
        turn_sequence: 3,
        after_sequence: 9,
        message_id: 'new_partial',
        kind: 'text_delta',
        delta: 'New live output',
      },
    },
    'agt_1',
  );
  h.show(live);
  const refreshed = await h.complete({ ...headers, 'CMA-External-Approval-Action': 'none' });
  expect(refreshed.conversation.messages).toEqual(live.messages);
  expect(
    refreshed.conversation.messages.some(
      (message) => message.liveOnly && message.content === 'New live output',
    ),
  ).toBe(true);
  expect(refreshed.conversation.externalApprovalReviewPolicy).toBeUndefined();
});

it('withdraws the review link when the rules change between two pages of the refresh', async () => {
  const h = await setup();
  const first = { ...raw, items: raw.items.slice(0, 4) };
  h.snapshot.mockResolvedValueOnce(
    Response.json(
      { ...raw, items: raw.items.slice(4) },
      { headers: { ...headers, 'CMA-External-Approval-Action': 'none' } },
    ),
  );
  h.pending.resolve(
    Response.json({ ...first, next_page_cursor: `ags1.${raw.incarnation}.9.4` }, { headers }),
  );
  await advance();
  expect(h.snapshot).toHaveBeenCalledTimes(2);
  render(<MessageStream conversation={h.ready().conversation} onApproval={vi.fn()} />);
  expect(screen.getByRole('heading', { name: 'Waiting for your approval' })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Review and approve' })).toBeNull();
  h.close();
});
