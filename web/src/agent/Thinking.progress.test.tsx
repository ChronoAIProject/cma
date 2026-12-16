import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { cursor } from '../api-client/agent-events-v2/schema';
import type { V2AgentEventItem } from '@cma/client';
import { ActiveThinking } from './ActiveThinking';
import { conversationFromTranscript, foldAgentEvent, foldLiveEvent } from './conversation';
import type { ConversationState } from './model';
import { THINKING_NO_PROGRESS_THRESHOLD_MS as threshold } from './ThinkingProgress';
import { foldV2Frame, foldV2Item } from './transport/projection';

const at = '2026-11-01T00:00:00Z';
const start = () =>
  foldAgentEvent(conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }), {
    seq: 1,
    appendedAt: at,
    kind: { type: 'turn_started', turn_sequence: 1 },
  });
const advance = (milliseconds: number) => act(() => vi.advanceTimersByTime(milliseconds));
const notice = () => screen.queryByText('No new activity seen here');
afterEach(() => vi.useRealTimers());

const incarnation = 'a'.repeat(64);
const clockAt = (offset: number) => new Date(Date.parse(at) + offset).toISOString();

function record(
  state: ConversationState,
  sequence: number,
  offset: number,
  kind: V2AgentEventItem['kind'],
) {
  return foldV2Item(state, {
    sequence,
    cursor: cursor(`ag1.${incarnation}.${sequence}`),
    appended_at: clockAt(offset),
    response_binding: null,
    kind,
  });
}

function delta(
  state: ConversationState,
  after: number,
  kind: 'text_delta' | 'reasoning_summary_delta',
  content: string,
  observedAt?: string,
) {
  return foldV2Frame(
    state,
    {
      type: 'cma.agent.live',
      data: {
        agent_id: 'agent',
        incarnation,
        turn_sequence: 1,
        after_sequence: after,
        message_id: kind,
        kind,
        delta: content,
        observed_at: observedAt,
      },
    },
    'agent',
  );
}

const waiting = 'Waiting for more activity';
const activityLabel = () => screen.getByRole('status');
const fact = (name: string) => screen.getByText(name, { exact: true }).nextElementSibling;

function settledTool(status: string, withReply = true) {
  let state = { ...start(), agentIncarnation: incarnation };
  if (withReply)
    state = { ...state, ...delta(state, 1, 'text_delta', 'Early reply', clockAt(1000)) };
  return record(
    record(state, 2, 2000, {
      type: 'tool_started',
      call_id: 'tool',
      title: 'Read file',
      kind: 'read',
      status: 'running',
    }),
    3,
    3000,
    { type: 'tool_updated', call_id: 'tool', status, title: null },
  );
}

it('shows Working after access is granted until the turn produces fresh activity', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(clockAt(10_000)));
  const approval = {
    approval_id: 'ea_fixture',
    provider: 'nyxid',
    turn_sequence: 1,
  } as const;
  const requested = record(
    {
      ...settledTool('completed', false),
      responseBinding: { responseId: 'resp_fixture', commandId: 'cmd_fixture', turnSequence: 1 },
      externalApprovalProjection: { supported: true, canReview: false },
    },
    4,
    4000,
    {
      ...approval,
      type: 'external_approval_requested',
      revision: 1,
      waiting_since: clockAt(4000),
      deadline_at: clockAt(60_000),
      approve_url: null,
    },
  );
  const granted = record(requested, 5, 5000, {
    ...approval,
    type: 'external_approval_resolved',
    revision: 2,
    resolution: 'approved',
  });
  const view = render(<ActiveThinking conversation={granted} />);
  expect(activityLabel()).toHaveTextContent(/^Working$/);
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(fact('Current phase')).toHaveTextContent(/^Working$/);

  const late = delta(granted, 4, 'text_delta', 'Earlier reply', clockAt(6000));
  view.rerender(<ActiveThinking conversation={late} />);
  expect(activityLabel()).toHaveTextContent(/^Working$/);
  const resumed = delta(late, 5, 'text_delta', ' New reply', clockAt(7000));
  view.rerender(<ActiveThinking conversation={resumed} />);
  expect(activityLabel()).toHaveTextContent('Responding');

  const running = record(resumed, 6, 8000, {
    type: 'tool_started',
    call_id: 'next-tool',
    title: 'Read another file',
    kind: 'read',
    status: 'running',
  });
  view.rerender(<ActiveThinking conversation={running} />);
  expect(activityLabel()).toHaveTextContent('Running a tool');
  const settled = record(running, 7, 9000, {
    type: 'tool_updated',
    call_id: 'next-tool',
    title: null,
    status: 'completed',
  });
  view.rerender(<ActiveThinking conversation={settled} />);
  expect(activityLabel()).toHaveTextContent(waiting);

  const recorded = record(settled, 8, 9500, {
    type: 'message',
    role: 'assistant',
    content: 'Recorded reply',
  });
  view.rerender(<ActiveThinking conversation={recorded} />);
  expect(activityLabel()).toHaveTextContent(/^Working$/);
});

