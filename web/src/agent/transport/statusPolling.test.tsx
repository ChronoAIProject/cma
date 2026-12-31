import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ReadRuntimeProvider } from '../../data/QueryIdentityProvider';
import { createReadRuntime } from '../../data/readRuntime';
import { deferred } from '../../data/testing/deferred.test-support';
import { AgentV2Session } from './client';
import { harness, json, queuedPage } from './controller.fixture';
import { agentTransportJournal } from './journal';
import { useQueuedInputs } from './queuedInputsStatus';
import { useControlStatus } from './controlStatus';
import { commandStatus } from './controls.fixture';

// Keep polling's identity checks independent of the command-review observer.
vi.mock(import('./commandReviews'), () => {
  const reviews = { current: undefined, setRevision: vi.fn() };
  return { useCommandReviews: () => reviews };
});

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const unchangedIdentity = () => false;
const unavailable = (status: number) =>
  json(
    { error: { type: 'server_error', code: 'unavailable', message: 'Unavailable', param: null } },
    status,
  );
function fixture() {
  const h = harness();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const session = new AgentV2Session(h.sdk, journal, 'alice', {
    storage: sessionStorage,
    currentUser: h.currentUser,
  });
  return { ...h, journal, session };
}

it.each(['hint', 'refresh', 'remote', 'idle'] as const)(
  'preserves queue discovery across account suspension and reconnect (%s)',
  async (work) => {
    const h = fixture();
    const runtime = createReadRuntime();
    const { queryClient } = runtime;
    const hook = renderHook(
      ({ enabled, revision }) =>
        useQueuedInputs(h.session, enabled, false, revision, unchangedIdentity),
      {
        initialProps: { enabled: true, revision: '0' },
        wrapper: ({ children }) => (
          <ReadRuntimeProvider runtime={runtime}>{children}</ReadRuntimeProvider>
        ),
      },
    );
    try {
      await advance(0);
      expect(h.listQueued).toHaveBeenCalledOnce();
      const row = () => json(queuedPage('Queued before suspension'));
      const late = deferred<Response>();
      const revision = work === 'hint' ? '1' : '0';
      if (work !== 'idle') h.listQueued.mockImplementation(async () => row());
      if (work === 'hint') hook.rerender({ enabled: true, revision });
      if (work === 'refresh') {
        h.listQueued.mockReturnValueOnce(late.promise);
        act(() => hook.result.current.refresh());
        await advance(0);
        expect(h.listQueued).toHaveBeenCalledTimes(2);
      }

      act(() => window.dispatchEvent(new Event('offline')));
      await act(async () => {
        await queryClient.cancelQueries();
        await queryClient.invalidateQueries({ refetchType: 'none' });
      });
      hook.rerender({ enabled: false, revision });
      late.resolve(json(queuedPage('Retired reply')));
      await advance(3000);
      expect(hook.result.current.items).toEqual([]);
      expect(h.listQueued).toHaveBeenCalledTimes(work === 'refresh' ? 2 : 1);

      act(() => window.dispatchEvent(new Event('online')));
      hook.rerender({ enabled: true, revision });
      await advance(100);
      expect(h.listQueued).toHaveBeenCalledTimes(work === 'refresh' ? 3 : 2);
      expect(hook.result.current.items.map(({ input }) => input)).toEqual(
        work === 'idle' ? [] : ['Queued before suspension'],
      );
      expect(h.post).not.toHaveBeenCalled();
      if (work === 'idle') {
        await advance(60_000);
        expect(h.listQueued).toHaveBeenCalledTimes(2);
      }
    } finally {
      act(() => window.dispatchEvent(new Event('online')));
      hook.unmount();
      queryClient.clear();
    }
  },
);

it('lists once per return after a completed send and stops polling an empty queue', async () => {
  const h = fixture();
  const hook = renderHook(
    ({ enabled }) => useQueuedInputs(h.session, enabled, false, 'settled', unchangedIdentity, 1),
    { initialProps: { enabled: true } },
  );
  await advance(0);
  for (let gap = 1; gap <= 3; gap += 1) {
    hook.rerender({ enabled: false });
    await advance(60_000);
    expect(h.listQueued).toHaveBeenCalledTimes(gap);
    hook.rerender({ enabled: true });
    await advance(0);
    hook.rerender({ enabled: true });
    await advance(60_000);
    expect(h.listQueued).toHaveBeenCalledTimes(gap + 1);
  }
  expect(h.post).not.toHaveBeenCalled();
});

it('publishes the authorized list while an unrelated command status is held', async () => {
  const h = fixture();
  h.journal.queuedInputs.remember(['cmd_unrelated']);
  const status = deferred<never>();
  const readCommand = vi.spyOn(h.session.responses, 'readCommand').mockReturnValue(status.promise);
  h.listQueued.mockImplementation(async () => json(queuedPage('Discovered before status')));
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '', unchangedIdentity));
  await advance(0);
  expect(readCommand).toHaveBeenCalledOnce();
  expect(hook.result.current.items.map(({ input }) => input)).toEqual(['Discovered before status']);
  expect(h.post).not.toHaveBeenCalled();
});

