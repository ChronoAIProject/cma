import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { agentClient } from '../test/agent';
import { MessageFooter, MessageTimestamp } from './MessageFooter';
import { useMessageFeedback } from './useMessageFeedback';
import type { CmaWebClient, MessageFeedback, MessageVote } from '../api/client';

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('keeps a semantic timestamp and refreshes relative labels at their boundaries', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-05T00:00:59Z'));
  const view = render(<MessageTimestamp at="2026-11-05T00:00:00Z" />);
  const time = screen.getByText('just now');
  expect(time.tagName).toBe('TIME');
  expect(time).toHaveAttribute('datetime', '2026-11-05T00:00:00Z');
  expect(time).toHaveAttribute('aria-live', 'off');
  await act(() => vi.advanceTimersByTimeAsync(1000));
  expect(time).toHaveTextContent('1 minute ago');
  await act(() => vi.advanceTimersByTimeAsync(240000));
  expect(time).toHaveTextContent('5 minutes ago');
  vi.setSystemTime(new Date('2026-11-05T03:00:00Z'));
  await act(async () => window.dispatchEvent(new Event('focus')));
  expect(time).toHaveTextContent('3 hours ago');
  vi.setSystemTime(new Date('2026-11-07T00:00:00Z'));
  await act(async () => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
  expect(time).toHaveTextContent('2 days ago');
  view.rerender(<MessageTimestamp at="invalid" />);
  expect(view.container.querySelector('time')).toBeNull();
  view.rerender(<MessageTimestamp />);
  expect(view.container).toBeEmptyDOMElement();
});

it('places the three persistent action icons before time and omits obsolete footer details', () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-11-05T00:05:00Z'));
  const { container } = render(
    <MessageFooter id="event:1" canVote committed content="Answer" at="2026-11-05T00:00:00Z" />,
  );
  const footer = container.querySelector('footer')!;
  expect(
    within(footer)
      .getAllByRole('button')
      .map((button) => button.getAttribute('aria-label')),
  ).toEqual(['Copy content', 'Helpful', 'Needs improvement']);
  const actions = footer.querySelector('.message-footer__actions')!;
  expect(actions.nextElementSibling?.tagName).toBe('TIME');
  expect(actions.nextElementSibling).toHaveTextContent('5 minutes ago');
  expect(footer).not.toHaveTextContent(
    /SGT|Worked for|input tokens|output tokens|View plan|Watch replay/,
  );
  expect(within(footer).getByRole('button', { name: 'Helpful' })).toBeDisabled();
});

it('copies actual content, acknowledges success, and handles clipboard failure without changing text', async () => {
  const actor = userEvent.setup();
  const copy = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
  render(
    <article className="message">
      <MessageFooter id="live" canVote content={'**Exact**\nmessage'} committed={false} />
    </article>,
  );
  const button = screen.getByRole('button', { name: 'Copy content' });
  button.focus();
  expect(button).toHaveFocus();
  await actor.click(button);
  expect(copy).toHaveBeenCalledWith('**Exact**\nmessage');
  expect(screen.getByRole('status')).toHaveTextContent('Copied');
  expect(screen.getByRole('button', { name: 'Helpful' })).toBeDisabled();
  copy.mockRejectedValueOnce(new Error('Permission denied'));
  await actor.click(button);
  expect(screen.getByRole('status')).toHaveTextContent('Copy failed.');
});

function FeedbackMessages({
  owner = 'owner',
  enabled = true,
  cursor,
}: {
  readonly owner?: string;
  readonly enabled?: boolean;
  readonly cursor?: number;
}) {
  const feedback = useMessageFeedback('agent', owner, enabled, cursor);
  return (
    <>
      {['event:12', 'event:16'].map((id) => (
        <article key={id} aria-label={id} className="message">
          <MessageFooter
            id={id}
            canVote
            at="2026-10-20T00:00:00Z"
            content={id}
            committed
            feedback={feedback}
          />
        </article>
      ))}
    </>
  );
}
function wrapped(client: CmaWebClient, owner = 'owner', enabled = true, cursor?: number) {
  return (
    <CmaClientProvider client={client}>
      <FeedbackMessages owner={owner} enabled={enabled} cursor={cursor} />
    </CmaClientProvider>
  );
}

