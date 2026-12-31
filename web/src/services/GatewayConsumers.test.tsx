import { act, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { bot, botClient } from '../bots/fixtures.test-support';
import { QueryIdentity, type QueryAuthority } from '../data/queryIdentity';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { GatewayConsumers } from './GatewayConsumers';

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});
it('lists authoritative consumer names and short creation dates', async () => {
  const client = botClient();
  const navigate = vi.fn();
  render(
    <GatewayConsumers viewer="owner" client={client} selected={bot.bot_id} onNavigate={navigate} />,
  );
  await act(async () => {});
  const row = screen.getByRole('button', { name: /Research assistant/ });
  expect(row).toHaveAttribute('aria-current', 'page');
  expect(row.querySelector('time')).toHaveAttribute('datetime', bot.created_at);
  expect(row).toHaveAccessibleName(
    `${bot.name} ${new Date(bot.created_at).toLocaleDateString([], { month: 'short', day: 'numeric' })}`,
  );
  expect(row.closest('[role=treeitem]')).toHaveAttribute('data-layout', 'line');
  await userEvent.click(row);
  expect(navigate).toHaveBeenCalledWith({ kind: 'bot', botId: bot.bot_id });
  expect(client.bots.list).toHaveBeenCalledOnce();
});

it('leaves the consumer list idle without polling', async () => {
  vi.useFakeTimers();
  const client = botClient();
  render(<GatewayConsumers viewer="owner" client={client} onNavigate={vi.fn()} />);
  await act(async () => {});
  expect(screen.getByRole('tree', { name: 'Consumers' })).toBeVisible();
  expect(client.bots.list).toHaveBeenCalledOnce();
  await act(async () => vi.advanceTimersByTimeAsync(60_000));
  expect(client.bots.list).toHaveBeenCalledOnce();
});

