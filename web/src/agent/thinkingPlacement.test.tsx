import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ActiveThinking } from './ActiveThinking';
import { conversationFromTranscript, foldLiveEvent, type ConversationState } from './conversation';
import { observeAnimations } from '../test/animations';

let motion: ReturnType<typeof observeAnimations>;
beforeEach(() => {
  motion = observeAnimations();
});
afterEach(() => {
  motion.restore();
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const active = () => ({
  ...conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
  activeRunId: '1',
});

it('keeps one status and disclosure mounted through reply growth and tool transitions without moving them', () => {
  let state: ConversationState = {
    ...active(),
    activeRunStartedAt: new Date(Date.now() - 5000).toISOString(),
  };
  const { container, rerender } = render(<ActiveThinking conversation={state} />);
  const row = container.querySelector<HTMLElement>('.active-thinking')!;
  const clock = row.querySelector('.thinking__elapsed')!;
  const status = screen.getByRole('status');
  const toggle = screen.getByRole('button', { name: 'View activity' });
  expect(clock.compareDocumentPosition(toggle)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(toggle.compareDocumentPosition(status)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  toggle.focus();
  Object.defineProperty(row, 'offsetTop', { value: 140 });
  for (const event of [
    { type: 'REASONING_MESSAGE_CONTENT', messageId: 'idea', delta: 'Reading' },
    { type: 'TOOL_CALL_START', toolCallId: 'read', toolCallName: 'Read' },
    { type: 'TEXT_MESSAGE_CONTENT', messageId: 'reply', delta: 'Found it', 'cma:live': true },
    { type: 'TOOL_CALL_END', toolCallId: 'read' },
  ]) {
    state = foldLiveEvent(state, { ...event, runId: '1', threadId: 'agent' }, 'agent');
    rerender(<ActiveThinking conversation={state} />);
    expect(screen.getByRole('status')).toBe(status);
    expect(toggle).toHaveFocus();
    expect(row).toHaveAttribute('data-presence', 'visible');
    expect(motion.records).toHaveLength(0);
  }
  expect(status).toHaveTextContent('Waiting for more activity');
});

it('releases interaction immediately and removes the collapsed exit instead of leaving a spacer', () => {
  vi.useFakeTimers();
  const { container, rerender } = render(<ActiveThinking conversation={active()} />);
  rerender(
    <ActiveThinking
      conversation={conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] })}
    />,
  );
  expect(screen.queryByRole('button', { name: 'View activity' })).not.toBeInTheDocument();
  expect(container.querySelector('.active-thinking')).toHaveAttribute('inert');
  act(() => vi.advanceTimersByTime(200));
  expect(container.querySelector('.active-thinking')).toBeNull();
});

it('removes the status immediately with reduced motion and never replays exit status', () => {
  vi.useFakeTimers();
  act(() => motion.reduce(true));
  const { container, rerender } = render(<ActiveThinking conversation={active()} />);
  const finished = conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] });
  rerender(<ActiveThinking conversation={finished} />);
  expect(container.querySelector('.active-thinking')).toBeNull();
  act(() => motion.reduce(false));
  rerender(<ActiveThinking conversation={finished} />);
  expect(container.querySelector('.active-thinking')).toBeNull();
});

it('shows optimistic stopping feedback without claiming a terminal turn', () => {
  const { rerender } = render(<ActiveThinking conversation={active()} status="stopping" />);
  expect(screen.getByText('Stopping…')).toBeVisible();
  expect(screen.queryByText(/Response interrupted/)).not.toBeInTheDocument();

  const interrupted = {
    ...conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
    latestTurnId: '1',
    turnOutcomes: { '1': 'interrupted' as const },
  };
  rerender(<ActiveThinking conversation={interrupted} status="stopping" />);
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  expect(screen.queryByText('Stopping…')).not.toBeInTheDocument();
});
