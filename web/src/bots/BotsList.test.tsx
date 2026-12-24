import { renderWithQueryClient as render } from '../test/query';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ApiError } from '@cma/client';
import { expect, it, vi } from 'vitest';
import { BotsList } from './BotsList';
import { bot, botClient, BotReads } from './fixtures.test-support';

it('lists states and provider levels, pages explicitly, and opens canonical details', async () => {
  const list = vi
    .fn()
    .mockResolvedValueOnce({ items: [bot], next_after: 'cursor-two' })
    .mockResolvedValue({ items: [], next_after: null });
  const client = botClient({ list });
  const onNavigate = vi.fn();
  render(
    <BotReads client={client}>
      <BotsList onNavigate={onNavigate} />
    </BotReads>,
  );
  expect(screen.queryByText('No consumers on this page.')).not.toBeInTheDocument();
  const user = userEvent.setup();
  await user.click(await screen.findByRole('link', { name: 'Research assistant' }));
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'bot', botId: bot.bot_id });
  const table = screen.getByRole('table', { name: 'Your consumers' });
  expect(
    within(table)
      .getAllByRole('columnheader')
      .map((header) => header.textContent),
  ).toEqual(['Name', 'State', 'Provider level', 'Last test', 'Updated']);
  const cells = within(within(table).getAllByRole('row')[1]!).getAllByRole('cell');
  expect(cells.map((cell) => cell.textContent?.trim()).slice(0, 4)).toEqual([
    'Research assistant',
    'Active',
    'L2',
    'Not tested',
  ]);
  expect(within(cells[4]!).getByText(/./).tagName).toBe('TIME');
  expect(within(cells[4]!).getByText(/./)).toHaveAttribute('datetime', bot.updated_at);
  await user.click(screen.getByRole('button', { name: 'Next page' }));
  await screen.findByText('No consumers on this page.');
  expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ after: 'cursor-two' }));
  expect(screen.getByRole('button', { name: 'Previous page' })).toBeEnabled();
});

it('retains rows after a temporary outage but clears them after access denial', async () => {
  const list = vi
    .fn()
    .mockResolvedValueOnce({ items: [bot], next_after: null })
    .mockRejectedValueOnce(new ApiError(503, 'The Bot store is unavailable.'))
    .mockRejectedValueOnce(new ApiError(403, 'Reconnect your CMA account.'))
    .mockRejectedValueOnce(new ApiError(503, 'The Bot store is unavailable again.'))
    .mockResolvedValue({ items: [bot], next_after: null });
  render(
    <BotReads client={botClient({ list })}>
      <BotsList onNavigate={vi.fn()} />
    </BotReads>,
  );
  await screen.findByRole('link', { name: 'Research assistant' });
  const user = userEvent.setup();
  await user.click(screen.getByRole('button', { name: 'Refresh consumers' }));
  const notice = await screen.findByText('The Bot store is unavailable.');
  expect(screen.getByRole('link', { name: 'Research assistant' })).toBeInTheDocument();
  // Above the table it would move the rows.
  const table = screen.getByRole('table', { name: 'Your consumers' });
  expect(table.compareDocumentPosition(notice)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  await user.click(screen.getByRole('button', { name: 'Refresh consumers' }));
  await screen.findByText('Reconnect your CMA account.');
  expect(screen.queryByRole('link', { name: 'Research assistant' })).not.toBeInTheDocument();
  expect(screen.getByRole('alert')).toHaveTextContent('Reconnect your CMA account.');
  // A denial is not an empty list: it must not claim there are no consumers.
  expect(screen.queryByText('No consumers yet')).not.toBeInTheDocument();
  expect(screen.queryByRole('status', { name: /Loading/ })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Refresh consumers' }));
  await screen.findByText('The Bot store is unavailable again.');
  expect(screen.queryByRole('link', { name: 'Research assistant' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Refresh consumers' }));
  await screen.findByRole('link', { name: 'Research assistant' });
});

it('says nothing about a poll that fails, unless the user asks too', async () => {
  vi.useFakeTimers();
  const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  try {
    const list = vi
      .fn()
      .mockResolvedValueOnce({ items: [bot], next_after: 'cursor-two' })
      .mockRejectedValue(new ApiError(503, 'The Bot store is unavailable.'));
    render(
      <BotReads client={botClient({ list })}>
        <BotsList onNavigate={vi.fn()} />
      </BotReads>,
    );
    await advance(1);
    await advance(60_000);
    expect(list.mock.calls.length).toBeGreaterThan(2);
    expect(screen.getByRole('link', { name: 'Research assistant' })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();
    const reason = 'The list must be checked again before you can open the next page.';
    expect(screen.getByText(reason)).toHaveRole('status');

    fireEvent.click(screen.getByRole('button', { name: 'Refresh consumers' }));
    await advance(20_000);
    expect(screen.getByRole('alert')).toHaveTextContent('The Bot store is unavailable.');
  } finally {
    vi.useRealTimers();
  }
});

it('draws every state as its badge tone and the last test in words', async () => {
  const states = [
    ['creating', 'Creating', 'active'],
    ['active', 'Active', 'neutral'],
    ['disabled', 'Disabled', 'muted'],
    ['failed', 'Needs attention', 'error'],
    ['deleting', 'Deleting', 'active'],
    ['deleted', 'Deleted', 'muted'],
  ] as const;
  const items = states.map(([state], index) => ({
    ...bot,
    bot_id: `bot_${state}`,
    name: `Consumer ${String(index)}`,
    state,
    channel: index === 0 ? null : bot.channel,
    last_test:
      index === 1
        ? { accepted_after_ms: 840, first_text: 'Ok', level: 'L2', tested_at: bot.updated_at }
        : null,
  }));
  const list = vi.fn().mockResolvedValue({ items, next_after: null });
  render(
    <BotReads client={botClient({ list })}>
      <BotsList onNavigate={vi.fn()} />
    </BotReads>,
  );
  await screen.findByRole('link', { name: 'Consumer 0' });
  const rows = within(screen.getByRole('table')).getAllByRole('row').slice(1);
  rows.forEach((row, index) => {
    const [, word, tone] = states[index]!;
    const badge = within(row).getByText(word).closest('.badge');
    expect(badge).toHaveAttribute('data-tone', tone);
  });
  expect(rows[0]).toHaveTextContent('Not reported');
  expect(rows[1]).toHaveTextContent('Accepted after 840 ms');
});

it('reserves rows while loading, then says when there are no consumers yet', async () => {
  let finish!: (page: { items: never[]; next_after: null }) => void;
  const list = vi.fn(
    () =>
      new Promise<{ items: never[]; next_after: null }>((resolve) => {
        finish = resolve;
      }),
  );
  render(
    <BotReads client={botClient({ list })}>
      <BotsList onNavigate={vi.fn()} />
    </BotReads>,
  );
  expect(screen.getByRole('status')).toHaveTextContent('Loading consumers');
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  finish({ items: [], next_after: null });
  expect(await screen.findByRole('cell', { name: 'No consumers yet' })).toBeVisible();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
});