it('persists exact-message votes, switches/toggles them, and restores votes on remount without starting work', async () => {
  const stored = new Map<string, MessageVote>([['event:12', 'up']]);
  const set = vi.fn(async (_agent: string, message_id: string, vote: MessageVote) => {
    stored.set(message_id, vote);
    return { message_id, vote };
  });
  const client = agentClient({
    readMessageFeedback: async () =>
      [...stored].map(([message_id, vote]) => ({ message_id, vote })),
    setMessageFeedback: set,
    runAgent: vi.fn(),
  });
  const view = render(wrapped(client));
  const first = within(screen.getByRole('article', { name: 'event:12' }));
  const second = within(screen.getByRole('article', { name: 'event:16' }));
  await waitFor(() =>
    expect(first.getByRole('button', { name: 'Helpful' })).toHaveAttribute('aria-pressed', 'true'),
  );
  await userEvent.click(first.getByRole('button', { name: 'Needs improvement' }));
  expect(set).toHaveBeenLastCalledWith(
    'agent',
    'event:12',
    'down',
    expect.objectContaining({ signal: expect.any(AbortSignal) }),
  );
  expect(first.getByRole('button', { name: 'Helpful' })).toHaveAttribute('aria-pressed', 'false');
  expect(first.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  expect(second.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'false',
  );
  await userEvent.click(first.getByRole('button', { name: 'Needs improvement' }));
  expect(set).toHaveBeenLastCalledWith('agent', 'event:12', null, expect.anything());
  await userEvent.click(second.getByRole('button', { name: 'Helpful' }));
  view.unmount();
  render(wrapped(client));
  await waitFor(() =>
    expect(
      within(screen.getByRole('article', { name: 'event:16' })).getByRole('button', {
        name: 'Helpful',
      }),
    ).toHaveAttribute('aria-pressed', 'true'),
  );
  expect(client.runAgent).not.toHaveBeenCalled();
});

it('retains the confirmed vote after failure and retries the same requested value independently', async () => {
  const set = vi
    .fn()
    .mockRejectedValueOnce(new Error('Unavailable'))
    .mockResolvedValue({ message_id: 'event:12', vote: 'down' });
  const client = agentClient({
    readMessageFeedback: async () => [{ message_id: 'event:12', vote: 'up' }],
    setMessageFeedback: set,
  });
  render(wrapped(client));
  const first = within(screen.getByRole('article', { name: 'event:12' }));
  await waitFor(() =>
    expect(first.getByRole('button', { name: 'Needs improvement' })).toBeEnabled(),
  );
  await userEvent.click(first.getByRole('button', { name: 'Needs improvement' }));
  expect(first.getByRole('button', { name: 'Helpful' })).toHaveAttribute('aria-pressed', 'true');
  expect(first.getByRole('status')).toHaveTextContent('Unavailable');
  expect(
    within(screen.getByRole('article', { name: 'event:16' })).queryByRole('status'),
  ).toBeNull();
  await userEvent.click(first.getByRole('button', { name: 'Retry vote' }));
  expect(set.mock.calls[1]?.slice(0, 3)).toEqual(set.mock.calls[0]?.slice(0, 3));
  expect(first.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
});

it('aborts old-account writes, hides old votes immediately, and refuses feedback on read-only views', async () => {
  let finish!: (value: MessageFeedback) => void;
  const set = vi.fn().mockImplementation(
    () =>
      new Promise<MessageFeedback>((resolve) => {
        finish = resolve;
      }),
  );
  const read = vi
    .fn()
    .mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }])
    .mockResolvedValue([]);
  const client = agentClient({ readMessageFeedback: read, setMessageFeedback: set });
  const view = render(wrapped(client));
  const first = within(screen.getByRole('article', { name: 'event:12' }));
  await waitFor(() =>
    expect(first.getByRole('button', { name: 'Needs improvement' })).toBeEnabled(),
  );
  await userEvent.click(first.getByRole('button', { name: 'Needs improvement' }));
  view.rerender(wrapped(client, 'other'));
  expect(first.getByRole('button', { name: 'Helpful' })).toHaveAttribute('aria-pressed', 'false');
  expect(set.mock.calls[0]?.[3].signal.aborted).toBe(true);
  await act(async () => finish({ message_id: 'event:12', vote: 'down' }));
  expect(first.getByRole('button', { name: 'Needs improvement' })).toHaveAttribute(
    'aria-pressed',
    'false',
  );
  view.rerender(wrapped(client, 'other', false));
  expect(first.getByRole('button', { name: 'Helpful' })).toBeDisabled();
  expect(first.getByRole('button', { name: 'Copy content' })).toBeEnabled();
});