it.each([
  ['completed', true],
  ['failed', true],
  ['cancelled', true],
  ['completed', false],
] as const)('shows waiting after the last tool becomes %s, with reply=%s', (status, withReply) => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(clockAt(3000)));
  const state = settledTool(status, withReply);
  const before = structuredClone(state);
  render(<ActiveThinking conversation={state} />);
  expect(activityLabel()).toHaveTextContent(waiting);
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(fact('Current phase')).toHaveTextContent(waiting);
  expect(fact('Last recorded progress')?.querySelector('time')).toHaveAttribute(
    'datetime',
    clockAt(3000),
  );
  expect(screen.queryByText('No reasoning or tool details recorded yet.')).not.toBeInTheDocument();
  expect(state).toEqual(before);
  expect(state.activeRunId).toBe('1');
  expect(state.turnOutcomes?.['1']).toBeUndefined();
  expect(state.messages.every((message) => !message.finalAnswer)).toBe(true);
});

it('shows waiting on reload and uses only a newer nonblank delta to change phase', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(clockAt(463_000)));
  const settled = settledTool('completed');
  const view = render(<ActiveThinking conversation={settled} />);
  expect(activityLabel()).toHaveTextContent(waiting);
  expect(notice()).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(fact('Last recorded progress')).toHaveTextContent('7 minutes ago');

  const late = delta(settled, 1, 'text_delta', ' delayed', clockAt(462_000));
  const blank = delta(late, 3, 'text_delta', ' ', clockAt(462_000));
  view.rerender(<ActiveThinking conversation={blank} />);
  expect(activityLabel()).toHaveTextContent(waiting);
  expect(fact('Current phase')).toHaveTextContent(waiting);

  const reply = delta(blank, 3, 'text_delta', ' resumed', clockAt(462_000));
  view.rerender(<ActiveThinking conversation={reply} />);
  expect(activityLabel()).toHaveTextContent('Responding');
  expect(fact('Current phase')).toHaveTextContent('Responding');

  const reasoning = delta(reply, 3, 'reasoning_summary_delta', 'New reasoning', clockAt(463_000));
  view.rerender(<ActiveThinking conversation={reasoning} />);
  expect(activityLabel()).toHaveTextContent('Thinking');
  expect(fact('Current phase')).toHaveTextContent('Thinking');
});

it('keeps Responding as reply chunks arrive between elapsed clock ticks', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(clockAt(3000)));
  let state = settledTool('completed');
  const view = render(<ActiveThinking conversation={state} />);
  expect(activityLabel()).toHaveTextContent(waiting);

  for (const chunk of ['New', ' reply', ' continues']) {
    advance(200);
    state = delta(state, 3, 'text_delta', chunk, new Date().toISOString());
    view.rerender(<ActiveThinking conversation={state} />);
    expect(activityLabel()).toHaveTextContent('Responding');
  }
});

