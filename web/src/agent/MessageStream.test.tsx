import { act, fireEvent, render, screen, within } from '@testing-library/react';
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

it('keeps messages and approvals in order with tool details behind one disclosure', () => {
  render(<MessageStream conversation={conversation()} onApproval={vi.fn()} />);
  const request = screen.getByText('Find the issue');
  const approval = screen.getByText('Write package');
  const reply = screen.getByText('The issue is fixed');
  expect(request.compareDocumentPosition(approval) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(approval.compareDocumentPosition(reply) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(
    screen.queryByRole('article', { name: 'Tool call: Read package' }),
  ).not.toBeInTheDocument();
  const activity = screen.getByRole('button', { name: 'View activity' });
  expect(activity).toHaveAttribute('aria-expanded', 'false');
  fireEvent.click(activity);
  const dialog = screen.getByRole('dialog', { name: 'Activity' });
  fireEvent.click(within(dialog).getByRole('button', { name: /^Step 1/ }));
  expect(within(dialog).getByText('Read package', { selector: 'pre' })).toBeVisible();
});

it('keeps one activity disclosure and its focus as many commands settle', () => {
  const state = conversation();
  const commands = Array.from({ length: 300 }, (_, index) => ({
    id: `command-${index}`,
    runId: 'run',
    title: `Command ${index}`,
    kind: 'execute',
    status: index === 0 ? 'running' : 'completed',
    order: index + 20,
    output: { text: 'Example command output', truncated: false },
  }));
  const draw = (active: boolean) => (
    <MessageStream
      conversation={{
        ...state,
        activeRunId: active ? 'run' : undefined,
        latestTurnId: 'run',
        approvals: [],
        toolCalls: active
          ? commands
          : [{ ...commands[0]!, status: 'failed' }, ...commands.slice(1)],
      }}
      onApproval={vi.fn()}
      showLiveCommands
    />
  );
  const view = render(draw(true));
  const activity = screen.getByRole('button', { name: 'View activity' });
  expect(activity).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByLabelText('Latest recorded output')).not.toBeInTheDocument();
  expect(screen.queryByRole('article', { name: /^Command / })).not.toBeInTheDocument();
  expect(screen.queryByText('Example command output')).not.toBeInTheDocument();
  activity.focus();
  view.rerender(draw(false));
  const recorded = screen.getByRole('button', { name: 'View activity' });
  expect(recorded).toHaveFocus();
  expect(recorded).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByLabelText('Latest recorded output')).not.toBeInTheDocument();
  expect(screen.queryByRole('article', { name: /^Command / })).not.toBeInTheDocument();
});

it('keeps an inspected row open and focused through turn completion', () => {
  const before = {
    ...conversation(),
    approvals: [],
    toolCalls: [
      { id: 'cmd', runId: 'run', title: 'example command', kind: 'execute', status: 'running' },
    ],
  };
  const draw = (state: typeof before) => (
    <MessageStream conversation={state} onApproval={vi.fn()} />
  );
  const view = render(draw(before));
  fireEvent.click(screen.getByRole('button', { name: 'View activity' }));
  const dialog = screen.getByRole('dialog', { name: 'Activity' });
  const step = within(dialog).getByRole('button', { name: 'Command 1 Running' });
  expect(within(dialog).queryByText('example command')).not.toBeInTheDocument();
  fireEvent.click(step);
  step.focus();
  view.rerender(
    draw({
      ...before,
      activeRunId: undefined,
      toolCalls: [{ ...before.toolCalls[0]!, status: 'failed' }],
    }),
  );
  expect(screen.getByRole('dialog', { name: 'Activity' })).toBe(dialog);
  expect(within(dialog).getByRole('button', { name: 'Command 1 Failed' })).toBe(step);
  expect(step).toHaveFocus();
  expect(within(dialog).getByText('example command', { selector: 'pre' })).toBeVisible();
  fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  expect(screen.getByRole('button', { name: 'View activity' })).toHaveAttribute(
    'aria-expanded',
    'false',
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
