import { act, renderHook, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { draft, publisherFixture } from '../../trigger-publisher/fixtures';
import { usePublisherTrigger, usePublisherTriggers } from './publisherReads';

it('waits for a publisher and cancels an old document read when the owner changes', async () => {
  const { client } = publisherFixture();
  let finish = () => {};
  const read = vi.fn<typeof client.triggers.read>().mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve(draft);
      }),
  );
  const source = { ...client, triggers: { ...client.triggers, read } };
  const hook = renderHook(({ owner }) => usePublisherTrigger({ owner, client: source }, draft.id), {
    initialProps: { owner: undefined as string | undefined },
  });
  expect(read).not.toHaveBeenCalled();

  hook.rerender({ owner: 'first' });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
  const signal = read.mock.calls[0]?.[1]?.signal;
  hook.rerender({ owner: undefined });
  expect(signal?.aborted).toBe(true);
  await act(async () => finish());
  expect(hook.result.current.state.status).toBe('loading');
});

it('reads publisher pages by cursor and rejects a cursor that does not advance', async () => {
  const { client } = publisherFixture();
  const list = vi
    .fn<typeof client.triggers.list>()
    .mockResolvedValueOnce({ items: [draft], next: 'next' })
    .mockResolvedValueOnce({ items: [], next: 'next' });
  const source = { ...client, triggers: { ...client.triggers, list } };
  const hook = renderHook(
    ({ cursor }) => usePublisherTriggers({ owner: 'publisher', client: source }, cursor),
    { initialProps: { cursor: undefined as string | undefined } },
  );
  await waitFor(() => expect(hook.result.current.state.status).toBe('ready'));
  expect(hook.result.current.state).toEqual({
    status: 'ready',
    value: { items: [draft], next: 'next' },
  });
  hook.rerender({ cursor: 'next' });
  expect(hook.result.current.state.status).toBe('loading');
  await waitFor(() => expect(hook.result.current.state.status).toBe('error'));
  expect(list).toHaveBeenLastCalledWith({ cursor: 'next', signal: expect.any(AbortSignal) });
});

it('withdraws a successful list on owner change and recovers from an explicit transient retry', async () => {
  const { client } = publisherFixture();
  const list = vi
    .fn<typeof client.triggers.list>()
    .mockResolvedValueOnce({ items: [draft] })
    .mockRejectedValueOnce(new TypeError('Fixture transport unavailable'))
    .mockResolvedValueOnce({ items: [] });
  const source = { ...client, triggers: { ...client.triggers, list } };
  const hook = renderHook(({ owner }) => usePublisherTriggers({ owner, client: source }), {
    initialProps: { owner: 'first' },
  });
  await waitFor(() =>
    expect(hook.result.current.state).toEqual({ status: 'ready', value: { items: [draft] } }),
  );
  hook.rerender({ owner: 'second' });
  expect(hook.result.current.state).toEqual({ status: 'loading' });
  await waitFor(() =>
    expect(hook.result.current.state).toMatchObject({ status: 'error', transient: true }),
  );
  expect(list).toHaveBeenCalledTimes(2);
  act(() => hook.result.current.reload());
  await waitFor(() =>
    expect(hook.result.current.state).toEqual({ status: 'ready', value: { items: [] } }),
  );
  expect(list).toHaveBeenCalledTimes(3);
});