it('expires a resumed reply at five minutes on first render and on return to the tab', () => {
  vi.useFakeTimers();
  const resumed = delta(settledTool('completed'), 3, 'text_delta', ' resumed', clockAt(4000));
  vi.setSystemTime(new Date(clockAt(4000 + threshold - 1)));
  const view = render(<ActiveThinking conversation={resumed} />);
  expect(activityLabel()).toHaveTextContent('Responding');
  vi.setSystemTime(new Date(clockAt(4000 + threshold)));
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  expect(activityLabel()).toHaveTextContent(waiting);
  expect(notice()).not.toBeInTheDocument();
  view.unmount();
  render(<ActiveThinking conversation={resumed} />);
  expect(activityLabel()).toHaveTextContent(waiting);
  expect(notice()).not.toBeInTheDocument();
});

it.each([undefined, 'invalid', clockAt(-1000), clockAt(3000), clockAt(5000)])(
  'waits when a legacy delta has no usable evidence after settlement (%s)',
  (timestamp) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(clockAt(4000)));
    const state = foldLiveEvent(
      settledTool('completed'),
      {
        type: 'REASONING_MESSAGE_CONTENT',
        threadId: 'agent',
        runId: '1',
        messageId: 'legacy',
        delta: 'Legacy reasoning',
        timestamp,
      },
      'agent',
    );
    render(<ActiveThinking conversation={state} />);
    expect(activityLabel()).toHaveTextContent(waiting);
    fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
    expect(fact('Last recorded progress')?.querySelector('time')).toHaveAttribute(
      'datetime',
      clockAt(3000),
    );
  },
);

it('preserves a pending tool of unknown status when a concurrent call settles', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(clockAt(5000)));
  const settled = settledTool('completed');
  const pending = record(settled, 4, 4000, {
    type: 'tool_started',
    call_id: 'other-tool',
    title: 'Check handoff',
    kind: 'read',
    status: 'unknown',
  });
  const view = render(<ActiveThinking conversation={pending} />);
  expect(activityLabel()).toHaveTextContent('Running a tool');
  const finalSettlement = record(pending, 5, 5000, {
    type: 'tool_updated',
    call_id: 'other-tool',
    title: null,
    status: 'failed',
  });
  view.rerender(<ActiveThinking conversation={finalSettlement} />);
  expect(activityLabel()).toHaveTextContent(waiting);
});

it('advances elapsed time while text arrives every 100ms and measures silence from the last chunk', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(at));
  const live = { threadId: 'agent', runId: '1', messageId: 'stream' };
  let state = foldLiveEvent(
    start(),
    { ...live, type: 'TEXT_MESSAGE_START', role: 'assistant' },
    'agent',
  );
  const view = render(<ActiveThinking conversation={state} />);
  const appendChunk = () => {
    state = foldLiveEvent(state, { ...live, type: 'TEXT_MESSAGE_CONTENT', delta: 'a' }, 'agent');
    view.rerender(<ActiveThinking conversation={state} />);
  };

  for (let index = 0; index < 200; index++) {
    advance(100);
    appendChunk();
  }

  expect(state.messages.at(-1)?.content).toBe('a'.repeat(200));
  expect(state.activeRunId).toBe('1');
  expect(state.turnOutcomes?.['1']).toBeUndefined();
  expect(view.container.querySelector('.thinking__elapsed')).toHaveTextContent('20s');
  expect(notice()).not.toBeInTheDocument();

  advance(threshold - 1);
  expect(notice()).not.toBeInTheDocument();
  advance(1);
  expect(notice()?.parentElement).toHaveTextContent('No new activity seen here for 5m');
  appendChunk();
  expect(notice()).not.toBeInTheDocument();
  expect(screen.getByRole('status')).toHaveTextContent('Responding');
  expect(view.container.querySelector('.thinking__elapsed')).toHaveTextContent('5m 20s');
});