it('withdraws consumer rows and prevents refresh while session authority is paused', async () => {
  const client = botClient();
  const authority = { epoch: 1, ready: true, canRead: () => true };
  const view = (value: QueryAuthority) => (
    <QueryIdentity.Provider value={value}>
      <GatewayConsumers viewer="owner" client={client} onNavigate={vi.fn()} />
    </QueryIdentity.Provider>
  );
  const { rerender } = render(view(authority));
  await screen.findByRole('button', { name: /Research assistant/ });

  rerender(view({ ...authority, ready: false, canRead: () => false }));
  expect(screen.queryByRole('button', { name: /Research assistant/ })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh consumers' })).toBeDisabled();
  expect(client.bots.list).toHaveBeenCalledOnce();
});

it('keeps same-name consumers selectable without reading internal owner IDs', async () => {
  const owner = '00000000-0000-4000-8000-000000000383';
  const created_at = '2026-11-07T00:30:12.123456789Z';
  const items = ['first', 'second'].map((bot_id) => ({ ...bot, bot_id, owner, created_at }));
  const client = botClient({ list: vi.fn().mockResolvedValue({ items, next_after: null }) });
  const navigate = vi.fn();
  const { rerender } = render(
    <GatewayConsumers viewer="owner" client={client} selected="first" onNavigate={navigate} />,
  );
  const rows = await screen.findAllByRole('treeitem');
  const date = new Date(created_at).toLocaleDateString([], { month: 'short', day: 'numeric' });
  for (const row of rows) {
    expect(row).toHaveAccessibleName(`${bot.name} ${date}`);
    expect(row).toHaveAccessibleDescription(`Created ${date}`);
    expect(row.textContent).not.toContain(owner);
    expect(row.textContent).not.toContain(created_at);
    expect(row.querySelector('time')).toHaveTextContent(date);
    expect(within(row).getByTitle(`Created ${date}`)).toHaveTextContent(date);
    expect(within(row).getByTitle(`Created ${date}`)).not.toHaveAttribute('aria-hidden', 'true');
    expect(row).not.toHaveAttribute('aria-label');
    for (const title of row.querySelectorAll('[title]')) {
      expect(title.getAttribute('title')).not.toContain(owner);
      expect(title.getAttribute('title')).not.toContain(created_at);
    }
  }
  expect(rows[0]).toHaveAttribute('aria-selected', 'true');
  rows[0]!.focus();
  await userEvent.keyboard('{ArrowDown}');
  expect(rows[1]).toHaveFocus();
  await userEvent.keyboard('{Enter}');
  expect(navigate).toHaveBeenLastCalledWith({ kind: 'bot', botId: 'second' });
  rerender(
    <GatewayConsumers viewer="owner" client={client} selected="second" onNavigate={navigate} />,
  );
  expect(rows[1]).toHaveAttribute('aria-selected', 'true');
  expect(rows[0]).toHaveAttribute('aria-selected', 'false');
  await userEvent.keyboard('{ArrowUp}{Enter}');
  expect(rows[0]).toHaveFocus();
  expect(navigate).toHaveBeenLastCalledWith({ kind: 'bot', botId: 'first' });
  expect(client.bots.list).toHaveBeenCalledOnce();
  expect(client.bots.get).not.toHaveBeenCalled();
});
it('retains rows during failed pagination and retries the authoritative first page explicitly', async () => {
  const second = { ...bot, bot_id: 'second', name: 'Second consumer' };
  const list = vi
    .fn()
    .mockResolvedValueOnce({ items: [bot], next_after: 'next' })
    .mockRejectedValueOnce(new Error('Connection unavailable'))
    .mockResolvedValueOnce({ items: [bot, second], next_after: null });
  const client = botClient({ list });
  render(<GatewayConsumers viewer="owner" client={client} onNavigate={vi.fn()} />);
  await screen.findByRole('button', { name: /Research assistant/ });
  await userEvent.click(screen.getByRole('button', { name: 'Load more consumers' }));
  expect(await screen.findByText('Connection unavailable')).toBeVisible();
  expect(screen.getByRole('button', { name: /Research assistant/ })).toBeVisible();
  expect(list.mock.calls[1]?.[0]).toMatchObject({ after: 'next', limit: 50 });
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(await screen.findByRole('button', { name: /Second consumer/ })).toBeVisible();
  expect(list.mock.calls[2]?.[0]).toMatchObject({ after: undefined, limit: 50 });
});
it('aborts its public list read when the account or portal unmounts', async () => {
  let finish: (value: { items: (typeof bot)[]; next_after: null }) => void = () => {};
  const list = vi.fn(
    () =>
      new Promise<{ items: (typeof bot)[]; next_after: null }>((resolve) => {
        finish = resolve;
      }),
  );
  const client = botClient({ list });
  const { unmount } = render(
    <GatewayConsumers viewer="owner" client={client} onNavigate={vi.fn()} />,
  );
  await act(async () => {});
  const signal = (list.mock.calls[0] as unknown as [{ signal: AbortSignal }])[0].signal;
  unmount();
  expect(signal.aborted).toBe(true);
  await act(async () => finish({ items: [bot], next_after: null }));
  expect(screen.queryByText('Research assistant')).not.toBeInTheDocument();
});

it('reuses Agent row keyboard navigation and selection without changing the list', async () => {
  const client = botClient();
  const navigate = vi.fn();
  render(
    <GatewayConsumers viewer="owner" client={client} selected={bot.bot_id} onNavigate={navigate} />,
  );
  const row = await screen.findByRole('treeitem');
  expect(row).toHaveAttribute('aria-selected', 'true');
  row.focus();
  await userEvent.keyboard('{Enter}');
  expect(navigate).toHaveBeenCalledWith({ kind: 'bot', botId: bot.bot_id });
  expect(client.bots.list).toHaveBeenCalledOnce();
});

it('announces a repeated read failure only when the retry settles', async () => {
  const message = 'Repeated consumer read failure';
  let rejectRetry!: (error: Error) => void;
  const list = vi
    .fn()
    .mockRejectedValueOnce(new Error(message))
    .mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          rejectRetry = reject;
        }),
    )
    .mockResolvedValueOnce({ items: [], next_after: null });
  render(<GatewayConsumers viewer="owner" client={botClient({ list })} onNavigate={vi.fn()} />);
  const announcements = () =>
    Array.from(
      document.querySelectorAll(
        '[role="alert"], [data-live-announcer] [aria-live="assertive"] > *',
      ),
    ).filter((element) => element.textContent === message);
  await waitFor(() => expect(announcements()).toHaveLength(1));
  const original = screen.getByRole('alert').firstElementChild;
  const retry = screen.getByRole('button', { name: 'Try again' });
  await userEvent.click(retry);
  expect(retry).toHaveFocus();
  expect(announcements()).toHaveLength(1);
  expect(screen.getByRole('alert').firstElementChild).toBe(original);
  await act(async () => rejectRetry(new Error(message)));
  await waitFor(() => expect(screen.getByRole('alert').firstElementChild).not.toBe(original));
  expect(announcements()).toHaveLength(1);
  expect(retry).toHaveFocus();
  await userEvent.keyboard('{Enter}');
  const consumers = within(screen.getByRole('region', { name: 'Consumers' }));
  expect(await consumers.findByText('No consumers yet.')).toBeVisible();
  expect(announcements()).toHaveLength(0);
});
