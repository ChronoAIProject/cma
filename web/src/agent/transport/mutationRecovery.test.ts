import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { ApiError, TimeoutError, TransportError } from '@cma/client';
import { harness, json } from './controller.fixture';
import { observation } from './controls.fixture';
import { recoverV2Control, submitV2Control } from './controls';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { isIdentityChanged } from './identity';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());
const target = { responseId: 'resp_1', commandId: 'cmd_1', turnSequence: 1 };
const errorResponse = (status: number, code = 'temporary') =>
  json(
    {
      error: {
        type: 'server_error',
        code,
        message: 'Request unavailable',
        param: null,
      },
    },
    status,
  );
async function setup(enabled = true) {
  const h = harness(sessionStorage, { enabled, delay: () => 100 });
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  return { ...h, session };
}
const key = (init?: RequestInit) => new Headers(init?.headers).get('idempotency-key');
const cancel = (h: Awaited<ReturnType<typeof setup>>, signal = new AbortController().signal) =>
  submitV2Control(h.session, target, { type: 'cancel' }, 'original-key', signal);

it('retries fresh receipt confirmation without another POST', async () => {
  const h = await setup();
  h.currentUser
    .mockResolvedValueOnce('alice')
    .mockResolvedValueOnce('alice')
    .mockRejectedValueOnce(new TransportError('authority temporarily unavailable'));
  const operation = cancel(h);
  await vi.runAllTimersAsync();
  await operation;
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.session.journal.readControl()?.commandId).toBe('cmd_control');
});

it.each([
  ['timeout', false],
  ['timeout', true],
  ['lost answer', false],
  ['lost answer', true],
] as const)('respects replica recovery for a Stop %s (flag %s)', async (failure, enabled) => {
  const h = await setup(enabled);
  h.control.mockRejectedValueOnce(
    failure === 'timeout' ? new TimeoutError(5000) : new TypeError('receipt lost'),
  );
  const firstClick = cancel(h).catch((error: unknown) => error);
  await vi.advanceTimersByTimeAsync(0);
  expect(h.control).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(100);

  if (!enabled) {
    expect(await firstClick).toBeInstanceOf(TransportError);
    expect(h.control).toHaveBeenCalledOnce();
    expect(h.controlLookup).not.toHaveBeenCalled();
    await recoverV2Control(h.session, new AbortController().signal);
  } else {
    expect(await firstClick).toMatchObject({ control: { receipt: { command_id: 'cmd_control' } } });
  }
  expect(h.observe).toHaveBeenCalledTimes(2);
  expect(h.control).toHaveBeenCalledTimes(2);
  expect(h.controlLookup).toHaveBeenCalledOnce();
  const [first, second] = h.control.mock.calls;
  expect(first![0]).toBe(second![0]);
  expect(first![1]?.body).toBe(second![1]?.body);
  expect(key(second![1])).toBe('original-key');
});
it.each([401, 403, 409])(
  'preserves an uncertain Cancel on %s without automatic retry',
  async (status) => {
    const h = await setup();
    h.control.mockImplementationOnce(async () => errorResponse(status));
    await expect(cancel(h)).rejects.toBeInstanceOf(ApiError);
    expect(h.control).toHaveBeenCalledOnce();
    expect(h.session.journal.readControl()?.commandId).toBeNull();
  },
);

it.each(['pending', 'conflicted'] as const)(
  'stores a %s Stop in the original transport record format',
  async (state) => {
    const h = await setup(false);
    h.control.mockImplementation(async () => {
      if (state === 'pending') throw new TypeError('lost receipt');
      return errorResponse(409, 'response_control_conflict');
    });
    await expect(cancel(h)).rejects.toThrow();

    const storageKey = Object.keys(sessionStorage).find((key) => key.endsWith(':alice:agt_1'))!;
    const raw = JSON.parse(sessionStorage.getItem(storageKey)!);
    expect(raw.control).toEqual({
      key: 'original-key',
      responseId: 'resp_1',
      commandId: null,
      body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
    });
  },
);

it.each([429, 503] as const)('bounds Stop recovery after two %i responses', async (status) => {
  const h = await setup();
  h.control
    .mockResolvedValueOnce(errorResponse(status))
    .mockResolvedValueOnce(errorResponse(status))
    .mockResolvedValueOnce(errorResponse(409, 'response_control_not_admitted'));
  h.observe
    .mockResolvedValueOnce(json(observation('resp_1', 1, 10)))
    .mockImplementation(async () => json(observation('resp_1', 1, 12)));
  const result = expect(cancel(h)).rejects.toBeInstanceOf(ApiError);
  await vi.advanceTimersByTimeAsync(30_000);
  await result;
  expect(h.control).toHaveBeenCalledTimes(2);
  await recoverV2Control(h.session, new AbortController().signal);

  const [initial, busy, refused, fresh] = h.control.mock.calls.map(([, init]) => init!);
  expect(h.control).toHaveBeenCalledTimes(4);
  expect([busy, refused].map(key)).toEqual(['original-key', 'original-key']);
  expect([busy?.body, refused?.body]).toEqual([initial?.body, initial?.body]);
  expect(key(fresh)).not.toBe('original-key');
  expect(JSON.parse(String(fresh?.body)).expected_agent_revision).toBe(12);
});

it('leaves an approval and its retained recovery outside automatic mutation retry', async () => {
  const h = await setup();
  const command = {
    type: 'resolve_approval',
    approval_id: 'approval',
    decision: 'allow',
  } as const;
  h.control.mockRejectedValue(new TypeError('lost'));
  await expect(
    submitV2Control(h.session, target, command, 'key', new AbortController().signal),
  ).rejects.toThrow();
  await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toThrow();
  expect(h.control).toHaveBeenCalledTimes(2);
  expect(h.observe).toHaveBeenCalledOnce();
});

it.each(['account', 'epoch'] as const)(
  'stops retained Cancel recovery after %s changes between clicks',
  async (change) => {
    const h = await setup(false);
    h.control.mockRejectedValueOnce(new TypeError('lost'));
    await expect(cancel(h)).rejects.toThrow();
    if (change === 'account') h.currentUser.mockResolvedValue('bob');
    else {
      clearAgentTransport(sessionStorage);
      agentTransportJournal(sessionStorage, 'alice', 'agt_1').select(true);
    }
    const result = Promise.resolve()
      .then(() => recoverV2Control(h.session, new AbortController().signal))
      .catch((error: unknown) => error);
    expect(isIdentityChanged(await result)).toBe(true);
    expect(h.control).toHaveBeenCalledOnce();
  },
);

it('does not retry a malformed Cancel receipt or clear its pending intent', async () => {
  const h = await setup();
  h.control.mockResolvedValueOnce(
    new Response('{', { status: 202, headers: { 'content-type': 'application/json' } }),
  );
  await expect(cancel(h)).rejects.toThrow();
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.session.journal.readControl()?.commandId).toBeNull();
});
