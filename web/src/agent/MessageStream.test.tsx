import { act, fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { conversationFromTranscript, foldLiveEvent } from './conversation';
import { MessageStream } from './MessageStream';
import { AgentViewPositions } from './viewPosition';

function conversation() {
  const events = [
    { type: 'RUN_STARTED' },
    { type: 'TEXT_MESSAGE_START', messageId: 'owner', role: 'user' },
    { type: 'TEXT_MESSAGE_CONTENT', messageId: 'owner', delta: 'Find the issue' },
    { type: 'REASONING_MESSAGE_CONTENT', messageId: 'thinking', delta: 'Inspect dependencies' },
    { type: 'TOOL_CALL_START', toolCallId: 'tool', toolCallName: 'Read package' },
    {
      type: 'STATE_DELTA',
      delta: [
        {
          op: 'add',
          path: '/pendingApprovals/approval',
          value: { id: 'approval', reason: 'Write package' },
        },
      ],
    },
    { type: 'TEXT_MESSAGE_START', messageId: 'assistant', role: 'assistant' },
    { type: 'TEXT_MESSAGE_CONTENT', messageId: 'assistant', delta: 'The issue is fixed' },
    { type: 'TOOL_CALL_END', toolCallId: 'tool' },
  ];
  return events.reduce(
    (state, event) => foldLiveEvent(state, { ...event, runId: 'run', threadId: 'agent' }, 'agent'),
    conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] }),
  );
}

it('restores the reader position for a revisited Agent instead of jumping to its newest message', () => {
  const positions = new AgentViewPositions();
  const viewPosition = positions.forAgent('one')!;
  const draw = () => (
    <MessageStream conversation={conversation()} onApproval={vi.fn()} viewPosition={viewPosition} />
  );
  const first = render(draw());
  const scroller = first.container.querySelector<HTMLElement>('.agent-surface__conversation')!;
  Object.defineProperties(scroller, {
    scrollHeight: { value: 2000 },
    clientHeight: { value: 400 },
  });
  scroller.scrollTop = 1600;
  fireEvent.scroll(scroller);
  scroller.scrollTop = 300;
  fireEvent.scroll(scroller);
  first.unmount();
  expect(positions.forAgent('two')).toEqual({ top: 0, pinned: true });
  expect(positions.forAgent('one')).toBe(viewPosition);
  const second = render(draw());
  expect(second.container.querySelector('.agent-surface__conversation')!.scrollTop).toBe(300);
});

it('preserves the saved reading position through a programmatic preview scroll', () => {
  const persist = vi.fn();
  const position = { top: 700, pinned: false, persist };
  const draw = (historyLoading: boolean) => (
    <MessageStream
      conversation={conversation()}
      onApproval={vi.fn()}
      viewPosition={position}
      historyLoading={historyLoading}
    />
  );
  const { container, rerender } = render(draw(true));
  const scroller = container.querySelector('.agent-surface__conversation');
  if (!(scroller instanceof HTMLElement)) throw new Error('Missing conversation scroller');
  Object.defineProperties(scroller, {
    scrollHeight: { value: 1600 },
    clientHeight: { value: 400 },
  });
  fireEvent.scroll(scroller);
  expect(position.top).toBe(700);
  expect(persist).not.toHaveBeenCalled();

  scroller.scrollTop = 140;
  fireEvent.scroll(scroller);
  expect(position.top).toBe(700);
  expect(persist).not.toHaveBeenCalled();
  rerender(draw(false));
  expect(scroller.scrollTop).toBe(700);
  expect(position).toMatchObject({ top: 700, pinned: false });
});

it('renders messages and Agent activity in their original stream order', () => {
  render(<MessageStream conversation={conversation()} onApproval={vi.fn()} />);
  for (const toggle of screen.getAllByRole('button', { name: 'Read package Duration unavailable' }))
    fireEvent.click(toggle);
  expect(screen.queryByRole('button', { name: 'View activity' })).not.toBeInTheDocument();
  const ordered = ['Find the issue', 'Write package', 'The issue is fixed', 'Read package'].map(
    (name) =>
      name === 'Read package'
        ? screen.getByRole('article', { name: 'Tool call: Read package' })
        : screen.getByText(name),
  );
  ordered
    .slice(1)
    .forEach((element, index) =>
      expect(
        ordered[index]!.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy(),
    );
});

it('follows new content only while the reader stays at the end', () => {
  let resize: (() => void) | undefined;
  const disconnect = vi.fn();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resize = callback;
      }
      observe() {}
      disconnect = disconnect;
    },
  );
  try {
    const draw = () => <MessageStream conversation={conversation()} onApproval={vi.fn()} />;
    const { rerender, unmount, container } = render(draw());
    const scroller = container.querySelector<HTMLElement>('.agent-surface__conversation')!;
    let height = 1000;
    Object.defineProperties(scroller, {
      scrollHeight: { get: () => height },
      clientHeight: { value: 400 },
    });
    act(() => resize?.());
    expect(scroller.scrollTop).toBe(1000);
    height = 1200;
    fireEvent.scroll(scroller);
    act(() => resize?.());
    expect(scroller.scrollTop).toBe(1200);
    scroller.scrollTop = 0;
    act(() => resize?.());
    expect(scroller.scrollTop).toBe(0);
    fireEvent.scroll(scroller);
    rerender(draw());
    act(() => resize?.());
    expect(scroller.scrollTop).toBe(0);
    scroller.scrollTop = 800;
    fireEvent.scroll(scroller);
    height = 1400;
    rerender(draw());
    expect(scroller.scrollTop).toBe(1400);
    unmount();
    expect(disconnect).toHaveBeenCalledOnce();
  } finally {
    vi.unstubAllGlobals();
  }
});
