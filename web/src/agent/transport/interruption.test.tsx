import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from '../controller';
import { useAgentDraft } from '../draft';
import { readAgentDraft } from '../draftStorage';
import { binding, harness, item, json, page } from './controller.fixture';
import { deferred } from './load.test.fixture';
import { agentTransportJournal } from './journal';
import { commandStatus, observation } from './controls.fixture';

beforeEach(() => sessionStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});
function activeHarness(storage?: Storage, recovery?: Parameters<typeof harness>[1]) {
  const h = harness(storage, recovery);
  h.snapshot.mockImplementation(async () =>
    json(page([item(1, { type: 'turn_started', turn_sequence: 1 }, binding)], 1)),
  );
  return h;
}
function retainedStorage(setItem: Storage['setItem']): Storage {
  return {
    getItem: (key) => sessionStorage.getItem(key),
    setItem,
    removeItem: (key) => sessionStorage.removeItem(key),
    key: (index) => sessionStorage.key(index),
    clear: () => sessionStorage.clear(),
    get length() {
      return sessionStorage.length;
    },
  };
}

it('keeps a delayed interrupt-with-message from cancelling a successor response', async () => {
  const h = activeHarness();
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  const originalInterrupt = result.current.interruptWithMessage!;
  await act(async () => {
    h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
    h.durable(
      3,
      { type: 'turn_started', turn_sequence: 3 },
      {
        response_id: 'resp_later',
        command_id: 'cmd_later',
        turn_sequence: 3,
      },
    );
  });
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '3' } });
  h.observe.mockResolvedValue(json(observation('resp_later', 3, 10, 'cmd_later')));
  const refused = vi.fn();
  await act(() => originalInterrupt('Keep this draft', undefined, undefined, refused));
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  expect(refused).toHaveBeenCalledOnce();
  await act(() => result.current.interruptWithMessage!('Stop the current response'));
  expect(h.interrupt.mock.calls.map(([target]) => target)).toEqual(['resp_later']);
});

it('recovers the exact old target and new message after reload while another turn is active', async () => {
  const h = activeHarness();
  h.interrupt.mockRejectedValueOnce(new TypeError('lost reply'));
  const first = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
  await act(() =>
    first.result.current.interruptWithMessage!('  New turn\nwith attachment reference  '),
  );
  expect(first.result.current.pendingControl).toBe(true);
  first.unmount();
  h.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
          item(2, { type: 'turn_completed', turn_sequence: 1 }),
          item(
            3,
            { type: 'turn_started', turn_sequence: 3 },
            { response_id: 'resp_later', command_id: 'cmd_later', turn_sequence: 3 },
          ),
        ],
        3,
      ),
    ),
  );
  const second = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(second.result.current.state.status).toBe('ready'));
  await waitFor(() => expect(second.result.current.inputAvailability.allowed).toBe(true));
  await act(() => second.result.current.recoverPending!());
  expect(h.interrupt).toHaveBeenCalledTimes(2);
  const [originalTarget, original] = h.interrupt.mock.calls[0]!;
  const [replayedTarget, replayed] = h.interrupt.mock.calls[1]!;
  expect(originalTarget).toBe('resp_1');
  expect(replayedTarget).toBe(originalTarget);
  expect(replayed!.body).toBe(original!.body);
  expect(new Headers(replayed!.headers).get('idempotency-key')).toBe(
    new Headers(original!.headers).get('idempotency-key'),
  );
  expect(h.observe).toHaveBeenCalledOnce();
  expect(second.result.current.pendingControl).toBe(false);
  expect(second.result.current.acceptedInterruptionMessage).toBe(
    '  New turn\nwith attachment reference  ',
  );
  expect(second.result.current.state).toMatchObject({
    conversation: { activeRunId: '3', responseBinding: { responseId: 'resp_later' } },
  });
  expect(h.control).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  expect(h.client.interruptAgent).not.toHaveBeenCalled();
  second.unmount();
});

function conflict(code = 'response_control_conflict') {
  return json(
    { error: { type: 'invalid_request_error', code, message: 'Conflict', param: null } },
    409,
  );
}

function unavailable(code: string, delay: string) {
  const response = json(
    { error: { type: 'server_error', code, message: 'Busy', param: null } },
    503,
  );
  response.headers.set('retry-after', delay);
  return response;
}

