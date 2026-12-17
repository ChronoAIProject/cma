import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../../test/agent';
import { useAgentController } from '../controller';
import { binding, harness, item, json, page } from './controller.fixture';
import { observation } from './controls.fixture';
import { agentTransportJournal } from './journal';
import { deferred } from './load.test.fixture';

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

async function firstReply() {
  const h = harness();
  vi.spyOn(h.client, 'readAgent').mockResolvedValue({
    ...AGENT_DETAIL,
    status: 'working',
    firstMessage: {
      purpose: 'task',
      state: 'write_confirmed',
      queuedAt: AGENT_DETAIL.createdAt,
      turnSequence: 1,
    },
  });
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  h.observe.mockResolvedValueOnce(json(observation('resp_1', 1, 27)));
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => {
    expect(h.streaming).toBe(true);
    expect(result.current.inputAvailability.allowed).toBe(true);
    expect(result.current.responseControls).toBe('available');
  });
  return { h, result };
}

it('uses the bound first-reply observation once and waits for durable turn completion', async () => {
  const { h, result } = await firstReply();
  const accepted = vi.fn();
  await act(() => result.current.interruptWithMessage!('Next', accepted));
  expect(h.observe).toHaveBeenCalledOnce();
  expect(h.interrupt).toHaveBeenCalledOnce();
  const [id, request] = h.interrupt.mock.calls[0]!;
  expect(id).toBe('resp_1');
  expect(request?.method).toBe('POST');
  expect(new Headers(request?.headers).get('idempotency-key')).toBeTruthy();
  expect(JSON.parse(String(request?.body))).toEqual({
    expected_agent_revision: 27,
    turn_sequence: 1,
    text: 'Next',
  });
  expect(accepted).toHaveBeenCalledOnce();
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  expect(h.post).not.toHaveBeenCalled();
  expect(h.control).not.toHaveBeenCalled();
});

it('declines to offer a consumed observation again from the read cache', async () => {
  const { result } = await firstReply();
  const state = result.current.state;
  if (state.status !== 'ready' || state.v2 === undefined) throw new Error('Agent is not ready');
  const observed = state.v2.takeFirstReplyControls();
  expect(observed?.agent_revision).toBe(27);
  if (observed === undefined) throw new Error('First-reply observation is unavailable');
  state.v2.offerFirstReplyControls(observed);
  expect(state.v2.takeFirstReplyControls()).toBeUndefined();
});

it.each([false, true])(
  'reads fresh controls after a definitive stale revision (retained=%s)',
  async (retained) => {
    const { h, result } = await firstReply();
    if (retained)
      agentTransportJournal(sessionStorage, 'alice', 'agt_1').interruption.retain({
        key: 'pending',
        responseId: 'resp_1',
        body: { turn_sequence: 1, expected_agent_revision: 23, text: 'Next' },
        receipt: null,
      });
    h.interrupt.mockResolvedValueOnce(
      json(
        {
          error: {
            type: 'invalid_request_error',
            code: 'response_interrupt_not_admitted',
            message: 'Stale revision',
            param: null,
          },
        },
        409,
      ),
    );
    h.observe.mockResolvedValueOnce(json(observation('resp_1', 1, 28)));
    await act(() => result.current.interruptWithMessage!('Next'));
    expect(h.observe).toHaveBeenCalledTimes(2);
    expect(h.interrupt.mock.calls.map(([, init]) => JSON.parse(String(init?.body)))).toEqual([
      { turn_sequence: 1, text: 'Next', expected_agent_revision: retained ? 23 : 27 },
      { turn_sequence: 1, text: 'Next', expected_agent_revision: 28 },
    ]);
    const keys = h.interrupt.mock.calls.map(([, init]) =>
      new Headers(init?.headers).get('idempotency-key'),
    );
    expect(keys[0]).not.toBe(keys[1]);
    expect(h.post).not.toHaveBeenCalled();
  },
);

it('rechecks a changed cursor and refuses a different source command before posting', async () => {
  const { h, result } = await firstReply();
  await act(async () => h.durable(2, { type: 'message', role: 'user', content: 'Initial' }));
  h.observe.mockResolvedValueOnce(json(observation('resp_1', 1, 28, 'cmd_different')));
  await act(() => result.current.interruptWithMessage!('Next'));
  expect(h.observe).toHaveBeenCalledTimes(2);
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
});

it('rechecks the signed-in account before using the first-reply revision', async () => {
  const { h, result } = await firstReply();
  h.currentUser.mockResolvedValue('different-account');
  await act(() => result.current.interruptWithMessage!('Next'));
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
});