it('coalesces foreground events and waits for an active vote write before refreshing', async () => {
  const read = vi.fn().mockResolvedValueOnce([]);
  let finishRead!: (value: MessageFeedback[]) => void;
  read.mockImplementation(
    () =>
      new Promise<MessageFeedback[]>((resolve) => {
        finishRead = resolve;
      }),
  );
  let finishWrite!: (value: MessageFeedback) => void;
  const set = vi.fn(
    () =>
      new Promise<MessageFeedback>((resolve) => {
        finishWrite = resolve;
      }),
  );
  render(wrapped(agentClient({ readMessageFeedback: read, setMessageFeedback: set })));
  const button = (id: string) =>
    within(screen.getByRole('article', { name: id })).getByRole('button', { name: 'Helpful' });
  await waitFor(() => expect(button('event:12')).toBeEnabled());
  await userEvent.click(button('event:12'));
  expect(set).toHaveBeenCalledTimes(1);

  fireEvent(window, new Event('focus'));
  fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  expect(read).toHaveBeenCalledTimes(1);
  expect(button('event:16')).toBeDisabled();
  await act(async () => finishWrite({ message_id: 'event:12', vote: 'up' }));
  expect(read).toHaveBeenCalledTimes(2);
  fireEvent(window, new Event('focus'));
  expect(read).toHaveBeenCalledTimes(2);
  expect(button('event:12')).toHaveAttribute('aria-pressed', 'true');
  expect(button('event:12')).toBeDisabled();

  await act(async () => finishRead([{ message_id: 'event:12', vote: 'up' }]));
  expect(button('event:12')).toBeEnabled();
  expect(button('event:12')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByRole('status', { name: 'Vote status' })).toHaveTextContent('Vote recorded');
});

it('requires a successful refresh before another vote after a foreground read fails', async () => {
  const read = vi
    .fn()
    .mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }])
    .mockRejectedValueOnce(new ApiError(503, 'Could not refresh votes'))
    .mockResolvedValue([]);
  const set = vi.fn();
  render(wrapped(agentClient({ readMessageFeedback: read, setMessageFeedback: set })));
  const first = within(screen.getByRole('article', { name: 'event:12' }));
  const helpful = first.getByRole('button', { name: 'Helpful' });
  await waitFor(() => expect(helpful).toHaveAttribute('aria-pressed', 'true'));

  fireEvent(window, new Event('focus'));
  expect(
    await first.findByText(
      'Message feedback could not be confirmed. Retry to check or save your vote.',
    ),
  ).toBeVisible();
  expect(helpful).toBeDisabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
  await userEvent.click(helpful);
  expect(set).not.toHaveBeenCalled();
  await userEvent.click(first.getByRole('button', { name: 'Retry feedback' }));
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'false');
});

it.each([
  [401, 'Message feedback is unavailable for this account.'],
  [403, 'Message feedback is unavailable for this account.'],
  [404, 'Message feedback could not be confirmed. Retry to check or save your vote.'],
] as const)('clears the previous vote after a %i refresh response', async (status, message) => {
  const read = vi
    .fn()
    .mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }])
    .mockRejectedValueOnce(new ApiError(status, 'Could not refresh votes'));
  render(wrapped(agentClient({ readMessageFeedback: read, setMessageFeedback: vi.fn() })));
  const first = within(screen.getByRole('article', { name: 'event:12' }));
  const helpful = first.getByRole('button', { name: 'Helpful' });
  await waitFor(() => expect(helpful).toHaveAttribute('aria-pressed', 'true'));

  fireEvent(window, new Event('focus'));
  expect(await first.findByText(message)).toBeVisible();
  expect(helpful).toBeDisabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'false');
});

function foregroundRefreshFixture() {
  let visibility: DocumentVisibilityState = 'visible';
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visibility);
  let finishOldRead!: (items: MessageFeedback[]) => void;
  const read = vi
    .fn<NonNullable<CmaWebClient['readMessageFeedback']>>()
    .mockResolvedValueOnce([])
    .mockImplementationOnce(
      () =>
        new Promise<MessageFeedback[]>((resolve) => {
          finishOldRead = resolve;
        }),
    )
    .mockResolvedValue([]);
  const set = vi.fn(async (_agent: string, message_id: string, vote: MessageVote) => ({
    message_id,
    vote,
  }));
  const client = agentClient({ readMessageFeedback: read, setMessageFeedback: set });
  const view = render(wrapped(client));
  const footer = within(screen.getByRole('article', { name: 'event:12' }));
  return {
    client,
    view,
    footer,
    helpful: footer.getByRole('button', { name: 'Helpful' }),
    read,
    set,
    async startOldRead() {
      await waitFor(() => expect(footer.getByRole('button', { name: 'Helpful' })).toBeEnabled());
      fireEvent.focus(window);
      expect(read).toHaveBeenCalledTimes(2);
    },
    returnToForeground() {
      visibility = 'hidden';
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
      visibility = 'visible';
      fireEvent(document, new Event('visibilitychange', { bubbles: true }));
      fireEvent.focus(window);
      fireEvent.focus(window);
      expect(read).toHaveBeenCalledTimes(2);
    },
    finishOldRead: () => act(async () => finishOldRead([])),
  };
}

