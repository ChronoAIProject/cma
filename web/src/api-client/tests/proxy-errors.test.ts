// @vitest-environment node
import { afterEach, expect, it, vi } from 'vitest';
import { Cma } from '../client.js';
import { ApiError, ProtocolError } from '../errors.js';
import { errorFromResponse } from '../http.js';

const marker = 'synthetic-proxy-diagnostics';
const requestId = 'proxy-response-22';
const agent = 'agt_stream';
const bodies = [
  { contentType: 'text/html', body: `<!doctype html><p>${marker}</p>` },
  { contentType: 'text/plain', body: marker },
  { contentType: undefined, body: null },
] as const;
const cases = [429, 502, 503, 504].flatMap((status) => bodies.map((body) => ({ status, ...body })));

function proxyFailure(status: number, { body, contentType }: (typeof bodies)[number] = bodies[0]) {
  const headers = new Headers({ 'x-request-id': requestId, 'retry-after': '2' });
  if (contentType) headers.set('content-type', contentType);
  return new Response(body, { status, headers });
}

const failureMetadata = { requestId, retryAfterMs: 2000, isRetryable: true };

afterEach(() => {
  vi.useRealTimers();
});

it.each(cases)('preserves discovery proxy metadata for $status $contentType', async (entry) => {
  const fetch = vi.fn<typeof globalThis.fetch>();
  fetch.mockResolvedValue(proxyFailure(entry.status, entry));
  const responseObserver = vi.fn();
  const client = new Cma({ fetch, responseObserver });
  const failure = await client.readConformance().catch((error: unknown) => error);
  expect(failure).toBeInstanceOf(ApiError);
  expect(failure).toMatchObject({ ...failureMetadata, status: entry.status });
  expect((failure as ApiError).message).not.toContain(marker);
  expect((failure as ApiError).cause).toBeUndefined();
  expect(responseObserver).toHaveBeenCalledExactlyOnceWith({ status: entry.status, requestId });
  expect(fetch).toHaveBeenCalledOnce();
});

it('waits for Retry-After then resumes AG-UI replay at the acknowledged cursor', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-09-05T00:00:00Z'));
  const fetch = vi.fn<typeof globalThis.fetch>();
  const initial = proxyFailure(503);
  initial.headers.set('retry-after', 'Sat, 05 Sep 2026 00:00:02 GMT');
  fetch.mockResolvedValueOnce(initial);
  fetch.mockResolvedValueOnce(
    new Response(
      `id: 8\ndata: ${JSON.stringify({ type: 'RUN_STARTED', threadId: agent, runId: '1' })}\n\n`,
      { headers: { 'content-type': 'text/event-stream' } },
    ),
  );
  fetch.mockImplementation(async () => proxyFailure(504, bodies[1]));

  const onEvent = vi.fn();
  const client = new Cma({ fetch });
  const result = client.agui
    .replay(agent, { after: 7, maxReconnects: 1, onEvent })
    .catch((error: unknown) => error);
  await vi.advanceTimersByTimeAsync(1999);
  expect(fetch).toHaveBeenCalledOnce();
  expect(onEvent).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(fetch).toHaveBeenCalledTimes(2);
  await vi.runAllTimersAsync();

  expect(await result).toMatchObject({ ...failureMetadata, status: 504 });
  expect(onEvent).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ cursor: 8 }));
  expect(fetch.mock.calls.map(([url]) => String(url).match(/starting_after=(\d+)/)?.[1])).toEqual([
    '7',
    '7',
    '8',
  ]);
  expect(fetch.mock.calls.map(([, init]) => init?.method)).toEqual(['GET', 'GET', 'GET']);
});

it('returns proxy metadata from a write without resubmitting the POST', async () => {
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValue(proxyFailure(502));
  const client = new Cma({ fetch });
  await expect(
    client.agui.run(
      {
        threadId: agent,
        runId: 'client-request',
        messages: [{ role: 'user', content: 'fixture' }],
      },
      { onEvent: vi.fn() },
    ),
  ).rejects.toMatchObject({ ...failureMetadata, status: 502 });
  expect(fetch).toHaveBeenCalledOnce();
  expect(fetch.mock.calls[0]?.[1]?.method).toBe('POST');
});

it('continues rejecting a mismatched JSON problem status', async () => {
  const failure = await errorFromResponse(
    new Response('{"status":500,"detail":"fixture"}', {
      status: 503,
      headers: { 'content-type': 'application/problem+json' },
    }),
  );
  expect(failure).toBeInstanceOf(ProtocolError);
});