it('sends one ordinary message when the displayed reply completes before the click resumes', async () => {
  const { h, result } = await firstReply();
  const oldSend = result.current.interruptWithMessage!;
  await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  const ordinary = vi.fn();
  const accepted = vi.fn();
  const refused = vi.fn();
  await act(() => oldSend('Next', accepted, undefined, refused, ordinary));
  expect(h.post).toHaveBeenCalledOnce();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.control).not.toHaveBeenCalled();
  expect(h.observe).toHaveBeenCalledOnce();
  expect(ordinary).toHaveBeenCalledOnce();
  expect(accepted).toHaveBeenCalledOnce();
  expect(refused).not.toHaveBeenCalled();
  expect(agentTransportJournal(sessionStorage, 'alice', 'agt_1').read()).toMatchObject({
    state: 'accepted',
    input: 'Next',
  });
});

it.each(['active', 'finished'])(
  'refuses the delayed message when a successor is %s during authorization',
  async (successor) => {
    const { h, result } = await firstReply();
    const oldSend = result.current.interruptWithMessage!;
    await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
    const identity = deferred<string>();
    h.currentUser.mockClear().mockReturnValueOnce(identity.promise);
    const ordinary = vi.fn();
    const refused = vi.fn();
    let done!: Promise<void>;
    act(() => {
      done = oldSend('Next', undefined, undefined, refused, ordinary);
    });
    await waitFor(() => expect(h.currentUser).toHaveBeenCalled());
    await act(async () => {
      h.durable(
        3,
        { type: 'turn_started', turn_sequence: 3 },
        {
          turn_sequence: 3,
          command_id: 'cmd_next',
          response_id: 'resp_next',
        },
      );
      if (successor === 'finished') h.durable(4, { type: 'turn_completed', turn_sequence: 3 });
    });
    await act(async () => {
      identity.resolve('alice');
      await done;
    });
    expect(h.post).not.toHaveBeenCalled();
    expect(h.interrupt).not.toHaveBeenCalled();
    expect(ordinary).not.toHaveBeenCalled();
    expect(refused).toHaveBeenCalledOnce();
  },
);

it.each(['account changed', 'cancelled'])(
  'does not switch to ordinary input after %s',
  async (reason) => {
    const { h, result } = await firstReply();
    const oldSend = result.current.interruptWithMessage!;
    const type = reason === 'cancelled' ? 'turn_cancelled' : 'turn_completed';
    await act(async () => h.durable(2, { type, turn_sequence: 1 }));
    if (reason === 'account changed') h.currentUser.mockResolvedValue('another-account');
    const ordinary = vi.fn();
    await act(() => oldSend('Next', undefined, undefined, undefined, ordinary));
    expect(ordinary).not.toHaveBeenCalled();
    expect(h.post).not.toHaveBeenCalled();
    expect(h.interrupt).not.toHaveBeenCalled();
  },
);

it('keeps an unconfirmed interruption and never replaces it with ordinary input', async () => {
  const { h, result } = await firstReply();
  const oldSend = result.current.interruptWithMessage!;
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const pending = {
    key: 'pending',
    responseId: 'resp_1',
    body: { turn_sequence: 1, expected_agent_revision: 27, text: 'Next' },
    receipt: null,
  };
  journal.interruption.retain(pending);
  await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  const refused = vi.fn();
  await act(() => oldSend('Next', undefined, undefined, refused));
  expect(journal.interruption.read()).toEqual(pending);
  expect(h.post).not.toHaveBeenCalled();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(refused).toHaveBeenCalledOnce();
});

it('does not retarget an old interrupt action to a successor', async () => {
  const { h, result } = await firstReply();
  const oldSend = result.current.interruptWithMessage!;
  await act(async () => {
    h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
    h.durable(
      3,
      { type: 'turn_started', turn_sequence: 3 },
      {
        turn_sequence: 3,
        command_id: 'cmd_next',
        response_id: 'resp_next',
      },
    );
  });
  const refused = vi.fn();
  await act(() => oldSend('Next', undefined, undefined, refused));
  expect(refused).toHaveBeenCalledOnce();
  expect(h.observe).toHaveBeenCalledOnce();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
});

it('keeps the original pending key and revision even when a newer control read exists', async () => {
  const { h, result } = await firstReply();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const body = { turn_sequence: 1, expected_agent_revision: 21, text: 'Next' };
  journal.interruption.retain({ key: 'original', responseId: 'resp_1', body, receipt: null });
  await act(() => result.current.interruptWithMessage!('Next'));
  expect(h.observe).toHaveBeenCalledOnce();
  expect(h.interrupt).toHaveBeenCalledOnce();
  const [, sent] = h.interrupt.mock.calls[0]!;
  expect(new Headers(sent?.headers).get('idempotency-key')).toBe('original');
  expect(JSON.parse(String(sent?.body))).toEqual(body);
});
