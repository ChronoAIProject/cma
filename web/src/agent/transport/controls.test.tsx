import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it } from 'vitest';
import { useAgentController } from '../controller';
import { stopUnavailable } from '../live';
import { binding, harness, item, json, page } from './controller.fixture';
import { commandStatus, observation } from './controls.fixture';

beforeEach(() => sessionStorage.clear());

function activeHarness(turn = 1, response = binding.response_id) {
  const h = harness();
  const prefix =
    turn === 1
      ? []
      : [
          item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
          item(2, { type: 'turn_completed', turn_sequence: 1 }),
        ];
  h.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          ...prefix,
          item(
            turn,
            { type: 'turn_started', turn_sequence: turn },
            { ...binding, response_id: response, turn_sequence: turn },
          ),
        ],
        turn,
      ),
    ),
  );
  h.observe.mockImplementation(async (responseId) =>
    json(observation(responseId, turn, 10, binding.command_id)),
  );
  return h;
}

function busyStop(retryAfter: string) {
  const response = json(
    {
      error: {
        type: 'server_error',
        code: 'response_control_busy',
        message: 'Busy',
        param: null,
      },
    },
    503,
  );
  response.headers.set('retry-after', retryAfter);
  return response;
}

it.each([
  [1, 'resp_1'],
  [3, 'resp_followup'],
] as const)(
  'retries a busy Stop in one press on turn %s with the original path, body and key',
  async (turn, response) => {
    const h = activeHarness(turn, response);
    h.control.mockResolvedValueOnce(busyStop('0'));
    const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    await act(() => result.current.interrupt());
    expect(h.control).toHaveBeenCalledTimes(2);
    const [originalTarget, original] = h.control.mock.calls[0]!;
    const [retryTarget, retry] = h.control.mock.calls[1]!;
    expect([originalTarget, retryTarget]).toEqual([response, response]);
    expect(JSON.parse(String(original?.body))).toMatchObject({
      turn_sequence: turn,
      command: { type: 'cancel' },
    });
    expect(retry?.body).toBe(original?.body);
    const key = new Headers(original?.headers).get('idempotency-key');
    expect(key).toBeTruthy();
    expect(new Headers(retry?.headers).get('idempotency-key')).toBe(key);
    const paths = h.fetch.mock.calls
      .filter(([url, init]) => String(url).endsWith('/controls') && init?.method === 'POST')
      .map(([url]) => url);
    expect(paths).toEqual(Array(2).fill(`/api/v2/agents/agt_1/responses/${response}/controls`));
    expect(h.observe).toHaveBeenCalledTimes(2);
    expect(result.current.pendingControl).toBe(false);
    unmount();
  },
);

it('keeps a follow-up cancellation recoverable after a busy refusal', async () => {
  const h = activeHarness(3, 'resp_followup');
  h.control.mockImplementation(async () => busyStop('60'));
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  expect(result.current.stop).toMatchObject({ phase: 'needs_recovery', action: 'retry' });
  expect(result.current.pendingControl).toBe(true);
  expect(h.command).not.toHaveBeenCalled();
  unmount();
});

it('retains Stop response when Retry-After is longer than the action budget', async () => {
  const h = activeHarness();
  h.control.mockResolvedValueOnce(busyStop('60'));
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  expect(result.current.pendingControl).toBe(true);
  unmount();
});

