import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ActiveThinking } from './ActiveThinking';
import { conversationFromTranscript, foldAgentEvent, foldLiveEvent } from './conversation';
import { hasVisibleTurnProgress } from './ThinkingProgress';

const at = '2026-01-01T00:00:00.000Z';
const waiting = () =>
  foldAgentEvent(conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }), {
    seq: 1,
    appendedAt: at,
    kind: { type: 'turn_started', turn_sequence: 1 },
  });
afterEach(() => vi.useRealTimers());

it('shows elapsed time without claiming an old turn stalled before this page opened', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-01-01T01:23:32Z'));
  const state = waiting();
  const before = structuredClone(state);
  const view = render(<ActiveThinking conversation={state} />);
  expect(screen.getByText('Working')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  expect(screen.getByText('1h 23m')).toHaveAttribute('aria-live', 'off');
  fireEvent.click(screen.getByRole('button', { name: 'Close' }));
  expect(view.container.querySelector('time')).toBeNull();
  expect(document.body).not.toHaveTextContent(/still waiting|approval|timed out|has ended|stuck/i);
  act(() => vi.advanceTimersByTime(600_000));
  view.rerender(
    <ActiveThinking conversation={{ ...structuredClone(state), agentCursor: 'reconnected' }} />,
  );
  expect(screen.getByText('No new activity seen here')).toBeVisible();
  expect(screen.getByText('for 10m')).toBeVisible();
  view.unmount();
  render(<ActiveThinking conversation={state} />);
  expect(screen.getByText('Working')).toBeVisible();
  expect(screen.queryByText('No new activity seen here')).toBeNull();
  expect(state).toEqual(before);
});

it.each([undefined, 'invalid'])(
  'does not manufacture a missing start time %#',
  (activeRunStartedAt) => {
    render(<ActiveThinking conversation={{ ...waiting(), activeRunStartedAt }} />);
    expect(screen.getByText('Working')).toBeVisible();
    fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
    expect(screen.queryByText('Elapsed')).not.toBeInTheDocument();
  },
);

it.each(['reply', 'reasoning', 'tool', 'plan'] as const)(
  'uses observed %s activity instead of the empty waiting presentation',
  (kind) => {
    const initial = waiting();
    const state =
      kind === 'reasoning'
        ? foldLiveEvent(
            initial,
            {
              type: 'REASONING_MESSAGE_CONTENT',
              threadId: 'agent',
              runId: '1',
              messageId: 'reason',
              delta: 'Checking the file',
            },
            'agent',
          )
        : foldAgentEvent(initial, {
            seq: 2,
            appendedAt: at,
            kind:
              kind === 'reply'
                ? { type: 'agent_message', content: 'Checking the file' }
                : kind === 'tool'
                  ? {
                      type: 'tool_call_started',
                      call_id: 'tool',
                      title: 'Read file',
                      status: 'running',
                    }
                  : { type: 'plan_set', entries: [{ title: 'Read file', status: 'in_progress' }] },
          });
    expect(hasVisibleTurnProgress(state)).toBe(true);
    render(<ActiveThinking conversation={state} />);
    const phase = {
      reasoning: 'Thinking',
      tool: 'Running a tool',
      reply: 'Working',
      plan: 'Working',
    }[kind];
    expect(screen.getByRole('status')).toHaveTextContent(phase);
  },
);

it('does not borrow another turn activity or count an empty live fragment as progress', () => {
  const state = {
    ...waiting(),
    messages: [
      {
        id: 'old',
        runId: 'old',
        role: 'assistant' as const,
        content: 'Earlier answer',
        status: 'complete' as const,
      },
      {
        id: 'empty',
        runId: '1',
        role: 'assistant' as const,
        content: '',
        status: 'streaming' as const,
        liveOnly: true,
      },
    ],
  };
  expect(hasVisibleTurnProgress(state)).toBe(false);
});

it.each(['turn_failed', 'turn_completed', 'turn_interrupted'])(
  'removes waiting only after committed %s',
  (type) => {
    const state = foldAgentEvent(waiting(), {
      seq: 2,
      appendedAt: at,
      kind: { type, turn_sequence: 1, failure: { class: 'agent_turn_timeout', detail: '' } },
    });
    render(<ActiveThinking conversation={state} />);
    expect(screen.queryByRole('button', { name: 'View activity' })).toBeNull();
  },
);
