import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, type V2AgentCursor } from '@cma/client';
import { cursor, harness } from './controller.fixture';
import { deferred } from './load.test.fixture';
import { followV2Agent } from './replay';
import { StopObservation } from './stopObservation';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(1);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function fixture() {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const stop = new StopObservation(vi.fn(() => true));
  const receipt = {
    journal: session.journal,
    commandId: 'cmd_stop',
    responseId: 'resp_1',
    turnSequence: 1,
  };
  const abort = new AbortController();
  return { h, session, stop, receipt, abort };
}

it.each(['before-wait', 'during-wait'])(
  'coalesces completion %s and resumes from the applied cursor',
  async (when) => {
    const { session, stop, receipt, abort } = await fixture();
    const stream = deferred<void>();
    const events = vi
      .spyOn(session.events, 'events')
      .mockImplementationOnce(async (_id, options) => {
        await options.onCursor?.(cursor(3) as V2AgentCursor);
        await stream.promise;
      })
      .mockResolvedValue(undefined);
    const following = followV2Agent(
      session,
      cursor(2),
      abort.signal,
      vi.fn(),
      vi.fn(),
      undefined,
      stop,
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(events).toHaveBeenCalledOnce();
    const first = events.mock.calls[0]![1];
    if (when === 'before-wait') {
      stop.completed(receipt);
      expect(first.signal?.aborted).toBe(false);
      expect(events).toHaveBeenCalledOnce();
    }
    stream.resolve();
    await vi.advanceTimersByTimeAsync(0);
    if (when === 'during-wait') {
      expect(events).toHaveBeenCalledOnce();
      stop.completed(receipt);
      await vi.advanceTimersByTimeAsync(0);
    }
    expect(events).toHaveBeenCalledTimes(2);
    expect(events.mock.calls[1]![1].afterCursor).toBe(cursor(3));
    stop.completed(receipt);
    await vi.advanceTimersByTimeAsync(100);
    expect(events).toHaveBeenCalledTimes(2);
    abort.abort();
    await following;
  },
);

it.each([429, 503])('keeps a %i cooldown even with a queued completion hint', async (status) => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const { session, stop, receipt, abort } = await fixture();
  const events = vi
    .spyOn(session.events, 'events')
    .mockRejectedValue(new ApiError(status, 'Busy', undefined, undefined, 4000));
  const following = followV2Agent(
    session,
    cursor(2),
    abort.signal,
    vi.fn(),
    vi.fn(),
    undefined,
    stop,
  );
  await vi.advanceTimersByTimeAsync(0);
  stop.completed(receipt);
  await vi.advanceTimersByTimeAsync(3999);
  expect(events).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(1);
  expect(events).toHaveBeenCalledTimes(2);
  abort.abort();
  await following;
});

it('drops a stale completion and waits for foreground before continuing replay', async () => {
  const { session, stop, receipt, abort } = await fixture();
  const events = vi.spyOn(session.events, 'events').mockResolvedValue(undefined);
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const following = followV2Agent(
    session,
    cursor(2),
    abort.signal,
    vi.fn(),
    vi.fn(),
    undefined,
    stop,
  );
  await vi.advanceTimersByTimeAsync(0);
  hidden.mockReturnValue(true);
  stop.completed(receipt);
  await vi.advanceTimersByTimeAsync(500);
  expect(events).toHaveBeenCalledOnce();
  vi.mocked(stop.isCurrent).mockReturnValue(false);
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  await vi.advanceTimersByTimeAsync(999);
  expect(events).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(1);
  expect(events).toHaveBeenCalledTimes(3);
  expect(stop.takeIfCurrent()).toBeUndefined();
  abort.abort();
  await following;
});

it('resumes after the last applied frame when hiding aborts the current stream', async () => {
  const { h, session, stop, receipt, abort } = await fixture();
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const events = vi.spyOn(session.events, 'events');
  const applied: string[] = [];
  const following = followV2Agent(
    session,
    cursor(2),
    abort.signal,
    (frame) => {
      if (frame.type !== 'cma.agent.event') return;
      applied.push(frame.data.cursor);
      if (frame.data.cursor === cursor(3)) {
        hidden.mockReturnValue(true);
        document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
      }
    },
    vi.fn(),
    undefined,
    stop,
  );
  await vi.advanceTimersByTimeAsync(0);
  stop.completed(receipt);
  h.durable(3, { type: 'turn_cancelled', turn_sequence: 1 });
  h.durable(4, { type: 'turn_started', turn_sequence: 4 });
  await vi.advanceTimersByTimeAsync(1000);
  expect(applied).toEqual([cursor(3)]);
  expect(events).toHaveBeenCalledOnce();
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  await vi.advanceTimersByTimeAsync(1000);
  expect(events).toHaveBeenCalledTimes(2);
  expect(events.mock.calls[1]![1].afterCursor).toBe(cursor(3));
  h.durable(4, { type: 'turn_started', turn_sequence: 4 });
  await vi.advanceTimersByTimeAsync(0);
  expect(applied).toEqual([cursor(3), cursor(4)]);
  abort.abort();
  await following;
});