it.each(['lost receipt', 'conflict', 'busy', 'busy without replica recovery'] as const)(
  'recovers %s for the exact interruption without sending ordinary input',
  async (reason) => {
    const h = activeHarness(sessionStorage, {
      enabled: reason !== 'busy without replica recovery',
      delay: () => 0,
    });
    if (reason === 'lost receipt') h.interrupt.mockRejectedValueOnce(new TypeError('network'));
    else if (reason === 'conflict') h.interrupt.mockResolvedValueOnce(conflict());
    else h.interrupt.mockResolvedValueOnce(unavailable('response_control_busy', '1'));
    const view = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    const accepted = vi.fn();
    await act(() => view.result.current.interruptWithMessage!('Continue', accepted));
    expect(h.interrupt).toHaveBeenCalledTimes(2);
    const [target, first] = h.interrupt.mock.calls[0]!;
    const [again, second] = h.interrupt.mock.calls[1]!;
    expect(again).toBe(target);
    expect(second?.body).toEqual(first?.body);
    const key = (init?: RequestInit) => new Headers(init?.headers).get('idempotency-key');
    expect(key(first)).toBeTruthy();
    expect(key(second)).toBe(key(first));
    expect(accepted).toHaveBeenCalledOnce();
    expect(h.observe).toHaveBeenCalledOnce();
    expect(h.post).not.toHaveBeenCalled();
    expect(view.result.current.pendingControl).toBe(false);
    expect(view.result.current.actionError).toBeUndefined();
    view.unmount();
  },
);

it.each([
  ['response_control_busy', '60', 1],
  ['response_control_busy', '1', 2],
  ['agent_read_unavailable', '1', 1],
] as const)(
  'retains the interrupted message after %s with Retry-After %s',
  async (code, delay, attempts) => {
    const h = activeHarness();
    h.interrupt.mockImplementation(async () => unavailable(code, delay));
    const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    await act(() => result.current.interruptWithMessage!('Hold this message'));
    expect(h.interrupt).toHaveBeenCalledTimes(attempts);
    expect(result.current.pendingInterruption).toBe(true);
    expect(h.post).not.toHaveBeenCalled();
    unmount();
  },
);

it.each([
  { code: 'response_control_conflict', status: 409, retained: true },
  { code: 'invalid_interrupt_request', status: 422, retained: false },
  { code: 'invalid_control_request', status: 422, retained: false },
  { code: 'capability_unsupported', status: 422, retained: false },
  { code: 'owner_budget_exhausted', status: 402, retained: false },
  { code: 'turn_budget_exhausted', status: 402, retained: false },
  { code: 'platform_budget_exhausted', status: 402, retained: false },
  { code: 'budget_unavailable', status: 402, retained: false },
  { code: 'model_funding_insufficient', status: 402, retained: true },
])(
  'keeps uncertainty and releases only a definitive no-admission refusal: $code',
  async ({ code, status, retained }) => {
    const h = activeHarness();
    if (code === 'response_control_conflict') h.interrupt.mockResolvedValueOnce(conflict());
    h.interrupt.mockResolvedValueOnce(
      json(
        {
          error: {
            type: 'invalid_request_error',
            code,
            message: 'The original target changed.',
            param: null,
          },
        },
        status,
      ),
    );
    const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    const refused = vi.fn();
    await act(() =>
      result.current.interruptWithMessage!('Keep my input', undefined, undefined, refused),
    );
    expect(result.current.pendingControl).toBe(retained);
    expect(result.current.pendingInterruption).toBe(retained);
    expect(refused).toHaveBeenCalledTimes(retained ? 0 : 1);
    if (code === 'owner_budget_exhausted')
      expect(result.current.actionError).toContain('daily model budget');
    if (retained) {
      const attempts = code === 'response_control_conflict' ? 2 : 1;
      expect(h.interrupt).toHaveBeenCalledTimes(attempts);
      await act(() => result.current.recoverPending!());
      expect(h.interrupt).toHaveBeenCalledTimes(attempts + 1);
      expect(h.interrupt.mock.lastCall![1]!.body).toBe(h.interrupt.mock.calls[0]![1]!.body);
    } else {
      expect(h.interrupt).toHaveBeenCalledOnce();
      const accepted = vi.fn();
      await act(() => result.current.interruptWithMessage!('Edited message', accepted));
      expect(accepted).toHaveBeenCalledOnce();
    }
    expect(h.post).not.toHaveBeenCalled();
    unmount();
  },
);