it.each(['unmatched Stop', 'settled Stop', 'approval'] as const)(
  'reconciles an unknown %s only against its original response after reload',
  async (kind) => {
    const h = activeHarness();
    h.control.mockRejectedValueOnce(new TypeError('lost receipt'));
    const first = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
    await act(() =>
      kind !== 'approval'
        ? first.result.current.interrupt()
        : first.result.current.approve('approval_original', 'deny'),
    );
    expect(first.result.current.pendingControl).toBe(true);
    first.unmount();
    // A later observed turn must never become the target of recovery.
    h.snapshot.mockImplementation(async () =>
      json(
        page(
          [
            item(
              1,
              { type: 'turn_started', turn_sequence: 1 },
              kind === 'unmatched Stop' ? { ...binding, response_id: 'resp_other' } : binding,
            ),
            item(2, { type: 'turn_completed', turn_sequence: 1 }),
            item(
              3,
              { type: 'turn_started', turn_sequence: 3 },
              {
                response_id: 'resp_new',
                command_id: 'cmd_new',
                turn_sequence: 3,
              },
            ),
          ],
          3,
        ),
      ),
    );
    const second = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() =>
      expect(second.result.current.state).toMatchObject({
        historyLoading: false,
        historyUnavailable: false,
      }),
    );
    if (kind === 'settled Stop') {
      expect(second.result.current.pendingControl).toBe(false);
      expect(second.result.current.actionError).toBeUndefined();
      expect(h.control).toHaveBeenCalledOnce();
      expect(second.result.current.state).toMatchObject({
        conversation: { activeRunId: '3', responseBinding: { responseId: 'resp_new' } },
      });
      second.unmount();
      return;
    }
    expect(second.result.current.pendingControl).toBe(true);
    await waitFor(() => expect(second.result.current.inputAvailability.allowed).toBe(true));
    await act(() => second.result.current.recoverPending!());
    expect(h.control).toHaveBeenCalledTimes(2);
    const [originalTarget, original] = h.control.mock.calls[0]!;
    const [recoveredTarget, recovered] = h.control.mock.calls[1]!;
    expect(recoveredTarget).toBe(originalTarget);
    expect(originalTarget).toBe('resp_1');
    expect(recovered!.body).toBe(original!.body);
    expect(JSON.parse(String(recovered!.body))).toMatchObject({
      turn_sequence: 1,
      expected_agent_revision: 10,
    });
    expect(new Headers(recovered!.headers).get('idempotency-key')).toBe(
      new Headers(original!.headers).get('idempotency-key'),
    );
    expect(h.observe).toHaveBeenCalledTimes(kind === 'unmatched Stop' ? 2 : 1);
    expect(second.result.current.pendingControl).toBe(false);
    expect(second.result.current.state).toMatchObject({
      conversation: { activeRunId: '3', responseBinding: { responseId: 'resp_new' } },
    });
    expect(h.client.interruptAgent).not.toHaveBeenCalled();
    expect(h.client.runAgent).not.toHaveBeenCalled();
    second.unmount();
  },
);

it.each(['ended', 'running', 'failed', 'failed and followed'] as const)(
  'checks the exact %s Stop target across a multi-turn snapshot',
  async (state) => {
    const h = state === 'running' ? activeHarness(3, 'resp_other') : activeHarness();
    const failure = { class: 'runtime', detail: 'Synthetic failure' };
    const failed = state.startsWith('failed');
    // The last reply of the snapshot is then another one than the one of the Stop.
    const followed = state === 'ended' || state === 'failed and followed';
    h.control.mockRejectedValueOnce(new TypeError('lost receipt'));
    const first = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
    await act(() => first.result.current.interrupt());
    expect(first.result.current.pendingControl).toBe(true);
    first.unmount();
    h.snapshot.mockImplementation(async () =>
      json(
        page(
          [
            item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
            item(
              2,
              failed
                ? { type: 'turn_failed', turn_sequence: 1, failure }
                : { type: 'turn_cancelled', turn_sequence: 1 },
            ),
            item(
              3,
              { type: 'turn_started', turn_sequence: 3 },
              { ...binding, response_id: 'resp_other', turn_sequence: 3 },
            ),
            ...(followed ? [item(4, { type: 'turn_completed', turn_sequence: 3 })] : []),
          ],
          followed ? 4 : 3,
        ),
      ),
    );
    const opened = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() =>
      expect(opened.result.current.state).toMatchObject({
        historyLoading: false,
        historyUnavailable: false,
        conversation: { turnOutcomes: { '1': failed ? 'failed' : 'interrupted' } },
      }),
    );
    expect(opened.result.current.pendingControl).toBe(state === 'running');
    expect(h.control).toHaveBeenCalledOnce();
    opened.unmount();
  },
);