it('joins concurrent explicit refreshes and reads again on the next click', async () => {
  const h = fixture();
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '', unchangedIdentity));
  await advance(0);
  const held = deferred<Response>();
  h.listQueued.mockReturnValueOnce(held.promise);
  act(() => hook.result.current.refresh());
  await advance(0);
  act(() => hook.result.current.refresh());
  await act(async () => held.resolve(json({ ...queuedPage(), data: [] })));
  await advance(300);
  expect(h.listQueued).toHaveBeenCalledTimes(2);
  act(() => hook.result.current.refresh());
  await advance(0);
  expect(h.listQueued).toHaveBeenCalledTimes(3);
});

it.each(['hint', 'focus', 'visibility', 'refresh'])(
  'recovers queue discovery after a compatibility 404 through %s without remounting',
  async (trigger) => {
    const h = fixture();
    h.listQueued.mockImplementationOnce(async () => unavailable(404));
    const hook = renderHook(
      ({ revision }) => useQueuedInputs(h.session, true, true, revision, unchangedIdentity),
      { initialProps: { revision: '0' } },
    );
    await advance(1000);
    expect(h.listQueued).toHaveBeenCalledTimes(1);
    expect(hook.result.current.error).toBeUndefined();
    h.listQueued.mockImplementation(async () => json(queuedPage('Discovered after deployment')));
    if (trigger === 'hint') hook.rerender({ revision: '1' });
    else if (trigger === 'refresh') act(() => hook.result.current.refresh());
    else if (trigger === 'focus') act(() => window.dispatchEvent(new Event('focus')));
    else {
      const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
      act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
      visibility.mockReturnValue('visible');
      act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
    }
    await advance(trigger === 'refresh' ? 100 : 1000);
    expect(h.listQueued).toHaveBeenCalledTimes(2);
    expect(hook.result.current.items[0]?.input).toBe('Discovered after deployment');
    expect(h.currentUser).toHaveBeenCalledTimes(3);
    expect(h.post).not.toHaveBeenCalled();
    hook.unmount();
  },
);

