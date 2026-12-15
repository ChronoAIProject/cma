import { waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Dispatch, SetStateAction } from 'react';
import { AGENT_DETAIL, AGENT_TRANSCRIPT } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import type { AgentResourceState } from './controllerTypes';
import { conversationFromTranscript } from './conversation';
import { prepareAgentSnapshot, preparationBackoff } from './preparationProgress';
import { createReadRuntime } from '../data/readRuntime';
import { watchRecovery } from '../data/readScheduler';
import { harness } from './transport/controller.fixture';

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function setup() {
  const h = harness();
  const v2 = await h.client.agentTransport!.open('agt_1');
  if (!v2) throw new Error('Expected v2 fixture');
  const firstMessage = {
    state: 'execution_observed' as const,
    queuedAt: AGENT_DETAIL.createdAt,
  };
  const detail = { ...AGENT_DETAIL, firstMessage };
  const conversation = conversationFromTranscript(AGENT_TRANSCRIPT);
  const state: { current: AgentResourceState } = {
    current: {
      status: 'ready',
      detail: { ...detail, status: 'starting' },
      workspace: workspaceFixture(),
      conversation,
      v2,
    },
  };
  const publish = vi.fn<Dispatch<SetStateAction<AgentResourceState>>>((next) => {
    state.current = typeof next === 'function' ? next(state.current) : next;
  });
  const abort = new AbortController();
  function start(onAuthorizedRead?: (startedAt: number) => void) {
    const runtime = createReadRuntime();
    return new Promise<{
      value?: Awaited<ReturnType<typeof prepareAgentSnapshot>>;
      error?: unknown;
    }>((resolve) => {
      const settle = (result: Parameters<typeof resolve>[0]) => {
        subscription.dispose();
        runtime.queryClient.clear();
        resolve(result);
      };
      let attempt = 0;
      const subscription = watchRecovery(
        runtime,
        { identity: [null, 0, 'manager', 'agent', 'agt_1', 'preparation'] },
        async (signal) => {
          try {
            const value = await prepareAgentSnapshot(
              h.client,
              'agt_1',
              signal,
              state.current,
              (detail) =>
                publish((current) =>
                  current.status === 'ready' ? { ...current, detail } : current,
                ),
              onAuthorizedRead,
            );
            if (!value) return { next: preparationBackoff(attempt++), cooldown: 1000 };
            settle({ value });
          } catch (error) {
            if (!signal.aborted) settle({ error });
          }
        },
      );
      abort.signal.addEventListener('abort', () => settle({ error: abort.signal.reason }), {
        once: true,
      });
    });
  }
  h.currentUser.mockClear();
  return { ...h, state, detail, conversation, publish, abort, start };
}

it('reports the start of a successful exact Agent read and rejects a different resource', async () => {
  const h = await setup();
  const read = deferred<typeof h.detail>();
  const clock = vi.spyOn(performance, 'now').mockReturnValue(100);
  const agent = vi.spyOn(h.client, 'readAgent').mockReturnValueOnce(read.promise);
  const observed = vi.fn();
  const result = h.start(observed);
  await waitFor(() => expect(agent).toHaveBeenCalledOnce());
  expect(observed).not.toHaveBeenCalled();
  clock.mockReturnValue(200);
  read.resolve({ ...h.detail, status: 'starting' });
  await waitFor(() => expect(observed).toHaveBeenCalledExactlyOnceWith(100));
  h.abort.abort();
  await result;

  const other = await setup();
  vi.spyOn(other.client, 'readAgent').mockResolvedValue({ ...other.detail, id: 'another-agent' });
  observed.mockClear();
  expect((await other.start(observed)).error).toBeInstanceOf(Error);
  expect(observed).not.toHaveBeenCalled();
});

it.each(['alice', 'bob'])(
  'uses one fresh account read for readiness publication and snapshot entry, then rechecks before returning history (%s)',
  async (finalOwner) => {
    const h = await setup();
    const transition = deferred<string | undefined>();
    const final = deferred<string | undefined>();
    const history = deferred<typeof AGENT_TRANSCRIPT>();
    h.currentUser
      .mockResolvedValueOnce('alice')
      .mockReturnValueOnce(transition.promise)
      .mockReturnValueOnce(final.promise);
    const readAgent = vi.spyOn(h.client, 'readAgent').mockResolvedValue(h.detail);
    vi.mocked(h.client.readAgentTranscript).mockReturnValue(history.promise);
    const result = h.start();
    await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(2));
    expect(readAgent).toHaveBeenCalledOnce();
    expect(h.publish).not.toHaveBeenCalled();
    expect(h.snapshot).not.toHaveBeenCalled();

    transition.resolve('alice');
    await waitFor(() => expect(h.snapshot).toHaveBeenCalledOnce());
    expect(readAgent).toHaveBeenCalledTimes(2);
    expect(h.currentUser).toHaveBeenCalledTimes(2);
    expect(h.publish).toHaveBeenCalledOnce();
    expect(h.state.current).toMatchObject({ status: 'ready', detail: h.detail });
    if (h.state.current.status !== 'ready') throw new Error('Expected ready state');
    expect(h.state.current.conversation).toBe(h.conversation);

    history.resolve({ agentId: 'agt_1', throughSeq: 0, turns: [] });
    await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(3));
    final.resolve(finalOwner);
    const completed = await result;
    if (finalOwner === 'alice') {
      expect(completed.error).toBeUndefined();
      expect(completed.value?.detail).toEqual(h.detail);
      expect(completed.value?.v2).not.toBe(h.state.current.v2);
      expect(completed.value?.v2?.journal).toBe(h.state.current.v2?.journal);
    } else {
      expect(completed.value).toBeUndefined();
      expect(completed.error).toBeInstanceOf(Error);
    }
  },
);