it.each([401, 403])('preserves an access error (%i) when a Stop target closes', async (status) => {
  const h = activeHarness();
  h.control.mockResolvedValueOnce(
    json(
      {
        error: { type: 'invalid_request_error', code: 'denied', message: 'No access', param: null },
      },
      status,
    ),
  );
  const view = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => {
    expect(h.streaming).toBe(true);
    expect(view.result.current.inputAvailability.allowed).toBe(true);
  });
  await act(() => view.result.current.interrupt());
  const error = view.result.current.actionError;
  expect(error).toMatch(/sign-in has expired|do not have access/);
  await act(async () => h.durable(2, { type: 'turn_completed', turn_sequence: 1 }));
  expect(view.result.current.pendingControl).toBe(false);
  expect(view.result.current.actionError).toBe(error);
  view.unmount();
});

function stopRefusal(code = 'response_control_conflict') {
  return json(
    {
      error: {
        type: 'invalid_request_error',
        code,
        message: 'The observed target changed.',
        param: null,
      },
    },
    409,
  );
}

it('recovers a conflict with a fresh revision only after the original Stop is definitively refused', async () => {
  const h = activeHarness();
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockImplementation(async () => json(observation('resp_1', 1, 12)));
  h.control
    .mockResolvedValueOnce(stopRefusal())
    .mockResolvedValueOnce(stopRefusal('response_control_not_admitted'));
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());

  expect(h.controlLookup).toHaveBeenCalledOnce();
  expect(h.observe).toHaveBeenCalledTimes(3);
  expect(h.controlLookup.mock.invocationCallOrder[0]).toBeLessThan(
    h.observe.mock.invocationCallOrder[1]!,
  );
  expect(h.observe.mock.invocationCallOrder[1]).toBeLessThan(
    h.control.mock.invocationCallOrder[1]!,
  );
  expect(h.control).toHaveBeenCalledTimes(3);
  expect(h.control.mock.invocationCallOrder[1]).toBeLessThan(
    h.observe.mock.invocationCallOrder[2]!,
  );
  expect(h.observe.mock.invocationCallOrder[2]).toBeLessThan(
    h.control.mock.invocationCallOrder[2]!,
  );
  const [, original] = h.control.mock.calls[0]!;
  const [, reconciled] = h.control.mock.calls[1]!;
  const [responseId, fresh] = h.control.mock.calls[2]!;
  expect(reconciled!.body).toBe(original!.body);
  const key = (request: RequestInit) => new Headers(request.headers).get('Idempotency-Key');
  expect(key(reconciled!)).toBe(key(original!));
  expect(responseId).toBe('resp_1');
  expect(JSON.parse(String(fresh!.body))).toEqual({
    turn_sequence: 1,
    expected_agent_revision: 12,
    command: { type: 'cancel' },
  });
  expect(key(fresh!)).not.toBe(key(original!));
  expect(result.current.pendingControl).toBe(false);
  expect(result.current.actionError).toBeUndefined();
});

it.each([
  ['ended', { ...observation('resp_1', 1, 12), target_active: false }],
  ['changed turn', observation('resp_1', 2, 12)],
  ['changed source command', observation('resp_1', 1, 12, 'cmd_2')],
] as const)(
  'closes Stop recovery without another POST for an original target that %s',
  async (_, target) => {
    const h = activeHarness();
    h.observe
      .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
      .mockResolvedValueOnce(json(target));
    h.control.mockResolvedValueOnce(stopRefusal());
    const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
    await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
    await act(() => result.current.interrupt());

    expect(h.controlLookup).toHaveBeenCalledOnce();
    expect(h.observe).toHaveBeenCalledTimes(2);
    expect(h.control).toHaveBeenCalledOnce();
    expect(result.current.pendingControl).toBe(false);
    expect(result.current.actionError).toBeUndefined();
  },
);

