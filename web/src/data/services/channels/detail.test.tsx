import { act, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { Channel, ChannelListItem } from '../../../services/channelTypes';
import type { ServiceSession } from '../../../services/client';
import { renderHookWithQueryClient } from '../../../test/query';
import { useDeleteChannel } from './delete';
import { useChannelAddress } from './detail';

const session: ServiceSession = {
  authenticated: true,
  subject: 'account-a',
  permissions: [],
  expires_at: 2_000_000_000,
};
const record: ChannelListItem = {
  record_id: 'fixture-record',
  version: 1,
  definition: { name: 'Fixture channel', sources: [] },
  provider: { slug: 'fixture-provider', level: 'l2' },
};
const channel: Channel = {
  ...record,
  channel_id: 'fixture-channel',
  endpoints: {
    custom_event_url: 'https://example.test/events',
    nyxid_callback_url: 'https://example.test/callback',
  },
};

afterEach(() => vi.unstubAllGlobals());

it('loads a verified address, withdraws it during a fresh read and recovers after a refusal', async () => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(channel))
    .mockResolvedValueOnce(Response.json({}, { status: 503 }))
    .mockResolvedValueOnce(Response.json({}, { status: 403 }))
    .mockResolvedValueOnce(Response.json(channel));
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(() => useChannelAddress(session, record));
  expect(hook.result.current).toMatchObject({ busy: true, data: undefined });
  await waitFor(() => expect(hook.result.current.data).toEqual(channel));
  act(() => hook.result.current.open(channel.channel_id));
  expect(hook.result.current.data).toBeUndefined();
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 503 }));
  act(() => hook.result.current.open(channel.channel_id));
  await waitFor(() => expect(hook.result.current.error).toMatchObject({ status: 403 }));
  expect(hook.result.current.data).toBeUndefined();
  act(() => hook.result.current.open(channel.channel_id));
  await waitFor(() => expect(hook.result.current.data).toEqual(channel));
});

it('clears addresses on a subject change and ignores a late read after cancellation', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json(channel))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const hook = renderHookWithQueryClient(
    ({ subject }) => useChannelAddress({ ...session, subject }, record),
    { initialProps: { subject: session.subject } },
  );
  await waitFor(() => expect(hook.result.current.data).toEqual(channel));
  hook.rerender({ subject: 'account-b' });
  expect(hook.result.current.data).toBeUndefined();
  const signal = fetch.mock.calls[1]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  hook.unmount();
  expect(signal?.aborted).toBe(true);
  await act(async () => respond(Response.json(channel)));
  expect(hook.result.current.data).toBeUndefined();
});

it('reports a refused deletion once, permits a new command and ignores late confirmation', async () => {
  let respond!: (response: Response) => void;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 403 }))
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          respond = resolve;
        }),
    );
  vi.stubGlobal('fetch', fetch);
  const confirmed = vi.fn();
  const refused = vi.fn();
  const hook = renderHookWithQueryClient(
    ({ subject }) => useDeleteChannel({ ...session, subject }),
    { initialProps: { subject: session.subject } },
  );
  const remove = () => hook.result.current.run(channel, confirmed, refused);
  expect(hook.result.current.busy).toBe(false);
  await act(remove);
  expect(refused).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ status: 403 }));
  expect(confirmed).not.toHaveBeenCalled();
  await act(remove);
  expect(confirmed).toHaveBeenCalledTimes(1);
  let pending!: Promise<void>;
  act(() => {
    pending = remove();
  });
  await waitFor(() => expect(hook.result.current.busy).toBe(true));
  hook.rerender({ subject: 'account-b' });
  hook.unmount();
  await act(async () => {
    respond(new Response(null, { status: 204 }));
    await pending;
  });
  expect(confirmed).toHaveBeenCalledTimes(1);
  expect(fetch).toHaveBeenCalledTimes(3);
});