it.each(['turn', 'request'])(
  'retains a compatibility retry when an early %s refresh precedes the only stream hint',
  async (trigger) => {
    const h = fixture();
    h.listQueued.mockImplementationOnce(async () => unavailable(404));
    const hook = renderHook(
      ({ revision, active, request }) =>
        useQueuedInputs(h.session, true, active, revision, unchangedIdentity, request),
      { initialProps: { revision: '0', active: false, request: 0 } },
    );
    await advance(0);
    expect(h.listQueued).toHaveBeenCalledTimes(1);
    h.listQueued.mockImplementation(async () => json(queuedPage('Discovered after deployment')));
    hook.rerender({
      revision: '0',
      active: trigger === 'turn',
      request: trigger === 'request' ? 1 : 0,
    });
    await advance(50);
    hook.rerender({
      revision: '1',
      active: trigger === 'turn',
      request: trigger === 'request' ? 1 : 0,
    });
    await advance(4950);
    expect(h.listQueued.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(h.listQueued.mock.calls.length).toBeLessThanOrEqual(3);
    expect(hook.result.current.items[0]?.input).toBe('Discovered after deployment');
    expect(h.post).not.toHaveBeenCalled();
    hook.unmount();
  },
);

it.each(['hint', 'refresh'])(
  'retains a queue and real failure through a compatibility 404, then recovers on %s',
  async (trigger) => {
    const h = fixture();
    h.listQueued
      .mockImplementationOnce(async () => json(queuedPage('Retained message')))
      .mockImplementationOnce(async () => unavailable(503))
      .mockImplementationOnce(async () => unavailable(404))
      .mockImplementation(async () => json(queuedPage('Current message', 8)));
    const hook = renderHook(
      ({ revision }) => useQueuedInputs(h.session, true, true, revision, unchangedIdentity),
      { initialProps: { revision: '0' } },
    );
    await advance(6000);
    expect(h.listQueued).toHaveBeenCalledTimes(3);
    expect(hook.result.current.items[0]?.input).toBe('Retained message');
    expect(hook.result.current.error).toContain('could not be refreshed');
    await advance(29000);
    expect(h.listQueued).toHaveBeenCalledTimes(3);
    if (trigger === 'hint') hook.rerender({ revision: '1' });
    else act(() => hook.result.current.refresh());
    await advance(trigger === 'refresh' ? 100 : 0);
    expect(h.listQueued).toHaveBeenCalledTimes(4);
    expect(hook.result.current.items[0]?.input).toBe('Current message');
    expect(hook.result.current.error).toBeUndefined();
    expect(h.currentUser).toHaveBeenCalledTimes(6);
    expect(h.post).not.toHaveBeenCalled();
    hook.unmount();
  },
);

it('recovers a compatibility 404 on a slow timer without a stream event or remount', async () => {
  const h = fixture();
  h.listQueued.mockImplementationOnce(async () => unavailable(404));
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', unchangedIdentity));
  await advance(29999);
  expect(h.listQueued).toHaveBeenCalledTimes(1);
  await advance(1);
  expect(h.listQueued).toHaveBeenCalledTimes(2);
  expect(hook.result.current.error).toBeUndefined();
  hook.unmount();
});

it('uses a slow fallback for an empty active queue and stays idle after the turn ends', async () => {
  const h = fixture();
  const hook = renderHook(
    ({ active }) => useQueuedInputs(h.session, true, active, '0', unchangedIdentity),
    { initialProps: { active: true } },
  );
  await advance(60000);
  expect(h.listQueued).toHaveBeenCalledTimes(7);
  expect(h.currentUser).toHaveBeenCalledTimes(14);
  hook.rerender({ active: false });
  await advance(100);
  const count = h.listQueued.mock.calls.length;
  await advance(60000);
  expect(h.listQueued).toHaveBeenCalledTimes(count);
  hook.unmount();
});

it('keeps the empty queue cadence under stream hints and refreshes after submission', async () => {
  const h = fixture();
  const hook = renderHook(
    ({ revision, request }) =>
      useQueuedInputs(h.session, true, true, revision, unchangedIdentity, request),
    { initialProps: { revision: '0', request: 0 } },
  );
  await advance(0);
  for (let n = 1; n <= 300; n++) {
    hook.rerender({ revision: String(n), request: 0 });
    await advance(200);
  }
  expect(h.listQueued).toHaveBeenCalledTimes(7);
  expect(h.currentUser).toHaveBeenCalledTimes(14);
  h.listQueued.mockImplementation(async () => json(queuedPage('New queued message')));
  hook.rerender({ revision: '300', request: 1 });
  await advance(100);
  expect(h.listQueued).toHaveBeenCalledTimes(8);
  expect(hook.result.current.items[0]?.input).toBe('New queued message');
  expect(h.post).not.toHaveBeenCalled();
  hook.unmount();
});

it('slows unchanged nonempty queues under sustained hints and keeps post-submit discovery prompt', async () => {
  const h = fixture();
  h.listQueued.mockImplementation(async () => json(queuedPage('Waiting message')));
  const hook = renderHook(
    ({ revision, request }) =>
      useQueuedInputs(h.session, true, true, revision, unchangedIdentity, request),
    { initialProps: { revision: '0', request: 0 } },
  );
  await advance(0);
  for (let tick = 1; tick <= 180; tick++) {
    hook.rerender({ revision: String(tick), request: 0 });
    await advance(1000);
  }
  expect(h.listQueued).toHaveBeenCalledTimes(19);
  expect(hook.result.current.items[0]?.input).toBe('Waiting message');
  h.listQueued.mockImplementation(async () => json(queuedPage('New waiting message', 8)));
  hook.rerender({ revision: '180', request: 1 });
  await advance(100);
  expect(h.listQueued).toHaveBeenCalledTimes(20);
  expect(hook.result.current.items[0]?.input).toBe('New waiting message');
  hook.unmount();
});

it('keeps a post-submit refresh pending while an older queue read completes', async () => {
  const h = fixture();
  let finishRead!: (response: Response) => void;
  h.listQueued.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        finishRead = resolve;
      }),
  );
  const hook = renderHook(
    ({ request }) => useQueuedInputs(h.session, true, true, '0', unchangedIdentity, request),
    { initialProps: { request: 0 } },
  );
  await advance(0);
  expect(h.listQueued).toHaveBeenCalledOnce();
  hook.rerender({ request: 1 });
  h.listQueued.mockImplementation(async () => json(queuedPage('New queued message')));
  await act(async () => finishRead(json({ ...queuedPage(), data: [] })));
  await advance(100);
  expect(h.listQueued).toHaveBeenCalledTimes(2);
  expect(hook.result.current.items[0]?.input).toBe('New queued message');
  hook.unmount();
});