it('shows the phase and recorded progress without treating reconnects as activity', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-01T00:02:33Z'));
  const phaseStarted = '2026-11-01T00:01:00Z';
  const toolOutput = '2026-11-01T00:02:00Z';
  const control = (name: string) => screen.getByText(name).nextElementSibling;
  let state = start();
  const view = render(<ActiveThinking conversation={state} />);
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(control('Current phase')).toHaveTextContent('Waiting for a response');
  expect(control('Phase started')?.querySelector('time')).toHaveAttribute('datetime', at);
  expect(control('Last recorded progress')).toHaveTextContent('Unavailable');

  state = foldAgentEvent(state, {
    seq: 2,
    appendedAt: phaseStarted,
    kind: { type: 'tool_call_started', call_id: 'tool', title: 'Read file', status: 'running' },
  });
  view.rerender(<ActiveThinking conversation={state} />);
  expect(control('Current phase')).toHaveTextContent('Running a tool');
  expect(control('Oldest active tool')?.querySelector('time')).toHaveAttribute(
    'datetime',
    phaseStarted,
  );

  state = foldAgentEvent(state, {
    seq: 3,
    appendedAt: toolOutput,
    kind: {
      type: 'tool_output_reported',
      call_id: 'tool',
      output: { text: 'data', truncated: false },
    },
  });
  view.rerender(<ActiveThinking conversation={{ ...state, agentCursor: 'reconnected' }} />);
  expect(control('Oldest active tool')?.querySelector('time')).toHaveAttribute(
    'datetime',
    phaseStarted,
  );
  expect(control('Last recorded progress')?.querySelector('time')).toHaveAttribute(
    'datetime',
    toolOutput,
  );
});

it('reports prolonged observed silence without changing accepted work or its tools', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(at));
  const state = {
    ...start(),
    toolCalls: [{ id: 'long-tool', runId: '1', title: 'Long task', status: 'running' }],
  };
  const before = structuredClone(state);
  render(<ActiveThinking conversation={state} />);
  advance(21_000);
  expect(screen.queryByText('21s')).not.toBeInTheDocument();
  expect(notice()).not.toBeInTheDocument();
  advance(threshold - 21_001);
  expect(notice()).not.toBeInTheDocument();
  advance(1);
  expect(notice()?.parentElement).toHaveTextContent('No new activity seen here for 5m');
  expect(screen.queryByText('Running a tool')).not.toBeInTheDocument();
  advance(60_000);
  expect(notice()?.parentElement).toHaveTextContent('for 6m');
  expect(state).toEqual(before);
  expect(state.activeRunId).toBe('1');
  expect(state.turnOutcomes?.['1']).toBeUndefined();
});

const toolAt = (id: string, startedAt?: string, runId = '1') => ({
  id,
  runId,
  title: id,
  status: 'running',
  startedAt,
});

it.each([false, true])(
  'times the oldest pending tool through settlement and replay (reversed=%s)',
  (reversed) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-11-01T00:02:33Z'));
    const older = toolAt('Older tool', '2026-11-01T00:02:15Z');
    const newer = toolAt('Newer tool', '2026-11-01T00:02:26Z');
    const previous = toolAt('Previous tool', at, '0');
    const state = start();
    const pending = reversed ? [newer, older] : [older, newer];
    const view = render(
      <ActiveThinking conversation={{ ...state, toolCalls: [previous, ...pending] }} />,
    );
    const toggle = screen.getByRole('button', { name: 'View activity' });
    toggle.focus();
    fireEvent.click(toggle);
    expect(screen.getByRole('status')).toHaveTextContent('Running 2 tools');
    expect(screen.getByText('Current phase').nextElementSibling).toHaveTextContent(
      'Running 2 tools',
    );
    expect(view.container.querySelector('.thinking__elapsed')).toHaveTextContent('18s');
    expect(screen.getAllByRole('listitem')).toHaveLength(2);

    const toolCalls = [previous, { ...older, status: 'completed' }, newer];
    view.rerender(<ActiveThinking conversation={{ ...state, toolCalls }} />);
    view.rerender(
      <ActiveThinking conversation={{ ...state, toolCalls, agentCursor: 'replayed' }} />,
    );
    expect(toggle).toHaveFocus();
    expect(screen.getByRole('status')).toHaveTextContent('Running a tool');
    expect(screen.getByText('Current phase').nextElementSibling).toHaveTextContent(
      'Running a tool',
    );
    expect(view.container.querySelector('.thinking__elapsed')).toHaveTextContent('7s');
    expect(screen.getAllByRole('listitem')).toHaveLength(1);
  },
);