it('re-observes once and retries a stale interruption revision while the same turn is active', async () => {
  const h = activeHarness();
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockResolvedValueOnce(json(observation('resp_1', 1, 12)));
  h.interrupt.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'response_interrupt_not_admitted',
          message: 'The observed Agent revision is stale.',
          param: null,
        },
      },
      409,
    ),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const accepted = vi.fn();
  await act(() => result.current.interruptWithMessage!('Continue in a new turn', accepted));
  expect(result.current.actionError).toBeUndefined();
  expect(result.current.pendingControl).toBe(false);
  expect(accepted).toHaveBeenCalledWith({
    commandId: 'cmd_interrupted_next',
    responseId: 'resp_interrupted_next',
  });
  expect(h.interrupt).toHaveBeenCalledTimes(2);
  const first = h.interrupt.mock.calls[0]![1]!;
  const second = h.interrupt.mock.calls[1]![1]!;
  expect(JSON.parse(String(first.body))).toMatchObject({
    turn_sequence: 1,
    expected_agent_revision: 10,
  });
  expect(JSON.parse(String(second.body))).toMatchObject({
    turn_sequence: 1,
    expected_agent_revision: 12,
  });
  expect(new Headers(second.headers).get('idempotency-key')).not.toBe(
    new Headers(first.headers).get('idempotency-key'),
  );
  expect(h.observe).toHaveBeenCalledTimes(2);
  expect(result.current.acceptedInterruptionMessage).toBe('Continue in a new turn');
  unmount();
});

