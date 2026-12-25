import { renderHook } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import type { AuthState } from '../../auth/types';
import { currentTransportUser } from '../../auth/retryMetadata';
import { LiveAgent } from '../live';
import { harness } from './controller.fixture';
import { checkStop } from './controls';
import { IdentityChangedError } from './identity';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { useStopObservation } from './useStopObservation';
import { anotherSession } from './anotherSession.fixture';

beforeEach(() => sessionStorage.clear());

const unavailable: AuthState = {
  status: 'error',
  reason: 'identity_unavailable',
  message: 'Unavailable',
  retry: { kind: 'http', status: 503 },
};

function deferred() {
  let resolve!: (value: string) => void;
  const promise = new Promise<string>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

it('shares one bounded Cancel gate across 200 sessions while background work also advances', async () => {
  const h = harness();
  const sessions = await Promise.all(
    Array.from({ length: 200 }, (_, index) =>
      h.client.agentTransport!.open(`agt_${String(index)}`),
    ),
  );
  const reads: ReturnType<typeof deferred>[] = [];
  let active = 0;
  let maximum = 0;
  h.currentUser.mockImplementation(() => {
    const read = deferred();
    reads.push(read);
    maximum = Math.max(maximum, ++active);
    return read.promise.finally(() => {
      active -= 1;
    });
  });
  const background = Promise.all(sessions.map((session) => session!.authorize()));
  await vi.waitFor(() => expect(reads).toHaveLength(1));
  const first = Promise.all(sessions.map((session) => session!.authorizeCancel()));
  await vi.waitFor(() => expect(reads).toHaveLength(2));
  const later = Promise.all(sessions.map((session) => anotherSession(session!).authorizeCancel()));
  await Promise.resolve();
  expect(reads).toHaveLength(2);
  reads[1]!.resolve('alice');
  await first;
  await vi.waitFor(() => expect(reads).toHaveLength(3));
  expect(active).toBe(2);
  reads[0]!.resolve('alice');
  await background;
  reads[2]!.resolve('alice');
  await later;
  expect(maximum).toBe(2);
  expect(active).toBe(0);
});

it('holds an automatic check back after a failure and lets a person ask again', async () => {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const current = vi.fn(async () => unavailable);
  h.currentUser.mockImplementation(currentTransportUser({ current }));
  await expect(session.authorizeStopLookup()).rejects.toMatchObject({ status: 503 });
  await expect(session.authorizeStopLookup()).rejects.toMatchObject({ status: 503 });
  expect(current).toHaveBeenCalledOnce();
  await expect(session.authorizeCancel()).rejects.toMatchObject({ status: 503 });
  expect(current).toHaveBeenCalledTimes(2);
});

it('holds the lookup of a saved Stop back after a failed account check, but not for a person', async () => {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const control = session.journal.retainControl({
    key: 'original',
    responseId: 'resp_1',
    commandId: null,
    body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
  });
  const current = vi.fn(async () => unavailable);
  h.currentUser.mockImplementation(currentTransportUser({ current }));
  await expect(session.authorizeStopLookup()).rejects.toMatchObject({ status: 503 });

  const live = new LiveAgent('agt_1', { status: 'loading' }, vi.fn(), vi.fn(), vi.fn());
  const state = { current: live.snapshot().state };
  const failed = vi.fn(() => false);
  const page = renderHook(() => useStopObservation(live, session, undefined, state, failed));
  await vi.waitFor(() => expect(failed).toHaveBeenCalledOnce());
  expect(current).toHaveBeenCalledOnce();

  const person = { signal: new AbortController().signal, timeoutMs: 5000 };
  await expect(checkStop(session, control, person)).rejects.toMatchObject({ status: 503 });
  expect(current).toHaveBeenCalledTimes(2);
  expect(h.controlLookup).not.toHaveBeenCalled();
  expect(session.journal.readControl()).toEqual(control);
  page.unmount();
});

it('an abort-resistant background request cannot delay fresh Cancel checks', async () => {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const blocked = deferred();
  h.currentUser.mockReturnValueOnce(blocked.promise);
  const controller = new AbortController();
  const background = expect(session.authorize(controller.signal)).rejects.toMatchObject({
    name: 'AbortError',
  });
  await Promise.resolve();
  controller.abort();
  await background;
  await session.authorizeCancel();
  expect(h.currentUser.mock.lastCall?.[0]?.aborted).toBe(false);
  blocked.resolve('alice');
});

it('cancelling a Cancel subscriber does not abort background authority or other Cancel subscribers', async () => {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const normal = deferred();
  const cancel = deferred();
  h.currentUser.mockReturnValueOnce(normal.promise).mockReturnValueOnce(cancel.promise);
  const background = session.authorize();
  await Promise.resolve();
  const controller = new AbortController();
  const aborted = expect(session.authorizeCancel(controller.signal)).rejects.toMatchObject({
    name: 'AbortError',
  });
  const retained = session.authorizeCancel();
  await Promise.resolve();
  const [normalCall, cancelCall] = h.currentUser.mock.calls.slice(-2);
  controller.abort();
  await aborted;
  expect(normalCall![0]!.aborted).toBe(false);
  expect(cancelCall![0]!.aborted).toBe(false);
  cancel.resolve('alice');
  await retained;
  normal.resolve('alice');
  await background;
});

it.each(['background', 'cancel'] as const)(
  'a changed account on %s invalidates an older response from the other gate',
  async (changed) => {
    const h = harness();
    const session = (await h.client.agentTransport!.open('agt_1'))!;
    const old = deferred();
    h.currentUser.mockReturnValueOnce(old.promise).mockResolvedValueOnce('bob');
    const pending = expect(
      changed === 'background' ? session.authorizeCancel() : session.authorize(),
    ).rejects.toBeInstanceOf(IdentityChangedError);
    await Promise.resolve();
    await expect(
      changed === 'background' ? session.authorize() : session.authorizeCancel(),
    ).rejects.toBeInstanceOf(IdentityChangedError);
    const replacement = agentTransportJournal(sessionStorage, 'bob', 'agt_1');
    replacement.select(true);
    const retained = replacement.retain('New account draft');
    old.resolve('alice');
    await pending;
    expect(replacement.read()).toEqual(retained);
    expect(() => session.journal.read()).toThrow(IdentityChangedError);
  },
);

it('same-account sign-out and sign-in invalidate both outstanding gates', async () => {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const normal = deferred();
  const cancel = deferred();
  h.currentUser.mockReturnValueOnce(normal.promise).mockReturnValueOnce(cancel.promise);
  const background = expect(session.authorize()).rejects.toBeInstanceOf(IdentityChangedError);
  const control = expect(session.authorizeCancel()).rejects.toBeInstanceOf(IdentityChangedError);
  await Promise.resolve();
  clearAgentTransport(sessionStorage);
  const replacement = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  replacement.select(true);
  const retained = replacement.retain('New sign-in draft');
  normal.resolve('alice');
  cancel.resolve('alice');
  await Promise.all([background, control]);
  expect(replacement.read()).toEqual(retained);
});
