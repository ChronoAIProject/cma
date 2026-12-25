import { afterEach, expect, it, vi } from 'vitest';
import { currentSandboxReadVersion } from '../data/resourceAccess';
import { sandboxFixture } from '../test/hierarchy';
import type { Delivery } from './live/input';
import { createPausedSendObservation, followPausedSend } from './pausedSendObservation';

afterEach(() => vi.restoreAllMocks());

it('uses the dispatch boundary and the original monotonic window', () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(100);
  const wake = vi.fn();
  const observation = createPausedSendObservation({ agent: 'agent' });
  const leave = observation.activate();
  const boundary = currentSandboxReadVersion();
  expect(observation.activity()).toBeUndefined();
  const action = observation.dispatch(wake);
  expect(wake).toHaveBeenCalledOnce();
  const attempt = observation.activity();
  expect(attempt?.expiresAt).toBe(30_100);
  action?.identify({ commandId: 'command' });
  observation.observeTerminal({ commandId: 'other-command' });
  observation.observe({ readVersion: boundary, value: sandboxFixture('active') });
  observation.observe({ readVersion: boundary + 1, value: sandboxFixture('paused') });
  clock.mockReturnValue(30_099);
  expect(observation.activity()).toBe(attempt);
  clock.mockReturnValue(30_100);
  expect(observation.activity()).toBeUndefined();
  leave();
  expect(observation.dispatch(wake)).toBeUndefined();
  expect(wake).toHaveBeenCalledOnce();
});

it('ends the current attempt on post-dispatch lifecycle proof or matching terminal evidence', () => {
  const observation = createPausedSendObservation({ agent: 'agent' });
  observation.activate();
  const first = observation.dispatch(vi.fn());
  const newer = observation.dispatch(vi.fn());
  first?.settle();
  expect(observation.activity()).toBeDefined();
  observation.observe({
    readVersion: currentSandboxReadVersion() + 1,
    value: sandboxFixture('reviving'),
  });
  expect(observation.activity()).toBeUndefined();
  const command = { commandId: 'command' };
  const third = observation.dispatch(vi.fn());
  newer?.identify(command);
  observation.observeTerminal(command);
  expect(observation.activity()).toBeDefined();
  third?.identify(command);
  expect(observation.activity()).toBeUndefined();
});

/** The Agent with one message on its way. `become` is what happens to it. */
function sending() {
  let messages: readonly { readonly id: string; readonly delivery: Delivery }[] = [
    { id: 'earlier', delivery: { phase: 'accepted', commandId: 'cmd_1' } },
    { id: 'key', delivery: { phase: 'sending' } },
  ];
  const listeners = new Set<() => void>();
  type Followed = Parameters<typeof followPausedSend>[1];
  const live = {
    snapshot: () => ({ input: { messages } }),
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  } as unknown as Followed;
  const attempt = { settle: vi.fn(), identify: vi.fn() };
  const page = new AbortController();
  followPausedSend(attempt, live, page.signal);
  const become = (delivery?: Delivery) => {
    messages = [messages[0]!, ...(delivery ? [{ id: 'key', delivery }] : [])];
    for (const listener of [...listeners]) listener();
  };
  return { attempt, become, page, listeners };
}

it('goes on looking while nobody knows whether the message has arrived', () => {
  const { attempt, become } = sending();
  become({ phase: 'unconfirmed' });
  become({ phase: 'checking' });
  become({ phase: 'sending' });
  expect(attempt.settle).not.toHaveBeenCalled();
  become({ phase: 'accepted', commandId: 'cmd_2' });
  expect(attempt.identify).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ commandId: 'cmd_2' }),
  );
  become();
  expect(attempt.settle).not.toHaveBeenCalled();
});

it('stops looking when the message was certainly not sent, or its page is closed', () => {
  const refused = sending();
  refused.become({ phase: 'refused' });
  expect(refused.attempt.settle).toHaveBeenCalledOnce();
  expect(refused.attempt.identify).not.toHaveBeenCalled();
  const closed = sending();
  closed.page.abort();
  expect(closed.listeners.size).toBe(0);
});