it('closes recovery if the original turn ends during exact-request reconciliation', async () => {
  const h = activeHarness();
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockResolvedValueOnce(json(observation('resp_1', 1, 12)))
    .mockResolvedValueOnce(json({ ...observation('resp_1', 1, 14), target_active: false }));
  h.control
    .mockResolvedValueOnce(stopRefusal())
    .mockResolvedValueOnce(stopRefusal('response_control_not_admitted'));
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());

  expect(h.control).toHaveBeenCalledTimes(2);
  expect(h.control.mock.calls[1]![1]?.body).toBe(h.control.mock.calls[0]![1]?.body);
  expect(result.current.pendingControl).toBe(false);
  expect(result.current.actionError).toBeUndefined();
});

it('keeps the original request without resubmitting if the right to stop was revoked', async () => {
  const h = activeHarness();
  h.control.mockResolvedValueOnce(stopRefusal());
  h.stopAccess.mockImplementation(async () =>
    json({ capabilities: ['view_history'], revalidate_at: null, policy_revision: 2 }),
  );
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());

  expect(h.stopAccess).toHaveBeenCalledOnce();
  expect(h.control).toHaveBeenCalledOnce();
  expect(result.current.pendingControl).toBe(true);
  expect(result.current.actionError).toBe('You do not have access to this Agent.');
});

it('re-observes once and retries a stale revision while the same turn is active', async () => {
  const h = activeHarness();
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockResolvedValueOnce(json(observation('resp_1', 1, 12)));
  h.control.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'response_control_not_admitted',
          message: 'The observed target changed.',
          param: null,
        },
      },
      409,
    ),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());
  expect(result.current.pendingControl).toBe(false);
  expect(result.current.actionError).toBeUndefined();
  expect(h.control).toHaveBeenCalledTimes(2);
  const first = h.control.mock.calls[0]![1]!;
  const second = h.control.mock.calls[1]![1]!;
  expect(h.control.mock.calls[1]![0]).toBe('resp_1');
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
  await waitFor(() => expect(result.current.controlNotice).toBeUndefined());
  // Completed means control delivery. The actual response remains active.
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  unmount();
});

it('shows recovery after the one fresh Stop is refused, without sending a second fresh request', async () => {
  const h = activeHarness();
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockResolvedValueOnce(json(observation('resp_1', 1, 12)))
    .mockImplementation(async () => json(observation('resp_1', 1, 14)));
  h.control
    .mockResolvedValueOnce(stopRefusal('response_control_not_admitted'))
    .mockResolvedValueOnce(stopRefusal('response_control_not_admitted'));
  const { result } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());

  expect(h.control).toHaveBeenCalledTimes(2);
  const [, original] = h.control.mock.calls[0]!;
  const [, fresh] = h.control.mock.calls[1]!;
  expect(new Headers(fresh?.headers).get('Idempotency-Key')).not.toBe(
    new Headers(original?.headers).get('Idempotency-Key'),
  );
  expect(JSON.parse(String(fresh?.body)).expected_agent_revision).toBe(12);
  expect(result.current.pendingControl).toBe(true);
  expect(result.current.stop).toMatchObject({ phase: 'needs_recovery', action: 'retry' });
  expect(result.current.actionError).toBeUndefined();
});

it('reports an accepted control delivery failure from GET without sending another action', async () => {
  const h = activeHarness();
  h.command.mockResolvedValueOnce(
    json({
      ...commandStatus(null, 1),
      status: 'failed',
      failure: 'runtime_lost',
      delivery: 'runtime_lost',
    }),
  );
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());
  await waitFor(() => expect(result.current.stop).toEqual({ phase: 'failed' }));
  expect(result.current.controlNotice).toBeUndefined();
  expect(result.current.state).toMatchObject({ conversation: { activeRunId: '1' } });
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.command).toHaveBeenCalledOnce();
  unmount();
});