it('does not submit an interruption if the exact intent cannot be retained', async () => {
  const h = activeHarness(
    retainedStorage((key, value) => {
      if (key.includes(':interruption:')) throw new Error('Storage unavailable');
      sessionStorage.setItem(key, value);
    }),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const refused = vi.fn();
  await act(() =>
    result.current.interruptWithMessage!('Retain first', undefined, undefined, refused),
  );
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(refused).toHaveBeenCalledOnce();
  expect(result.current.actionError).toContain('Storage unavailable');
  unmount();
});

it.each([
  { active: true, edited: false },
  { active: false, edited: false },
  { active: true, edited: true },
  { active: false, edited: true },
])(
  'tracks the submitted draft after an Agent switch and retry with active=$active, edited=$edited',
  async ({ active, edited }) => {
    const h = activeHarness();
    const text = 'Continue after a stale revision';
    const refreshed = deferred<Response>();
    h.observe.mockResolvedValueOnce(json(observation())).mockReturnValueOnce(refreshed.promise);
    h.interrupt.mockResolvedValueOnce(
      json(
        {
          error: {
            type: 'invalid_request_error',
            code: 'response_interrupt_not_admitted',
            message: 'The observed Agent revision is stale.',
            param: null,
          },
        },
        409,
      ),
    );
    const view = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
    const draft = renderHook((agent) => useAgentDraft(h.client, 'alice', agent), {
      initialProps: 'agt_1',
    });
    act(() => draft.result.current.setContent(text));
    const submission = draft.result.current.beginSubmission!(text);
    let done!: Promise<void>;
    act(() => {
      done = view.result.current.interruptWithMessage!(text);
    });
    await waitFor(() => expect(h.observe).toHaveBeenCalledTimes(2));
    const firstKey = new Headers(h.interrupt.mock.calls[0]![1]?.headers).get('idempotency-key');
    expect(readAgentDraft('alice', 'agt_1').commandKey).toBe(firstKey);
    // A later draft can have the same text and still be a different submission.
    if (edited) act(() => draft.result.current.setContent(text));
    draft.rerender('agt_2');
    act(() => draft.result.current.setContent(text));
    await act(async () => {
      refreshed.resolve(json({ ...observation('resp_1', 1, 12), target_active: active }));
      await done;
    });
    submission.settled();
    expect(view.result.current.actionError).toBeUndefined();
    expect(h.interrupt).toHaveBeenCalledTimes(active ? 2 : 1);
    expect(h.post).toHaveBeenCalledTimes(active ? 0 : 1);
    const last = active ? h.interrupt.mock.lastCall![1] : h.post.mock.lastCall![0];
    expect(new Headers(last?.headers).get('idempotency-key')).not.toBe(firstKey);
    expect(draft.result.current.content).toBe(text);
    draft.rerender('agt_1');
    expect(draft.result.current.content).toBe(edited ? text : '');
    expect(readAgentDraft('alice', 'agt_1').content).toBe(edited ? text : '');
    expect(readAgentDraft('alice', 'agt_2').content).toBe(text);
    draft.unmount();
    view.unmount();
  },
);

it('recovers the same admitted pair if retaining its receipt fails', async () => {
  let fail = true;
  const h = activeHarness(
    retainedStorage((key, value) => {
      if (fail && key.includes(':interruption:') && value.includes('"controlId"')) {
        fail = false;
        throw new Error('Receipt storage failed');
      }
      sessionStorage.setItem(key, value);
    }),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const accepted = vi.fn();
  await act(() => result.current.interruptWithMessage!('Original new input', accepted));
  expect(accepted).not.toHaveBeenCalled();
  expect(result.current.pendingControl).toBe(true);
  await act(() => result.current.recoverPending!());
  expect(h.interrupt).toHaveBeenCalledTimes(2);
  expect(h.interrupt.mock.calls[1]![1]!.body).toBe(h.interrupt.mock.calls[0]![1]!.body);
  expect(result.current.acceptedInterruptionMessage).toBe('Original new input');
  unmount();
});

it.each(['failed', 'cancelled'] as const)(
  'shows a %s cancellation separately from the admitted new message without another mutation',
  async (status) => {
    const h = activeHarness();
    h.command.mockResolvedValueOnce(
      json({
        ...commandStatus(null, 1),
        status,
        failure: status === 'failed' ? 'runtime_lost' : null,
        delivery: status === 'failed' ? 'runtime_lost' : 'execution_observed',
      }),
    );
    const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    const accepted = vi.fn();
    await act(() => result.current.interruptWithMessage!('Continue in a new turn', accepted));
    await waitFor(() => expect(result.current.controlNotice).toContain('could not be stopped'));
    expect(result.current.controlNotice).toContain('Your new message is saved');
    expect(accepted).toHaveBeenCalledWith({
      commandId: 'cmd_interrupted_next',
      responseId: 'resp_interrupted_next',
    });
    expect(result.current.acceptedInterruptionMessage).toBe('Continue in a new turn');
    expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
    expect(h.interrupt).toHaveBeenCalledOnce();
    expect(h.command).toHaveBeenCalledOnce();
    expect(h.control).not.toHaveBeenCalled();
    expect(h.post).not.toHaveBeenCalled();
    unmount();
  },
);

it('keeps Stop feedback on the initial turn from click until durable cancellation', async () => {
  const h = activeHarness();
  const observed = deferred<Response>();
  h.observe.mockReturnValueOnce(observed.promise);
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(h.streaming).toBe(true));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  let done!: Promise<void>;
  act(() => {
    done = result.current.interruptWithMessage!('New turn');
  });
  expect(result.current.stop).toEqual({ phase: 'sending', withMessage: true });
  expect(h.interrupt).not.toHaveBeenCalled();
  await act(async () => {
    observed.resolve(json(observation()));
    await done;
  });
  await waitFor(() => expect(h.command).toHaveBeenCalledOnce());
  expect(result.current.stop).toMatchObject({ phase: 'stopping', withMessage: true });
  expect(result.current.controlNotice).toBeUndefined();
  expect(result.current.acceptedInterruptionMessage).toBe('New turn');
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  await act(async () => {
    h.durable(2, { type: 'turn_cancelled', turn_sequence: 1 });
    h.durable(
      3,
      { type: 'turn_started', turn_sequence: 3 },
      {
        command_id: 'cmd_interrupted_next',
        response_id: 'resp_interrupted_next',
        turn_sequence: 3,
      },
    );
  });
  await waitFor(() =>
    expect(result.current.state).toMatchObject({ conversation: { activeRunId: '3' } }),
  );
  expect(result.current.stop).toEqual({ phase: 'ready' });
  expect(h.control).not.toHaveBeenCalled();
  expect(h.interrupt).toHaveBeenCalledOnce();
  unmount();
});

it('sends ordinary input when the original target is conclusively inactive before any mutation', async () => {
  const h = activeHarness();
  h.observe.mockResolvedValueOnce(json({ ...observation(), target_active: false }));
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const ordinary = vi.fn();
  const accepted = vi.fn();
  await act(() =>
    result.current.interruptWithMessage!(
      'Keep this new message',
      accepted,
      undefined,
      undefined,
      ordinary,
    ),
  );
  expect(ordinary).toHaveBeenCalledOnce();
  expect(accepted).toHaveBeenCalledOnce();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(h.control).not.toHaveBeenCalled();
  expect(h.post).toHaveBeenCalledOnce();
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  expect(journal.interruption.read()).toBeNull();
  expect(journal.read()).toMatchObject({ state: 'accepted', input: 'Keep this new message' });
  unmount();
});

it.each(['none', 'active', 'finished', 'during input authorization'] as const)(
  'checks for a successor before converting an inactive interruption to ordinary input: %s',
  async (successor) => {
    const h = activeHarness();
    const status = deferred<Response>();
    h.observe.mockReturnValueOnce(status.promise);
    const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(h.streaming).toBe(true));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    const refused = vi.fn();
    const ordinary = vi.fn();
    let done!: Promise<void>;
    act(() => {
      done = result.current.interruptWithMessage!(
        'Keep my draft',
        undefined,
        undefined,
        refused,
        ordinary,
      );
    });
    await waitFor(() => expect(h.observe).toHaveBeenCalledOnce());
    const startNext = () =>
      h.durable(
        3,
        { type: 'turn_started', turn_sequence: 3 },
        {
          response_id: 'resp_next',
          command_id: 'cmd_next',
          turn_sequence: 3,
        },
      );
    await act(async () => {
      h.durable(2, { type: 'turn_completed', turn_sequence: 1 });
      if (successor === 'active' || successor === 'finished') startNext();
      if (successor === 'finished') h.durable(4, { type: 'turn_completed', turn_sequence: 3 });
    });
    const inputIdentity = deferred<string>();
    if (successor === 'during input authorization') {
      h.currentUser.mockReturnValueOnce(inputIdentity.promise);
      h.currentUser.mockClear();
    }
    await act(async () => status.resolve(json({ ...observation(), target_active: false })));
    if (successor === 'during input authorization') {
      await waitFor(() => expect(h.currentUser).toHaveBeenCalled());
      await act(async () => startNext());
      inputIdentity.resolve('alice');
    }
    await act(() => done);
    expect(h.post).toHaveBeenCalledTimes(successor === 'none' ? 1 : 0);
    expect(ordinary).toHaveBeenCalledTimes(successor === 'none' ? 1 : 0);
    expect(refused).toHaveBeenCalledTimes(successor === 'none' ? 0 : 1);
    expect(h.interrupt).not.toHaveBeenCalled();
    if (successor !== 'none')
      expect(agentTransportJournal(sessionStorage, 'alice', 'agt_1').read()).toBeNull();
  },
);

