// @vitest-environment node
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  ProtocolError,
  RequestAborted,
  TimeoutError,
  TransportError,
  createClient,
} from '../index.js';
import {
  completed,
  events,
  harness,
  request,
  response,
  responseId,
  sse,
  wire,
} from './responses-v2-fixtures.js';

const prefix = () => sse(wire(events().slice(0, 5)));
const suffix = () => sse(wire(events().slice(5)));
const json = (value: unknown, status = 200) =>
  new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } });
const methods = (fetch: ReturnType<typeof harness>['fetch']) =>
  fetch.mock.calls.map(([, init]) => init?.method);

afterEach(() => vi.useRealTimers());

describe('Responses v2 admitted stream recovery', () => {
  it('reports a review conflict after an acknowledged frame without reconnecting', async () => {
    const t = harness();
    const onRecovery = vi.fn();
    const error = {
      type: 'error',
      sequence_number: 1,
      code: 'response_review_required',
      message: 'Needs review.',
      param: null,
    };
    t.fetch.mockResolvedValueOnce(
      sse(wire(events().slice(0, 1)) + `event: error\ndata: ${JSON.stringify(error)}\n\n`),
    );
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery }),
    ).rejects.toMatchObject({
      code: 'response_review_required',
      message: 'Needs review. Contact your CMA administrator about this response.',
    });
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual([events()[0], error]);
    expect(onRecovery).not.toHaveBeenCalled();
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('reports caller cancellation while acknowledging an initial POST frame', async () => {
    const t = harness();
    const caller = new AbortController();
    const reason = new Error('caller cancelled');
    const onReceipt = vi.fn();
    const onRecovery = vi.fn();
    const onEvent = vi.fn(async () => {
      await Promise.resolve();
      caller.abort(reason);
    });
    t.fetch.mockResolvedValueOnce(sse());

    const outcome = t.client.responsesV2.create(request, {
      signal: caller.signal,
      onReceipt,
      onEvent,
      onRecovery,
    });

    await expect(outcome).rejects.toBeInstanceOf(RequestAborted);
    await expect(outcome).rejects.toMatchObject({ cause: reason });
    expect(onReceipt).toHaveBeenCalledTimes(1);
    expect(onEvent).toHaveBeenCalledExactlyOnceWith(events()[0]);
    expect(onRecovery).not.toHaveBeenCalled();
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('reports an initial POST callback refusal as a protocol error', async () => {
    const t = harness();
    const caller = new AbortController();
    const cause = new Error('frame refused');
    t.fetch.mockResolvedValueOnce(sse());

    await expect(
      t.client.responsesV2.create(request, {
        signal: caller.signal,
        onEvent: async () => {
          throw cause;
        },
      }),
    ).rejects.toMatchObject({ name: 'ProtocolError', cause });
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('replays a dropped response body with current authorization and a fresh request id', async () => {
    const fetch = vi.fn<typeof globalThis.fetch>();
    const credentials = vi.fn().mockResolvedValueOnce('first').mockResolvedValueOnce('second');
    const requestIds = vi
      .fn()
      .mockReturnValueOnce('post-request')
      .mockReturnValueOnce('replay-request');
    const client = createClient({
      baseUrl: 'https://cma.example',
      fetch,
      credential: credentials,
      requestIdProvider: requestIds,
    });
    let pull = 0;
    fetch
      .mockResolvedValueOnce(
        sse(
          new ReadableStream<Uint8Array>({
            pull(controller) {
              if (pull++ === 0)
                controller.enqueue(new TextEncoder().encode(wire(events().slice(0, 5))));
              else controller.error(new TypeError('body connection closed'));
            },
          }),
        ),
      )
      .mockResolvedValueOnce(suffix());
    const onEvent = vi.fn();
    const onRecovery = vi.fn();
    await expect(client.responsesV2.create(request, { onEvent, onRecovery })).resolves.toEqual(
      completed,
    );
    expect(methods(fetch)).toEqual(['POST', 'GET']);
    expect(onEvent.mock.calls.map(([event]) => event)).toEqual(events());
    expect(
      fetch.mock.calls.map(([, init]) => new Headers(init?.headers).get('authorization')),
    ).toEqual(['Bearer first', 'Bearer second']);
    expect(onRecovery).toHaveBeenCalledWith(
      expect.objectContaining({
        initiatingRequestId: 'post-request',
        replayRequestId: 'replay-request',
        reason: 'transport',
        startingAfter: 4,
      }),
    );
  });

  it('replays an event once when the first replay ends mid-frame', async () => {
    vi.useFakeTimers();
    const t = harness();
    const frames = events();
    const onRecovery = vi.fn();
    // Drop the closing JSON brace and the SSE delimiter from the first text delta.
    const partialDelta = wire(frames.slice(4, 5)).slice(0, -3);
    t.fetch
      .mockResolvedValueOnce(sse(wire(frames.slice(0, 2))))
      .mockResolvedValueOnce(sse(wire(frames.slice(2, 4)) + partialDelta))
      .mockResolvedValueOnce(sse(wire(frames.slice(4))));

    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery });
    const assertion = expect(outcome).resolves.toEqual(completed);
    await Promise.all([vi.runAllTimersAsync(), assertion]);

    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET']);
    const replay = `https://cma.example/api/v2/responses/${responseId}/events`;
    expect(t.fetch.mock.calls.slice(1).map(([url]) => String(url))).toEqual([
      `${replay}?starting_after=1`,
      `${replay}?starting_after=3`,
    ]);
    expect(onRecovery.mock.calls.map(([notice]) => [notice.startingAfter, notice.reason])).toEqual([
      [1, 'premature_eof'],
      [3, 'premature_eof'],
    ]);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames);
  });

  it('recovers from an admitted receipt before the first durable frame', async () => {
    const t = harness();
    t.fetch.mockResolvedValueOnce(sse(':\n\n')).mockResolvedValueOnce(sse());
    await expect(t.client.responsesV2.create(request, { onEvent: t.onEvent })).resolves.toEqual(
      completed,
    );
    expect(String(t.fetch.mock.calls[1]![0])).toBe(
      `https://cma.example/api/v2/responses/${responseId}/events`,
    );
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(events());
  });

  it('replays from the last acknowledged frame when EOF splits a UTF-8 character', async () => {
    const t = harness();
    const frames = events();
    const bytes = new TextEncoder().encode(wire(frames));
    const split = bytes.findIndex((byte) => byte >= 0x80);
    expect(split).toBeGreaterThan(0);
    t.fetch
      .mockResolvedValueOnce(sse(bytes.slice(0, split + 1)))
      .mockResolvedValueOnce(sse(wire(frames.slice(4))));
    await expect(t.client.responsesV2.create(request, { onEvent: t.onEvent })).resolves.toEqual(
      completed,
    );
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(String(t.fetch.mock.calls[1]![0])).toContain(`/${responseId}/events?starting_after=3`);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames);
  });

  it('rejects a malformed UTF-8 byte before EOF without replaying it', async () => {
    const t = harness();
    t.fetch.mockResolvedValueOnce(sse(new Uint8Array([0xff])));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(ProtocolError);
    expect(methods(t.fetch)).toEqual(['POST']);
    expect(t.onEvent).not.toHaveBeenCalled();
  });

  it('checks the terminal response after an empty replay', async () => {
    const t = harness();
    t.fetch
      .mockResolvedValueOnce(prefix())
      .mockResolvedValueOnce(sse(''))
      .mockResolvedValueOnce(json(completed));
    await expect(t.client.responsesV2.create(request, { onEvent: t.onEvent })).resolves.toEqual(
      completed,
    );
    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET']);
    expect(String(t.fetch.mock.calls[2]![0])).toBe(
      `https://cma.example/api/v2/responses/${responseId}`,
    );
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(events().slice(0, 5));
  });

  it('does not treat an empty replay of a still-working response as terminal', async () => {
    vi.useFakeTimers();
    const t = harness();
    t.fetch
      .mockResolvedValueOnce(prefix())
      .mockResolvedValueOnce(sse(''))
      .mockResolvedValueOnce(json({ ...response, status: 'in_progress' }))
      .mockResolvedValueOnce(suffix());
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent });
    const assertion = expect(outcome).resolves.toEqual(completed);
    await vi.runAllTimersAsync();
    await assertion;
    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET', 'GET']);
    expect(String(t.fetch.mock.calls[3]![0])).toContain('starting_after=4');
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(events());
  });

  it.each([
    [401, 'resource_not_found', 'refused'],
    [403, 'resource_not_found', 'refused'],
    [404, 'resource_not_found', 'refused'],
    [
      409,
      'response_review_required',
      'Needs review. Contact your CMA administrator about this response.',
    ],
  ])('stops replay after HTTP %s with %s', async (status, code, message) => {
    const t = harness();
    const onRecovery = vi.fn();
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(
      json(
        {
          error: {
            type: 'invalid_request_error',
            code,
            message,
            param: null,
          },
        },
        status,
      ),
    );
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery }),
    ).rejects.toMatchObject({ status, code, message, isRetryable: false });
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(String(t.fetch.mock.calls[1]![0])).toBe(
      `https://cma.example/api/v2/responses/${responseId}/events?starting_after=4`,
    );
    expect(onRecovery).toHaveBeenCalledTimes(1);
  });

  it.each<Record<string, string>>([
    { 'x-cma-command-id': 'cmd_other' },
    { 'x-cma-response-id': 'resp_other' },
  ])('refuses a different receipt on replay', async (headers) => {
    const t = harness();
    t.fetch
      .mockResolvedValueOnce(prefix())
      .mockResolvedValueOnce(sse(wire(events().slice(5)), headers));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(ProtocolError);
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
  });

  it('retains validation across a replay in the middle of an output item', async () => {
    const t = harness();
    const remainder = events().slice(5);
    remainder[0] = { ...remainder[0], text: 'different text' };
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(sse(wire(remainder)));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(ProtocolError);
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
  });

  it('does not resubmit or recover before a valid receipt', async () => {
    const t = harness();
    t.fetch.mockRejectedValueOnce(new TypeError('connection lost'));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(TransportError);
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('does not recover a nonretryable observation condition', async () => {
    const t = harness();
    const event = {
      type: 'error',
      sequence_number: 1,
      code: 'response_pagination_required',
      message: 'Use output pages',
      param: null,
    };
    t.fetch.mockResolvedValueOnce(sse(wire([events()[0]!, event])));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(TransportError);
    expect(t.onEvent.mock.calls.map(([value]) => value)).toEqual([events()[0], event]);
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('honors cancellation before issuing a recovery request', async () => {
    const t = harness();
    const caller = new AbortController();
    t.fetch.mockResolvedValueOnce(prefix());
    await expect(
      t.client.responsesV2.create(request, {
        signal: caller.signal,
        onEvent: t.onEvent,
        onRecovery: () => caller.abort(),
      }),
    ).rejects.toBeInstanceOf(RequestAborted);
    expect(methods(t.fetch)).toEqual(['POST']);
  });

  it('caps successive interrupted replays and never repeats the submission', async () => {
    vi.useFakeTimers();
    const t = harness();
    t.fetch.mockResolvedValueOnce(prefix()).mockRejectedValue(new TypeError('transport down'));
    const recovery = vi.fn();
    const outcome = t.client.responsesV2.create(request, {
      onEvent: t.onEvent,
      onRecovery: recovery,
    });
    const assertion = expect(outcome).rejects.toBeInstanceOf(TransportError);
    await vi.runAllTimersAsync();
    await assertion;
    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET', 'GET', 'GET']);
    expect(recovery).toHaveBeenCalledTimes(4);
    expect(recovery.mock.calls.every(([notice]) => notice.startingAfter === 4)).toBe(true);
  });

  it('resets the stall count after an acknowledged replay frame', async () => {
    vi.useFakeTimers();
    const t = harness();
    const onRecovery = vi.fn();
    const frames = events();
    const dropped = () => new TypeError('reader closed');
    t.fetch
      .mockResolvedValueOnce(sse(wire(frames.slice(0, 2))))
      .mockRejectedValueOnce(dropped())
      .mockRejectedValueOnce(dropped())
      .mockRejectedValueOnce(dropped())
      .mockResolvedValueOnce(sse(wire(frames.slice(2, 3))))
      .mockRejectedValueOnce(dropped())
      .mockRejectedValueOnce(dropped())
      .mockRejectedValueOnce(dropped())
      .mockResolvedValueOnce(sse(wire(frames.slice(3))));

    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery });
    const assertion = expect(outcome).resolves.toEqual(completed);
    await vi.runAllTimersAsync();
    await assertion;

    expect(methods(t.fetch)).toEqual(['POST', ...Array<string>(8).fill('GET')]);
    expect(onRecovery.mock.calls.map(([notice]) => notice.startingAfter)).toEqual([
      1, 1, 1, 1, 2, 2, 2, 2,
    ]);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames);
  });

  it('continues after four progressing replays without repeating the submission', async () => {
    vi.useFakeTimers();
    const t = harness();
    const frames = events();
    const onRecovery = vi.fn();
    t.fetch.mockResolvedValueOnce(sse(wire(frames.slice(0, 2))));
    for (let cursor = 2; cursor <= 5; cursor++) {
      t.fetch.mockResolvedValueOnce(
        sse(
          wire([
            frames[cursor]!,
            {
              type: 'error',
              sequence_number: cursor + 1,
              code: 'response_observation_unavailable',
              message: 'Reconnect with current authorization',
              param: null,
            },
          ]),
          { 'x-request-id': `replay-${cursor - 1}` },
        ),
      );
    }
    t.fetch.mockResolvedValueOnce(sse(wire(frames.slice(6))));
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery });
    const assertion = expect(outcome).resolves.toEqual(completed);
    await Promise.all([vi.runAllTimersAsync(), assertion]);

    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET', 'GET', 'GET', 'GET']);
    expect(onRecovery.mock.calls.map(([notice]) => notice.startingAfter)).toEqual([1, 2, 3, 4, 5]);
    expect(onRecovery.mock.calls.map(([notice]) => notice.attempt)).toEqual([1, 2, 3, 4, 5]);
    expect(onRecovery.mock.calls.at(-1)?.[0]).toMatchObject({
      interruptedRequestId: 'replay-4',
      reason: 'observation_error',
    });
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames);
  });

  it.each([0, 10_000])('caps progressing replays with %i ms request latency', async (interval) => {
    vi.useFakeTimers();
    const t = harness();
    const onRecovery = vi.fn();
    const frames = events();
    const delta = { ...frames[4]!, delta: 'x' };
    let next = 4;
    t.fetch.mockResolvedValueOnce(sse(wire(frames.slice(0, next))));
    t.fetch.mockImplementation(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, interval));
      const sequence_number = next++;
      return sse(wire([{ ...delta, sequence_number }]));
    });
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent, onRecovery });
    const assertion = expect(outcome).rejects.toThrow(/replay request limit/);
    await vi.runAllTimersAsync();
    await assertion;

    expect(methods(t.fetch)).toEqual(['POST', ...Array<string>(32).fill('GET')]);
    expect(onRecovery).toHaveBeenCalledTimes(32);
    expect(onRecovery.mock.calls.at(-1)?.[0]).toMatchObject({
      attempt: 32,
      startingAfter: 34,
    });
  });

  it('stops recovery when the consumer refuses a replayed frame', async () => {
    const t = harness();
    const cause = new Error('frame refused');
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(suffix());
    await expect(
      t.client.responsesV2.create(request, {
        onEvent: (event) => {
          if (event.sequence_number === 5) throw cause;
        },
      }),
    ).rejects.toMatchObject({ name: 'ProtocolError', cause });
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
  });

  it('honors Retry-After for a recoverable replay refusal', async () => {
    vi.useFakeTimers();
    const t = harness();
    const retry = json(
      {
        error: {
          type: 'server_error',
          code: 'response_observation_unavailable',
          message: 'Please retry',
          param: null,
        },
      },
      503,
    );
    retry.headers.set('retry-after', '2');
    t.fetch
      .mockResolvedValueOnce(prefix())
      .mockResolvedValueOnce(retry)
      .mockResolvedValueOnce(suffix());

    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent });
    const assertion = expect(outcome).resolves.toEqual(completed);
    await vi.advanceTimersByTimeAsync(1_999);
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    await vi.advanceTimersByTimeAsync(1);
    await assertion;
    expect(methods(t.fetch)).toEqual(['POST', 'GET', 'GET']);
  });

  it('cancels backoff before the next replay request', async () => {
    vi.useFakeTimers();
    const t = harness();
    const controller = new AbortController();
    t.fetch.mockResolvedValueOnce(prefix()).mockRejectedValue(new TypeError('reader closed'));
    const outcome = t.client.responsesV2.create(request, {
      signal: controller.signal,
      onEvent: t.onEvent,
      onRecovery: ({ attempt }) => {
        if (attempt === 2) setTimeout(() => controller.abort(), 100);
      },
    });
    const assertion = expect(outcome).rejects.toBeInstanceOf(RequestAborted);
    await vi.runAllTimersAsync();
    await assertion;
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
  });

  it('refuses a gap after the last acknowledged cursor', async () => {
    const t = harness();
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(sse(wire(events().slice(6))));
    await expect(
      t.client.responsesV2.create(request, { onEvent: t.onEvent }),
    ).rejects.toBeInstanceOf(ProtocolError);
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(events().slice(0, 5));
  });

  it('preserves caller cancellation while reading a stalled replay body', async () => {
    vi.useFakeTimers();
    const t = harness();
    const caller = new AbortController();
    const reason = new Error('caller cancelled stalled replay');
    const onRecovery = vi.fn();
    const cancel = vi.fn();
    let readStarted!: () => void;
    const reading = new Promise<void>((resolve) => {
      readStarted = resolve;
    });
    const stalledBody = new ReadableStream<Uint8Array>(
      {
        pull() {
          readStarted();
          return new Promise<void>(() => {});
        },
        cancel,
      },
      { highWaterMark: 0 },
    );
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(sse(stalledBody));

    const outcome = t.client.responsesV2.create(request, {
      signal: caller.signal,
      onEvent: t.onEvent,
      onRecovery,
    });
    const rejection = outcome.catch((error: unknown) => error);
    await reading;
    caller.abort(reason);
    const [error] = await Promise.all([rejection, vi.runAllTimersAsync()]);

    expect(error).toBeInstanceOf(RequestAborted);
    expect((error as RequestAborted).cause).toBe(reason);
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(String(t.fetch.mock.calls[1]![0])).toBe(
      `https://cma.example/api/v2/responses/${responseId}/events?starting_after=4`,
    );
    expect(onRecovery).toHaveBeenCalledTimes(1);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(events().slice(0, 5));
  });

  it('keeps an active replay open past 120 seconds and completes once', async () => {
    vi.useFakeTimers();
    const t = harness();
    const frames = events();
    const encoder = new TextEncoder();
    let replay!: ReadableStreamDefaultController<Uint8Array>;
    t.fetch.mockResolvedValueOnce(sse(wire(frames.slice(0, 2)))).mockResolvedValueOnce(
      sse(
        new ReadableStream<Uint8Array>({
          start: (controller) => {
            replay = controller;
          },
        }),
      ),
    );
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent });
    const assertion = expect(outcome).resolves.toEqual(completed);

    await vi.advanceTimersByTimeAsync(60_000);
    replay.enqueue(encoder.encode(wire(frames.slice(2, 5))));
    await vi.advanceTimersByTimeAsync(0);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames.slice(0, 5));
    setTimeout(() => {
      replay.enqueue(encoder.encode(wire(frames.slice(5))));
      replay.close();
    }, 61_000);
    await Promise.all([vi.advanceTimersByTimeAsync(61_000), assertion]);

    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(String(t.fetch.mock.calls[1]![0])).toContain('starting_after=1');
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('expires 120 seconds after the last acknowledgement even with heartbeats', async () => {
    vi.useFakeTimers();
    const t = harness();
    const frames = events();
    const encoder = new TextEncoder();
    let replay!: ReadableStreamDefaultController<Uint8Array>;
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(
      sse(
        new ReadableStream<Uint8Array>({
          start: (controller) => {
            replay = controller;
          },
        }),
      ),
    );
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent });
    const finished = vi.fn();
    const rejection = outcome.catch((error: unknown) => {
      finished();
      return error;
    });

    await vi.advanceTimersByTimeAsync(60_000);
    replay.enqueue(encoder.encode(wire(frames.slice(5, 6))));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(finished).not.toHaveBeenCalled();
    replay.enqueue(encoder.encode(': keepalive\n\n'));
    await vi.advanceTimersByTimeAsync(59_999);
    expect(finished).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);

    expect(await rejection).toBeInstanceOf(TimeoutError);
    expect(t.onEvent.mock.calls.map(([event]) => event)).toEqual(frames.slice(0, 6));
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('does not renew the deadline while the consumer is still acknowledging a frame', async () => {
    vi.useFakeTimers();
    const t = harness();
    const frames = events();
    const onEvent = vi.fn(async (event: { sequence_number: number }) => {
      if (event.sequence_number === 5) await new Promise<void>(() => {});
    });
    t.fetch.mockResolvedValueOnce(prefix()).mockResolvedValueOnce(
      sse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            setTimeout(
              () => controller.enqueue(new TextEncoder().encode(wire(frames.slice(5, 6)))),
              60_000,
            );
          },
        }),
      ),
    );
    const outcome = t.client.responsesV2.create(request, { onEvent });
    const rejected = outcome.catch((error: unknown) => error);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(await rejected).toBeInstanceOf(TimeoutError);
    expect(onEvent.mock.calls.map(([event]) => event)).toEqual(frames.slice(0, 6));
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('bounds a recovery body that delivers no frames', async () => {
    vi.useFakeTimers();
    const t = harness();
    t.fetch
      .mockResolvedValueOnce(prefix())
      .mockResolvedValueOnce(sse(new ReadableStream({ pull: () => new Promise(() => {}) })));
    const outcome = t.client.responsesV2.create(request, { onEvent: t.onEvent });
    const assertion = expect(outcome).rejects.toBeInstanceOf(TimeoutError);
    await vi.advanceTimersByTimeAsync(120_000);
    await assertion;
    expect(methods(t.fetch)).toEqual(['POST', 'GET']);
  });
});