it('keeps voting disabled until a sequential foreground refresh observes the other session’s vote', async () => {
  const { helpful, read, set, startOldRead, returnToForeground, finishOldRead } =
    foregroundRefreshFixture();
  let finishFreshRead!: (items: MessageFeedback[]) => void;
  read.mockImplementation(
    () =>
      new Promise<MessageFeedback[]>((resolve) => {
        finishFreshRead = resolve;
      }),
  );
  await startOldRead();
  returnToForeground();
  await finishOldRead();

  expect(helpful).toBeDisabled();
  expect(read).toHaveBeenCalledTimes(3);
  await userEvent.click(helpful);
  expect(set).not.toHaveBeenCalled();
  await act(async () => finishFreshRead([{ message_id: 'event:12', vote: 'up' }]));
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
  await userEvent.click(helpful);
  expect(set).toHaveBeenLastCalledWith('agent', 'event:12', null, expect.anything());
  expect(read).toHaveBeenCalledTimes(3);
});

it('offers a retry if the queued foreground refresh fails after the window regains focus', async () => {
  const { helpful, footer, read, startOldRead, finishOldRead } = foregroundRefreshFixture();
  read
    .mockRejectedValueOnce(new Error('Could not refresh votes'))
    .mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }]);
  await startOldRead();
  fireEvent.blur(window);
  fireEvent.focus(window);
  expect(read).toHaveBeenCalledTimes(2);
  await finishOldRead();
  expect(await footer.findByText('Could not refresh votes')).toBeVisible();
  expect(helpful).toBeDisabled();
  await userEvent.click(footer.getByRole('button', { name: 'Retry feedback' }));
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
  expect(read).toHaveBeenCalledTimes(4);
});

it('discards the queued foreground refresh when the viewer changes', async () => {
  const { client, view, helpful, read, startOldRead, returnToForeground, finishOldRead } =
    foregroundRefreshFixture();
  await startOldRead();
  returnToForeground();
  read.mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }]);
  view.rerender(wrapped(client, 'other'));
  expect(read.mock.calls[1]?.[1]?.signal?.aborted).toBe(true);
  await waitFor(() => expect(helpful).toHaveAttribute('aria-pressed', 'true'));
  await finishOldRead();
  expect(read).toHaveBeenCalledTimes(3);
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
});

it('rejects a read overtaken by durable events and coalesces the events into one fresh read', async () => {
  let finishStale!: (items: MessageFeedback[]) => void;
  let finishFresh!: (items: MessageFeedback[]) => void;
  const read = vi
    .fn<NonNullable<CmaWebClient['readMessageFeedback']>>()
    .mockResolvedValueOnce([{ message_id: 'event:12', vote: 'up' }])
    .mockImplementationOnce(() => new Promise((resolve) => (finishStale = resolve)))
    .mockImplementationOnce(() => new Promise((resolve) => (finishFresh = resolve)));
  const client = agentClient({ readMessageFeedback: read, setMessageFeedback: vi.fn() });
  const ui = (cursor: number) => wrapped(client, 'owner', true, cursor);
  const { rerender } = render(ui(20));
  const helpful = within(screen.getByRole('article', { name: 'event:12' })).getByRole('button', {
    name: 'Helpful',
  });
  await waitFor(() => expect(helpful).toBeEnabled());
  rerender(ui(20));
  expect(read).toHaveBeenCalledTimes(1);
  rerender(ui(21));
  rerender(ui(22));
  rerender(ui(23));
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => finishStale([]));
  expect(read).toHaveBeenCalledTimes(3);
  expect(helpful).toBeDisabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
  await act(async () => finishFresh([]));
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'false');
});

it('keeps a pending vote alive while a conversation update waits to refresh', async () => {
  const read = vi
    .fn()
    .mockResolvedValueOnce([])
    .mockResolvedValue([{ message_id: 'event:12', vote: 'up' }]);
  let finishWrite!: (feedback: MessageFeedback) => void;
  const set = vi.fn<NonNullable<CmaWebClient['setMessageFeedback']>>(
    () => new Promise((resolve) => (finishWrite = resolve)),
  );
  const client = agentClient({ readMessageFeedback: read, setMessageFeedback: set });
  const { rerender } = render(wrapped(client, 'owner', true, 20));
  const helpful = within(screen.getByRole('article', { name: 'event:12' })).getByRole('button', {
    name: 'Helpful',
  });
  await waitFor(() => expect(helpful).toBeEnabled());
  await userEvent.click(helpful);
  rerender(wrapped(client, 'owner', true, 21));
  rerender(wrapped(client, 'owner', true, 22));
  expect(set).toHaveBeenCalledTimes(1);
  expect(set.mock.calls[0]?.[3]?.signal?.aborted).toBe(false);
  expect(read).toHaveBeenCalledTimes(1);
  expect(helpful).toBeDisabled();
  await act(async () => finishWrite({ message_id: 'event:12', vote: 'up' }));
  expect(read).toHaveBeenCalledTimes(2);
  expect(helpful).toBeEnabled();
  expect(helpful).toHaveAttribute('aria-pressed', 'true');
});