it('refuses readiness publication and snapshot reads if the account changes during the transition', async () => {
  const h = await setup();
  h.currentUser.mockResolvedValueOnce('alice').mockResolvedValueOnce('bob');
  const readAgent = vi.spyOn(h.client, 'readAgent').mockResolvedValue(h.detail);
  const result = await h.start();
  expect(result.value).toBeUndefined();
  expect(result.error).toBeInstanceOf(Error);
  expect(readAgent).toHaveBeenCalledOnce();
  expect(h.publish).not.toHaveBeenCalled();
  expect(h.snapshot).not.toHaveBeenCalled();
});

it('backs off unchanged preparation, suspends hidden reads and stops after Ready', async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0.5);
  const h = await setup();
  const read = vi
    .spyOn(h.client, 'readAgent')
    .mockResolvedValue({ ...h.detail, status: 'starting' });
  const completed = h.start();
  await vi.advanceTimersByTimeAsync(30000);
  expect(read.mock.calls.length).toBeLessThanOrEqual(9);
  expect(h.snapshot).not.toHaveBeenCalled();
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  const count = read.mock.calls.length;
  await vi.advanceTimersByTimeAsync(30000);
  expect(read).toHaveBeenCalledTimes(count);
  read.mockResolvedValue(h.detail);
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
  await vi.advanceTimersByTimeAsync(1000);
  expect((await completed).value?.detail.status).toBe('ready');
  const finished = read.mock.calls.length;
  await vi.advanceTimersByTimeAsync(30000);
  expect(read).toHaveBeenCalledTimes(finished);
});

it('does not reload history while first-message delivery stays unchanged', async () => {
  vi.useFakeTimers();
  const h = await setup();
  if (h.state.current.status !== 'ready') throw new Error('Expected ready fixture');
  h.state.current = { ...h.state.current, detail: h.detail };
  vi.spyOn(h.client, 'readAgent').mockResolvedValue(h.detail);
  const completed = h.start();
  await vi.advanceTimersByTimeAsync(30000);
  expect(h.snapshot).not.toHaveBeenCalled();
  h.abort.abort();
  expect((await completed).error).toBe(h.abort.signal.reason);
});

it('bounds the scheduler preparation backoff to 5.5 seconds', () => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  expect([0, 1, 2, 3, 50].map(preparationBackoff)).toEqual([900, 1800, 3600, 4500, 4500]);
  vi.mocked(Math.random).mockReturnValue(1);
  expect(preparationBackoff(50)).toBe(5500);
});

it('advances a five-second preparation wait to one second despite repeated hints', async () => {
  vi.useFakeTimers();
  const runtime = createReadRuntime();
  const followup = deferred<undefined>();
  const read = vi
    .fn()
    .mockResolvedValueOnce({ next: 5_000, cooldown: 1_000 })
    .mockReturnValueOnce(followup.promise);
  const watcher = watchRecovery(
    runtime,
    { identity: [null, 0, 'manager', 'agent', 'agt_1', 'preparation'] },
    read,
  );
  const advance = (ms: number) => vi.advanceTimersByTimeAsync(ms);

  try {
    await advance(0);
    expect(read).toHaveBeenCalledOnce();
    for (let index = 0; index < 9; index++) {
      watcher.refresh('event');
      await advance(100);
    }
    watcher.refresh('event');
    await advance(99);
    expect(read).toHaveBeenCalledOnce();
    await advance(1);
    expect(read).toHaveBeenCalledTimes(2);

    watcher.refresh('event');
    await advance(4_000);
    expect(read).toHaveBeenCalledTimes(2);
    followup.resolve(undefined);
    await advance(5_000);
    expect(read).toHaveBeenCalledTimes(2);
  } finally {
    watcher.dispose();
    runtime.queryClient.clear();
  }
});