it('never turns a mismatched inactive observation into ordinary input or a new cancellation target', async () => {
  const h = activeHarness();
  h.observe.mockResolvedValueOnce(json({ ...observation('resp_1', 3), target_active: false }));
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  const ordinary = vi.fn();
  await act(() =>
    result.current.interruptWithMessage!(
      'Keep my draft',
      undefined,
      undefined,
      undefined,
      ordinary,
    ),
  );
  expect(ordinary).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  expect(h.interrupt).not.toHaveBeenCalled();
  expect(result.current.actionError).toContain('response target changed');
  unmount();
});

it('fences pending interruptions across ordinary input, other actions and account changes', () => {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const intent = {
    key: 'original',
    responseId: 'resp_1',
    body: { turn_sequence: 1, expected_agent_revision: 10, text: 'Original' },
    receipt: null,
  } as const;
  journal.interruption.retain(intent);
  expect(() => journal.retain('Another')).toThrow('pending interruption');
  const control = (command: { type: 'cancel' } | { type: 'steer'; text: string }) => () =>
    journal.retainControl({
      key: command.type,
      responseId: 'resp_1',
      commandId: null,
      body: { turn_sequence: 1, expected_agent_revision: 10, command },
    });
  expect(control({ type: 'steer', text: 'Another' })).toThrow('pending interruption');
  expect(control({ type: 'cancel' })().key).toBe('cancel');
  expect(() =>
    journal.interruption.retain({ ...intent, body: { ...intent.body, text: 'Changed' } }),
  ).toThrow('pending interruption');
  expect(journal.interruption.retain({ ...intent, key: 'different-local-key' }).key).toBe(
    'original',
  );
  const other = agentTransportJournal(sessionStorage, 'bob', 'agt_1');
  other.select(true);
  expect(() => journal.interruption.read()).toThrow();
  expect(other.interruption.read()).toBeNull();
});
