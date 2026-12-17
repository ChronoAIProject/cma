import { createClient, ProtocolError, RequestAborted } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { messageFeedbackClient } from './messageFeedback';

afterEach(() => vi.restoreAllMocks());

it('reads bounded public feedback pages and sends exact set/clear votes with same-origin authentication', async () => {
  const fetch = vi
    .spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(
      Response.json({ items: [{ message_id: 'event:12', vote: 'up' }], next: 12 }),
    )
    .mockResolvedValueOnce(
      Response.json({ items: [{ message_id: 'event:16', vote: 'down' }], next: null }),
    )
    .mockResolvedValueOnce(Response.json({ message_id: 'event:16', vote: null }));
  const client = messageFeedbackClient(createClient().agents);
  await expect(client.readMessageFeedback!('agent')).resolves.toEqual([
    { message_id: 'event:12', vote: 'up' },
    { message_id: 'event:16', vote: 'down' },
  ]);
  expect(fetch.mock.calls[0]?.[0]).toBe('/api/v1/agents/agent/message-feedback?limit=200');
  expect(fetch.mock.calls[1]?.[0]).toBe('/api/v1/agents/agent/message-feedback?after=12&limit=200');
  for (const [, init] of fetch.mock.calls)
    expect(init).toMatchObject({ credentials: 'include', cache: 'no-store' });
  await expect(client.setMessageFeedback!('agent', 'event:16', null)).resolves.toEqual({
    message_id: 'event:16',
    vote: null,
  });
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/v1/agents/agent/messages/event:16/feedback',
    expect.objectContaining({
      method: 'PUT',
      credentials: 'include',
      cache: 'no-store',
      body: '{"vote":null}',
    }),
  );
});

it.each([
  { items: [{ message_id: 'event:12', vote: 'bad' }], next: null },
  { items: [{ message_id: 'live:12', vote: 'up' }], next: null },
  { items: [{ message_id: 'event:12', vote: null }], next: null },
  { items: [], next: 0 },
  { items: [], next: -2 },
  {
    items: Array.from({ length: 201 }, (_, i) => ({ message_id: `event:${i + 1}`, vote: 'up' })),
    next: null,
  },
])('rejects invalid feedback and cursors', async (body) => {
  vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json(body));
  await expect(
    messageFeedbackClient(createClient().agents).readMessageFeedback!('agent'),
  ).rejects.toThrow(ProtocolError);
});

it.each([
  { items: [], next: 12 },
  { items: [{ message_id: 'event:12', vote: 'up' }], next: null },
])('rejects stalled pages and repeated message identities', async (second) => {
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(
      Response.json({ items: [{ message_id: 'event:12', vote: 'up' }], next: 12 }),
    )
    .mockResolvedValueOnce(Response.json(second));
  await expect(
    messageFeedbackClient(createClient({ fetch }).agents).readMessageFeedback!('agent'),
  ).rejects.toBeInstanceOf(ProtocolError);
  expect(fetch).toHaveBeenCalledTimes(2);
});

it('cancels a later page without returning partial feedback', async () => {
  const abort = new AbortController();
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockResolvedValueOnce(Response.json({ items: [], next: 12 }))
    .mockImplementationOnce(async () => {
      abort.abort();
      return Response.json({ items: [], next: 13 });
    });
  await expect(
    messageFeedbackClient(createClient({ fetch }).agents).readMessageFeedback!('agent', {
      signal: abort.signal,
    }),
  ).rejects.toBeInstanceOf(RequestAborted);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(fetch.mock.calls[1]?.[1]?.signal?.aborted).toBe(true);
});

it.each([403, 503])(
  'preserves the HTTP status of an unsuccessful feedback read (%i)',
  async (status) => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status }));
    await expect(
      messageFeedbackClient(createClient().agents).readMessageFeedback!('agent'),
    ).rejects.toMatchObject({
      status,
      isRetryable: status === 503,
    });
  },
);

it('rejects a successful-looking write to a different message or with a different vote', async () => {
  const fetch = vi
    .spyOn(globalThis, 'fetch')
    .mockResolvedValue(Response.json({ message_id: 'event:17', vote: 'up' }));
  await expect(
    messageFeedbackClient(createClient().agents).setMessageFeedback!('agent', 'event:16', 'up'),
  ).rejects.toThrow('different message feedback');
  fetch.mockResolvedValue(Response.json({ message_id: 'event:16', vote: 'down' }));
  await expect(
    messageFeedbackClient(createClient().agents).setMessageFeedback!('agent', 'event:16', 'up'),
  ).rejects.toThrow('different message feedback');
});