it('honors Retry-After when an older queue read refuses a pending post-submit refresh', async () => {
  vi.spyOn(Math, 'random').mockReturnValue(0);
  const h = fixture();
  let finishRead!: (response: Response) => void;
  h.listQueued.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        finishRead = resolve;
      }),
  );
  const hook = renderHook(
    ({ request }) => useQueuedInputs(h.session, true, true, '0', unchangedIdentity, request),
    { initialProps: { request: 0 } },
  );
  await advance(0);
  hook.rerender({ request: 1 });
  h.listQueued.mockImplementation(async () => json(queuedPage('New queued message')));
  await act(async () => {
    finishRead(
      Response.json(
        { error: { type: 'rate_limit_error', code: 'rate_limited', message: 'Busy', param: null } },
        { status: 429, headers: { 'Retry-After': '15' } },
      ),
    );
  });
  await advance(14_999);
  expect(h.listQueued).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.listQueued).toHaveBeenCalledTimes(2);
  expect(hook.result.current.items[0]?.input).toBe('New queued message');
  hook.unmount();
});

it('keeps error backoff and an honest error while events arrive, then recovers', async () => {
  const h = fixture();
  h.listQueued.mockImplementation(async () =>
    json(
      {
        error: { type: 'server_error', code: 'unavailable', message: 'Busy', param: null },
      },
      503,
    ),
  );
  const hook = renderHook(
    ({ revision }) => useQueuedInputs(h.session, true, true, revision, unchangedIdentity),
    { initialProps: { revision: '0' } },
  );
  await advance(0);
  for (let n = 1; n <= 100; n++) {
    hook.rerender({ revision: String(n) });
    await advance(200);
  }
  expect(h.listQueued).toHaveBeenCalledTimes(4);
  expect(hook.result.current.error).toContain('could not be refreshed');
  h.listQueued.mockImplementation(async () =>
    json({
      object: 'cma.agent.queued_inputs',
      agent_id: 'agt_1',
      data: [],
      next_after: null,
    }),
  );
  await advance(4000);
  expect(hook.result.current.error).toBeUndefined();
  hook.unmount();
});

it('never publishes queue data when the post-read identity check fails', async () => {
  const h = fixture();
  h.currentUser.mockResolvedValueOnce('alice').mockResolvedValue('another-viewer');
  const changed = vi.fn(() => true);
  const hook = renderHook(
    ({ revision }) => useQueuedInputs(h.session, true, true, revision, changed),
    { initialProps: { revision: '0' } },
  );
  await advance(0);
  hook.rerender({ revision: '1' });
  await advance(60000);
  expect(h.listQueued).toHaveBeenCalledTimes(1);
  expect(changed).toHaveBeenCalledTimes(1);
  expect(hook.result.current.items).toEqual([]);
  hook.unmount();
});

function retainControl(h: ReturnType<typeof fixture>) {
  h.journal.retainControl({
    key: 'control-key',
    responseId: 'resp_1',
    commandId: null,
    body: { command: { type: 'cancel' }, turn_sequence: 1, expected_agent_revision: 10 },
  });
  h.journal.acceptedControl('control-key', 'cmd_control');
  h.command.mockImplementation(async () => json(commandStatus(null)));
}

it('backs off an unchanged action, pauses while hidden and promptly observes completion on return', async () => {
  const h = fixture();
  retainControl(h);
  let visible = true;
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() =>
    visible ? 'visible' : 'hidden',
  );
  const hook = renderHook(() => useControlStatus(h.session, undefined, unchangedIdentity).notice);
  await advance(60000);
  expect(h.command.mock.calls.length).toBeLessThanOrEqual(10);
  expect(h.currentUser).toHaveBeenCalledTimes(2 * h.command.mock.calls.length);
  visible = false;
  act(() => document.dispatchEvent(new Event('visibilitychange', { bubbles: true })));
  const count = h.command.mock.calls.length;
  await advance(60000);
  expect(h.command).toHaveBeenCalledTimes(count);
  h.command.mockImplementation(async () => json(commandStatus(null, 1, true)));
  visible = true;
  act(() => {
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    window.dispatchEvent(new Event('focus'));
  });
  await advance(0);
  expect(h.command).toHaveBeenCalledTimes(count + 1);
  expect(hook.result.current).toBeUndefined();
  await advance(60000);
  expect(h.command).toHaveBeenCalledTimes(count + 1);
  expect(h.control).not.toHaveBeenCalled();
  hook.unmount();
});

it('does not retry a control with the wrong target or hide its error', async () => {
  const h = fixture();
  retainControl(h);
  h.command.mockImplementation(async () => json(commandStatus(null, 2)));
  const report = vi.fn();
  const live = { report, undelivered: [] };
  const hook = renderHook(() =>
    useControlStatus(h.session, undefined, unchangedIdentity, undefined, live),
  );
  await advance(60000);
  expect(h.command).toHaveBeenCalledTimes(1);
  expect(report).toHaveBeenCalledExactlyOnceWith({
    type: 'delivery',
    target: { turn: '1', responseId: 'resp_1' },
    commandId: 'cmd_control',
    result: 'unreadable',
    saved: [{ state: 'accepted', commandId: 'cmd_control', revision: 10 }],
  });
  hook.unmount();
});
