import { ApiError, TransportError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { conversationFromTranscript } from '../conversation';
import type { ConversationState } from '../model';
import type { Connection, FollowRequest, StreamFact } from './connection';
import { Following, type StreamState } from './following';
import { SETTLED_MS } from './limits';

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

interface Attempt {
  readonly at: number;
  readonly from: number;
  readonly accept: () => void;
  readonly event: (change?: Partial<ConversationState>) => void;
  readonly close: () => void;
  readonly fail: (error: unknown) => void;
}

/** A server that does nothing by itself, and every attempt that reached it. */
function start() {
  let conversation: ConversationState = {
    ...conversationFromTranscript({ agentId: 'agt_1', turns: [], throughSeq: 0 }),
    activeRunId: '1',
  };
  const attempts: Attempt[] = [];
  const shown: string[] = [];
  const reconnected = vi.fn();
  const began = performance.now();
  const now = () => performance.now() - began;
  const follow = ({ signal, from }: FollowRequest, report: (fact: StreamFact) => void) =>
    new Promise<void>((close, fail) => {
      signal.addEventListener('abort', () => fail(signal.reason), { once: true });
      attempts.push({
        at: now(),
        from: from.cursor,
        accept: () => report({ type: 'accepted' }),
        event: (change) =>
          report({
            type: 'event',
            change: (current) => ({ ...current, cursor: current.cursor + 1, ...change }),
          }),
        close,
        fail,
      });
    });
  const following = new Following({ follow } as unknown as Connection, {
    conversation: () => conversation,
    report: (fact) => (conversation = fact.change?.(conversation, 'complete') ?? conversation),
    changed: (stream: StreamState) => shown.push(`${now()} ${stream}`),
    reconnected,
  });
  const visit = new AbortController();
  const result: { end?: unknown } = {};
  following.run(visit.signal).then(
    () => (result.end = 'stopped'),
    (error: unknown) => (result.end = error),
  );
  return {
    attempts,
    shown,
    following,
    reconnected,
    visit,
    result,
    wait: (ms: number) => vi.advanceTimersByTimeAsync(ms),
    last: () => attempts.at(-1)!,
    times: () => attempts.map(({ at }) => at),
  };
}

const refused = new TransportError('connection closed');

it('shows one steady notice while the server accepts and closes at once, five times', async () => {
  const h = start();
  h.last().accept();
  h.last().close();
  for (let count = 0; count < 5; count += 1) {
    const before = h.attempts.length;
    while (h.attempts.length === before) await h.wait(50);
    h.last().accept();
    h.last().close();
  }
  expect(h.shown).toEqual(['0 open', `${SETTLED_MS} lost`]);
  while (h.attempts.length === 6) await h.wait(50);
  h.last().accept();
  expect(h.shown).toHaveLength(2);
  h.last().event();
  expect(h.shown.at(-1)).toMatch(/open$/);
  expect(h.shown).toHaveLength(3);
});

it('does not show the notice while a new connection is open but still silent', async () => {
  const h = start();
  h.last().accept();
  h.last().close();
  await h.wait(250);
  h.last().accept();
  await h.wait(60_000);
  expect(h.shown).toEqual(['0 open']);
});

it('shows the notice at once if that silent connection closes after the time is over', async () => {
  const h = start();
  h.last().accept();
  h.last().close();
  await h.wait(250);
  await h.wait(1000);
  h.last().accept();
  await h.wait(SETTLED_MS - 1);
  h.last().close();
  await h.wait(0);
  expect(h.shown).toEqual(['0 open', `${250 + 1000 + SETTLED_MS - 1} lost`]);
});

it('takes the notice back once a silent connection has stayed open', async () => {
  const h = start();
  h.last().fail(refused);
  await h.wait(250);
  h.last().fail(refused);
  await h.wait(500);
  h.last().fail(refused);
  await h.wait(1000);
  h.last().fail(refused);
  await h.wait(2000);
  expect(h.shown).toEqual([`${SETTLED_MS} lost`]);
  h.last().accept();
  await h.wait(SETTLED_MS);
  expect(h.shown).toEqual([`${SETTLED_MS} lost`, `${3750 + SETTLED_MS} open`]);
});

it('waits longer after each attempt that brought nothing, and starts anew after an event', async () => {
  const h = start();
  for (let count = 0; count < 8; count += 1) {
    h.last().fail(refused);
    await h.wait(count < 6 ? 250 * 2 ** count : 8000);
  }
  expect(h.times()).toEqual([0, 250, 750, 1750, 3750, 7750, 15_750, 23_750, 31_750]);
  h.last().accept();
  h.last().event();
  h.last().close();
  await h.wait(250);
  expect(h.times().at(-1)).toBe(32_000);
  expect(h.last().from).toBe(1);
});

it('does not connect before the time the server named, also after a hint', async () => {
  const h = start();
  const busy = new ApiError(429, 'Busy', 'rate_limited', undefined, 20_000);
  h.last().fail(busy);
  await h.wait(1000);
  h.following.hurry();
  await h.wait(18_999);
  expect(h.attempts).toHaveLength(1);
  await h.wait(1);
  expect(h.attempts).toHaveLength(2);
});

it('connects at once after a hint, and keeps the regular attempt if that brings nothing', async () => {
  const h = start();
  for (let count = 0; count < 5; count += 1) {
    h.last().close();
    await h.wait(250 * 2 ** count);
  }
  h.last().close();
  await h.wait(1000);
  h.following.hurry();
  await h.wait(0);
  expect(h.times().at(-1)).toBe(8750);
  h.last().close();
  await h.wait(6999);
  expect(h.attempts).toHaveLength(7);
  await h.wait(1);
  expect(h.times().at(-1)).toBe(15_750);
});

it('remembers for one wait that the reply has ended, while the stream is still open', async () => {
  const h = start();
  h.following.hurry(true);
  await h.wait(1000);
  expect(h.attempts).toHaveLength(1);
  h.last().event();
  h.last().close();
  await h.wait(0);
  expect(h.times()).toEqual([0, 1000]);
  h.last().close();
  await h.wait(249);
  expect(h.attempts).toHaveLength(2);
  await h.wait(1);
  expect(h.times()).toEqual([0, 1000, 1250]);
});

it.each([
  ['the stream brings the end of the reply itself', true],
  ['a command was only accepted', false],
])('waits as usual when %s', async (_, ended) => {
  const h = start();
  h.following.hurry(ended);
  h.last().event(ended ? { activeRunId: undefined } : undefined);
  h.last().close();
  await h.wait(249);
  expect(h.attempts).toHaveLength(1);
  await h.wait(1);
  expect(h.attempts).toHaveLength(2);
});

it('does not shorten a time that the server names after the hint', async () => {
  const h = start();
  h.following.hurry(true);
  h.last().fail(new ApiError(429, 'Busy', 'rate_limited', undefined, 20_000));
  await h.wait(19_999);
  expect(h.attempts).toHaveLength(1);
  await h.wait(1);
  expect(h.attempts).toHaveLength(2);
});

it('ends with a refusal that no repetition changes', async () => {
  const h = start();
  const error = new ApiError(400, 'Wrong position');
  h.last().fail(error);
  await h.wait(60_000);
  expect(h.result.end).toBe(error);
  expect(h.attempts).toHaveLength(1);
});

it('stops everything with its signal', async () => {
  const h = start();
  h.last().close();
  h.visit.abort();
  await h.wait(60_000);
  expect(h.result.end).toBe('stopped');
  expect(h.attempts).toHaveLength(1);
  expect(h.shown).toEqual([]);
  expect(vi.getTimerCount()).toBe(0);
});

it('keeps the time the server named while nobody follows', async () => {
  const h = start();
  h.last().fail(new ApiError(429, 'Busy', undefined, undefined, 20_000));
  await h.wait(5000);
  h.visit.abort();
  await h.wait(5000);
  const next = new AbortController();
  void h.following.run(next.signal);
  await h.wait(SETTLED_MS);
  expect(h.shown).toEqual(['2500 lost', '12500 lost']);
  await h.wait(10_000 - SETTLED_MS - 1);
  expect(h.times()).toEqual([0]);
  await h.wait(1);
  expect(h.times()).toEqual([0, 20_000]);
  next.abort();
});

it('connects at once after a pause in which nothing was lost', async () => {
  const h = start();
  h.last().accept();
  await h.wait(1000);
  h.visit.abort();
  await h.wait(1000);
  const next = new AbortController();
  void h.following.run(next.signal);
  expect(h.times()).toEqual([0, 2000]);
  next.abort();
});

it('does not let a run that has ended change the next one', async () => {
  const h = start();
  h.last().accept();
  h.visit.abort();
  // The next run begins before the first one has noticed its end.
  const next = new AbortController();
  void h.following.run(next.signal);
  await h.wait(1000);
  h.last().close();
  await h.wait(100);
  h.following.hurry();
  await h.wait(0);
  expect(h.times()).toEqual([0, 0, 1100]);
  next.abort();
});

it('reports a new connection only after a loss, and only once it is accepted', async () => {
  const h = start();
  h.last().accept();
  h.last().close();
  await h.wait(250);
  h.last().fail(refused);
  await h.wait(500);
  expect(h.attempts).toHaveLength(3);
  expect(h.reconnected).not.toHaveBeenCalled();
  h.last().accept();
  expect(h.reconnected).toHaveBeenCalledOnce();
  h.visit.abort();
});

it.each([
  ['shortest', 0, [250, 500, 1000, 2000, 4000, 8000, 8000]],
  ['longest', 0.999, [313, 625, 1250, 2500, 4999, 8999, 8999]],
])('waits at the %s end of each interval', async (_, random, waits) => {
  vi.mocked(Math.random).mockReturnValue(random);
  const h = start();
  for (const wait of waits) {
    h.last().close();
    await h.wait(wait - 1);
    const before = h.attempts.length;
    await h.wait(1);
    expect(h.attempts).toHaveLength(before + 1);
  }
  h.visit.abort();
});