it('retains an unknown control when a fresh observation conflict prevents receipt recovery', async () => {
  const h = activeHarness();
  h.control
    .mockRejectedValueOnce(new TypeError('lost admission receipt'))
    .mockResolvedValueOnce(
      json(
        {
          error: {
            type: 'invalid_request_error',
            code: 'response_control_conflict',
            message: 'Fresh observation changed',
            param: null,
          },
        },
        409,
      ),
    )
    .mockImplementation(async () => stopRefusal());
  const first = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
  await act(() => first.result.current.interrupt());
  first.unmount();
  const second = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() =>
    expect(second.result.current.state).toMatchObject({
      historyLoading: false,
      historyUnavailable: false,
    }),
  );
  await waitFor(() => expect(second.result.current.inputAvailability.allowed).toBe(true));
  await act(() => second.result.current.recoverPending!());
  expect(second.result.current.pendingControl).toBe(true);
  await act(() => second.result.current.recoverPending!());
  expect(second.result.current.pendingControl).toBe(true);
  expect(h.observe).toHaveBeenCalledTimes(5);
  expect(h.control).toHaveBeenCalledTimes(5);
  const original = h.control.mock.calls[0]![1]!;
  for (const [target, attempt] of h.control.mock.calls.slice(1)) {
    expect(target).toBe('resp_1');
    expect(attempt!.body).toBe(original.body);
    expect(new Headers(attempt!.headers).get('idempotency-key')).toBe(
      new Headers(original.headers).get('idempotency-key'),
    );
  }
  second.unmount();
});

it('retains the exact Stop after both submissions in a press conflict', async () => {
  const h = activeHarness();
  const conflict = () =>
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'response_control_conflict',
          message: 'Fresh observation changed',
          param: null,
        },
      },
      409,
    );
  h.control.mockImplementation(async () => conflict());
  const { result, unmount } = renderHook(() => useAgentController(h.client, 'agt_1'));
  await waitFor(() => expect(result.current.inputAvailability.allowed).toBe(true));
  await act(() => result.current.interrupt());
  expect(result.current.pendingControl).toBe(true);
  expect(h.controlLookup).toHaveBeenCalledOnce();
  expect(h.control).toHaveBeenCalledTimes(2);
  const first = h.control.mock.calls[0]![1]!;
  for (const [responseId, retry] of h.control.mock.calls.slice(1)) {
    expect(responseId).toBe('resp_1');
    expect(retry?.body).toBe(first.body);
    expect(new Headers(retry?.headers).get('idempotency-key')).toBe(
      new Headers(first.headers).get('idempotency-key'),
    );
  }
  expect(h.observe).toHaveBeenCalledTimes(2);
  unmount();
});

it('deduplicates pending Stop and drops availability when access is suspended', async () => {
  const h = activeHarness();
  let release!: (value: Response) => void;
  const accepted = await h.control('resp_1', {
    body: JSON.stringify({
      turn_sequence: 1,
      expected_agent_revision: 10,
      command: { type: 'cancel' },
    }),
  });
  h.control.mockClear();
  h.control.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  const view = renderHook(({ suspended }) => useAgentController(h.client, 'agt_1', { suspended }), {
    initialProps: { suspended: false },
  });
  await waitFor(() => expect(view.result.current.stop).toEqual({ phase: 'ready' }));
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  let request!: Promise<void>;
  act(() => {
    request = view.result.current.interrupt();
  });
  await waitFor(() => expect(h.control).toHaveBeenCalledOnce());
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  await act(async () => {
    release(accepted);
    await request;
  });
  view.rerender({ suspended: true });
  expect(view.result.current.stop).toEqual(stopUnavailable('checking-access'));
  await act(() => view.result.current.interrupt());
  expect(h.control).toHaveBeenCalledOnce();
  view.unmount();
});