it.each([
  ['missing', undefined],
  ['invalid', '2026-11-31T00:00:00Z'],
  ['future', '2026-11-01T00:02:33.000001Z'],
  ['before the turn', '2026-10-31T23:59:59Z'],
])('omits the tool clock when one pending start is %s', (_case, startedAt) => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-01T00:02:33Z'));
  const state = start();
  const toolCalls = [
    toolAt('Known start', '2026-11-01T00:02:15Z'),
    toolAt('Other start', startedAt),
  ];
  const view = render(<ActiveThinking conversation={{ ...state, toolCalls }} />);
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(screen.getByRole('status')).toHaveTextContent('Running 2 tools');
  expect(view.container.querySelector('.thinking__elapsed')).toBeNull();
  expect(screen.getByText('Oldest active tool').nextElementSibling).toHaveTextContent(
    'Unavailable',
  );
});

it.each(['reply', 'reasoning', 'tool', 'plan'])(
  'resets on new %s activity but not equivalent snapshots or observation-only changes',
  (kind) => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(at));
    let state: ConversationState = start();
    const view = render(<ActiveThinking conversation={state} />);
    advance(threshold);
    expect(notice()).toBeInTheDocument();
    state =
      kind === 'reasoning'
        ? foldLiveEvent(
            state,
            {
              type: 'REASONING_MESSAGE_CONTENT',
              threadId: 'agent',
              runId: '1',
              messageId: 'thought',
              delta: 'New thought',
            },
            'agent',
          )
        : foldAgentEvent(state, {
            seq: 2,
            appendedAt: at,
            kind:
              kind === 'reply'
                ? { type: 'agent_message', content: 'New reply' }
                : kind === 'tool'
                  ? {
                      type: 'tool_call_started',
                      call_id: 'tool',
                      title: 'Read file',
                      status: 'running',
                    }
                  : { type: 'plan_set', entries: [{ title: 'Read files', status: 'in_progress' }] },
          });
    view.rerender(<ActiveThinking conversation={state} />);
    expect(notice()).not.toBeInTheDocument();
    advance(threshold - 60_000);
    view.rerender(
      <ActiveThinking conversation={{ ...structuredClone(state), agentCursor: 'reconnected' }} />,
    );
    advance(60_000);
    expect(notice()?.parentElement).toHaveTextContent('for 5m');
  },
);

it('starts a new observation window on navigation or a new turn and disappears at terminal', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-01T00:35:00Z'));
  let state = start();
  const view = render(<ActiveThinking conversation={state} />);
  expect(notice()).not.toBeInTheDocument();
  advance(threshold);
  expect(notice()).toBeInTheDocument();
  state = foldAgentEvent(state, {
    seq: 2,
    appendedAt: at,
    kind: { type: 'turn_started', turn_sequence: 2 },
  });
  view.rerender(<ActiveThinking conversation={state} />);
  expect(notice()).not.toBeInTheDocument();
  advance(threshold);
  expect(notice()).toBeInTheDocument();
  view.unmount();
  const reloaded = render(<ActiveThinking conversation={state} />);
  expect(notice()).not.toBeInTheDocument();
  vi.setSystemTime(Date.now() + threshold);
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  expect(notice()).toBeInTheDocument();
  state = foldAgentEvent(state, {
    seq: 3,
    appendedAt: at,
    kind: { type: 'turn_completed', turn_sequence: 2 },
  });
  reloaded.rerender(<ActiveThinking conversation={state} />);
  advance(200);
  expect(notice()).not.toBeInTheDocument();
});
