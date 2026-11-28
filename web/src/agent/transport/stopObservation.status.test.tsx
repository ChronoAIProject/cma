import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import { AgentV2Session } from './client';
import { useControlStatus } from './controlStatus';
import { commandStatus } from './controls.fixture';
import { harness, json } from './controller.fixture';
import { agentTransportJournal } from './journal';
import { deferred } from './load.test.fixture';
import { StopObservation } from './stopObservation';
import type { ConversationState } from '../model';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const advance = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const target = { commandId: 'cmd_1', responseId: 'resp_1', turnSequence: 1 };
const ignoreIdentityChange = () => false;

function fixture() {
  const h = harness();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  journal.retainControl({
    key: 'original',
    responseId: target.responseId,
    commandId: null,
    body: { command: { type: 'cancel' }, turn_sequence: 1, expected_agent_revision: 10 },
  });
  journal.acceptedControl('original', 'cmd_control');
  const session = new AgentV2Session(h.sdk, journal, 'alice', {
    storage: sessionStorage,
    currentUser: h.currentUser,
  });
  const isCurrent = vi.fn(() => true);
  const stop = new StopObservation(isCurrent);
  h.command.mockImplementation(async () => json(commandStatus(null)));
  return { ...h, session, journal, stop, isCurrent };
}

it.each(['identity', 'get'])('aborts the sibling if the private %s read fails', async (failure) => {
  const h = fixture();
  const authorize = vi.spyOn(h.session, 'authorize').mockImplementation(async () => {
    if (failure === 'identity') throw new Error('Identity rejected');
    await new Promise<void>(() => undefined);
  });
  const read = vi.spyOn(h.session.responses, 'readCommand').mockImplementation(async () => {
    if (failure === 'get') throw new Error('Read rejected');
    return new Promise(() => undefined);
  });
  const hook = renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
  await advance();
  expect(authorize).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(1);
  expect(authorize.mock.calls[0]?.[0]?.aborted).toBe(true);
  expect(read.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
  expect(hook.result.current.notice).toContain('status is unavailable');
  expect(h.stop.takeIfCurrent()).toBeUndefined();
  hook.unmount();
});

it.each(['revoked', 'next-turn', 'replacement', 'epoch', 'abort'])(
  'holds completion private through the post-read identity check (%s)',
  async (change) => {
    const h = fixture();
    const first = deferred<void>();
    const last = deferred<void>();
    h.command.mockImplementation(async () => json(commandStatus(null, 1, true)));
    const authorize = vi
      .spyOn(h.session, 'authorize')
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(last.promise);
    const completed = vi.spyOn(h.stop, 'completed');
    const hook = renderHook(() =>
      useControlStatus(h.session, target, ignoreIdentityChange, h.stop),
    );
    await advance();
    expect(h.command).toHaveBeenCalledOnce();
    expect(authorize).toHaveBeenCalledOnce();
    expect(completed).not.toHaveBeenCalled();
    await act(async () => first.resolve());
    expect(authorize).toHaveBeenCalledTimes(2);
    expect(completed).not.toHaveBeenCalled();
    if (change === 'next-turn') h.isCurrent.mockReturnValue(false);
    if (change === 'replacement') {
      h.journal.retainControl({ ...h.journal.readControl()!, key: 'replacement', commandId: null });
      h.journal.acceptedControl('replacement', 'cmd_next');
    }
    if (change === 'epoch') h.journal.invalidate();
    if (change === 'abort') hook.unmount();
    await act(async () => {
      if (change === 'revoked') last.reject(new Error('Revoked'));
      else last.resolve();
    });
    expect(completed).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
  },
);

it('keeps a delayed command read single-flight across focus hints', async () => {
  const h = fixture();
  const first = deferred<Response>();
  h.command.mockReturnValueOnce(first.promise);
  const hook = renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
  await advance(100);
  act(() => window.dispatchEvent(new Event('focus')));
  await advance(150);
  expect(h.command).toHaveBeenCalledOnce();
  await act(async () => first.resolve(json(commandStatus(null))));
  await advance(249);
  expect(h.command).toHaveBeenCalledOnce();
  await advance(1);
  expect(h.command).toHaveBeenCalledTimes(2);
  await advance(1999);
  expect(h.command).toHaveBeenCalledTimes(2);
  await advance(1);
  expect(h.command).toHaveBeenCalledTimes(3);
  hook.unmount();
});

it('clears the delivery notice when the turn ends before the status read returns', async () => {
  const h = fixture();
  const completion = deferred<Response>();
  h.command.mockImplementationOnce(async () => json(commandStatus(null)));
  h.command.mockReturnValueOnce(completion.promise);
  const completed = vi.spyOn(h.stop, 'completed');
  let binding: ConversationState['responseBinding'] = target;
  const hook = renderHook(() => useControlStatus(h.session, binding, ignoreIdentityChange, h.stop));
  await advance(250);
  expect(h.command).toHaveBeenCalledTimes(2);
  expect(hook.result.current.notice).toContain('being delivered');
  h.isCurrent.mockReturnValue(false);
  binding = undefined;
  hook.rerender();
  expect(hook.result.current.notice).toBeUndefined();
  await act(async () => completion.resolve(json(commandStatus(null, 1, true))));
  expect(completed).not.toHaveBeenCalled();
  expect(hook.result.current.notice).toBeUndefined();
  hook.unmount();
});

it.each(['hidden', 'target', 'expired', 'rebuild'])(
  'uses ordinary backoff after the fast follow-up is invalidated (%s)',
  async (change) => {
    const h = fixture();
    const first = deferred<Response>();
    if (change === 'expired') h.command.mockReturnValueOnce(first.promise);
    let hidden = false;
    vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
    let hook = renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
    await advance();
    expect(h.command).toHaveBeenCalledOnce();
    if (change === 'hidden') {
      hidden = true;
      act(() => document.dispatchEvent(new Event('visibilitychange')));
      hidden = false;
      act(() => document.dispatchEvent(new Event('visibilitychange')));
    } else if (change === 'target') {
      h.isCurrent.mockReturnValue(false);
    } else if (change === 'expired') {
      await advance(2751);
      await act(async () => first.resolve(json(commandStatus(null))));
    } else {
      hook.unmount();
      hook = renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
      await advance();
    }
    const count = h.command.mock.calls.length;
    await advance(250);
    expect(h.command).toHaveBeenCalledTimes(count);
    await advance(750);
    expect(h.command).toHaveBeenCalledTimes(count + 1);
    hook.unmount();
  },
);

it.each([429, 503])(
  'honors a %i Retry-After without reissuing the early follow-up',
  async (status) => {
    vi.spyOn(Math, 'random').mockReturnValue(0);
    const h = fixture();
    const read = vi
      .spyOn(h.session.responses, 'readCommand')
      .mockRejectedValueOnce(new ApiError(status, 'Busy', undefined, undefined, 3000));
    renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
    await advance(2999);
    act(() => window.dispatchEvent(new Event('focus')));
    expect(read).toHaveBeenCalledOnce();
    await advance(1);
    expect(read).toHaveBeenCalledTimes(2);
    await advance(250);
    expect(read).toHaveBeenCalledTimes(2);
  },
);

it('keeps unchanged active Stop reads within the existing foreground allowance', async () => {
  const h = fixture();
  renderHook(() => useControlStatus(h.session, target, ignoreIdentityChange, h.stop));
  await advance(60000);
  expect(h.command.mock.calls.length).toBeLessThanOrEqual(10);
  expect(h.command.mock.calls.length).toBeGreaterThan(2);
  expect(h.control).not.toHaveBeenCalled();
});
