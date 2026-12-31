import { beforeEach, expect, it } from 'vitest';
import { TransportError } from '@cma/client';
import { harness, json } from './controller.fixture';
import { checkStop, recoverV2Control } from './controls';
import { controlReceipt } from './controls.fixture';
import { clearAgentTransport } from './journal';
import { IdentityChangedError } from './identity';

beforeEach(() => sessionStorage.clear());

async function retained(retry = false) {
  const h = harness(sessionStorage, { enabled: retry, delay: () => 0 });
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  const intent = session.journal.retainControl({
    key: 'original-stop',
    responseId: 'resp_1',
    commandId: null,
    body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
  });
  h.currentUser.mockClear();
  return { ...h, session, intent };
}

it.each([
  ['unknown', () => json({ state: 'unknown' })],
  ['disabled', () => problem(404)],
  ['absent', () => new Response(null, { status: 404 })],
] as const)(
  'resubmits a retained Stop with fresh authority when its receipt lookup is %s',
  async (_name, lookupResponse) => {
    const h = await retained();
    const order: string[] = [];
    h.currentUser.mockImplementation(async () => {
      order.push('identity');
      return 'alice';
    });
    h.controlLookup.mockImplementationOnce(async () => {
      order.push('lookup');
      return lookupResponse();
    });
    const observe = h.observe.getMockImplementation()!;
    h.observe.mockImplementation((...args) => {
      order.push('target');
      return observe(...args);
    });
    const submit = h.control.getMockImplementation()!;
    h.control.mockImplementation(async (...args) => {
      order.push('POST');
      return submit(...args);
    });

    await recoverV2Control(h.session, new AbortController().signal);

    expect(order).toEqual([
      'identity',
      'lookup',
      'identity',
      'target',
      'identity',
      'POST',
      'identity',
    ]);
    expect(h.stopAccess).toHaveBeenCalledOnce();
    expect(h.control.mock.calls[0]![0]).toBe(h.intent.responseId);
    const request = h.control.mock.calls[0]![1]!;
    expect(JSON.parse(String(request.body))).toEqual(h.intent.body);
    expect(new Headers(request.headers).get('idempotency-key')).toBe(h.intent.key);
    expect(h.controlLookup.mock.calls[0]![1]?.body).toBe(request.body);
    expect(h.session.journal.readControl()?.commandId).toBe('cmd_control');
  },
);

it.each(['account', 'unavailable', 'abort', 'epoch', 'intent'] as const)(
  'refuses recovery when %s changes during its fresh pre-dispatch check',
  async (change) => {
    const h = await retained();
    const controller = new AbortController();
    h.currentUser.mockImplementationOnce(async () => {
      if (change === 'account') return 'bob';
      if (change === 'unavailable') throw new Error('identity unavailable');
      if (change === 'abort') controller.abort();
      if (change === 'epoch') clearAgentTransport(sessionStorage);
      if (change === 'intent') h.session.journal.refusedControl(h.intent.key);
      return 'alice';
    });
    const recovery = recoverV2Control(h.session, controller.signal);
    if (change === 'intent') await recovery;
    else await expect(recovery).rejects.toThrow();
    expect(h.control).not.toHaveBeenCalled();
    expect(h.controlLookup).not.toHaveBeenCalled();
    expect(h.observe).not.toHaveBeenCalled();
  },
);

it.each(['account', 'unavailable'] as const)(
  'does not publish acceptance after a post-response %s failure',
  async (failure) => {
    const h = await retained();
    const submit = h.control.getMockImplementation()!;
    h.control.mockImplementationOnce((...args) => {
      if (failure === 'account') h.currentUser.mockResolvedValueOnce('bob');
      else h.currentUser.mockRejectedValueOnce(new Error('identity unavailable'));
      return submit(...args);
    });
    await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toThrow();
    expect(h.control).toHaveBeenCalledOnce();
    if (failure === 'account')
      expect(() => h.session.journal.readControl()).toThrow(IdentityChangedError);
    else expect(h.session.journal.readControl()).toEqual(h.intent);
  },
);

it('keeps the retained Stop available after a temporary identity failure', async () => {
  const h = await retained(true);
  h.currentUser.mockRejectedValueOnce(new TransportError('temporary identity failure'));
  const recover = () => recoverV2Control(h.session, new AbortController().signal);
  await expect(recover()).rejects.toThrow('temporary identity failure');
  expect(h.control).not.toHaveBeenCalled();
  await recover();
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.observe).toHaveBeenCalledOnce();
});

it('retains a lost receipt and retries the exact key and body under fresh authority', async () => {
  const h = await retained();
  h.control.mockRejectedValueOnce(new TypeError('lost receipt'));
  await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toThrow();
  expect(h.session.journal.readControl()).toEqual(h.intent);
  await recoverV2Control(h.session, new AbortController().signal);
  expect(h.control).toHaveBeenCalledTimes(2);
  const [first, next] = h.control.mock.calls;
  expect(next![0]).toBe(first![0]);
  expect(next![1]!.body).toBe(first![1]!.body);
  expect(new Headers(next![1]!.headers).get('idempotency-key')).toBe(h.intent.key);
  expect(h.observe).toHaveBeenCalledTimes(2);
});

it.each([
  [409, 'response_control_not_admitted'],
  [422, 'invalid_control_request'],
] as const)('clears only a definitive recovery refusal %s/%s', async (status, code) => {
  const h = await retained();
  h.control.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code,
          message: 'Control refused',
          param: null,
        },
      },
      status,
    ),
  );
  await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toMatchObject({
    status,
    code,
  });
  expect(h.session.journal.readControl()).toBeNull();
  expect(h.control).toHaveBeenCalledOnce();
  expect(h.observe).toHaveBeenCalledOnce();
});

it.each(['accepted', 'absent'] as const)(
  'does not issue requests when the retained control is %s',
  async (state) => {
    const h = await retained();
    if (state === 'accepted') h.session.journal.acceptedControl(h.intent.key, 'known-command');
    else h.session.journal.refusedControl(h.intent.key);
    await recoverV2Control(h.session, new AbortController().signal);
    expect(h.currentUser).not.toHaveBeenCalled();
    expect(h.control).not.toHaveBeenCalled();
  },
);

it.each(['account', 'intent'] as const)(
  'discards a restored Stop receipt after its %s changes without sending anything',
  async (change) => {
    const h = await retained();
    h.controlLookup.mockImplementationOnce(async () => {
      if (change === 'account') h.currentUser.mockResolvedValue('bob');
      else {
        h.session.journal.refusedControl(h.intent.key);
        h.session.journal.retainControl({ ...h.intent, key: 'new-stop' });
      }
      return json({
        state: 'admitted',
        control: controlReceipt(h.intent.responseId, h.intent.body),
      });
    });
    const receipt = checkStop(h.session, h.intent, {
      signal: new AbortController().signal,
    });
    if (change === 'account') await expect(receipt).rejects.toBeInstanceOf(IdentityChangedError);
    else {
      await receipt;
      expect(h.session.journal.readControl()).toMatchObject({ key: 'new-stop', commandId: null });
    }
    expect(h.controlLookup).toHaveBeenCalledOnce();
    expect(h.control).not.toHaveBeenCalled();
  },
);

it('refuses to release a looked-up Cancel receipt after the account changes', async () => {
  const h = await retained();
  h.controlLookup.mockResolvedValueOnce(
    json({
      state: 'admitted',
      control: controlReceipt(h.intent.responseId, h.intent.body),
    }),
  );
  h.currentUser.mockResolvedValueOnce('alice').mockResolvedValueOnce('bob');

  await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toBeInstanceOf(
    IdentityChangedError,
  );

  expect(h.controlLookup).toHaveBeenCalledOnce();
  expect(h.control).not.toHaveBeenCalled();
  expect(() => h.session.journal.readControl()).toThrow(IdentityChangedError);
});

it.each([401, 403, 409, 503])(
  'keeps the Cancel pending when receipt lookup fails with %i',
  async (status) => {
    const h = await retained();
    h.controlLookup.mockResolvedValueOnce(problem(status));

    await expect(recoverV2Control(h.session, new AbortController().signal)).rejects.toMatchObject({
      status,
    });

    expect(h.control).not.toHaveBeenCalled();
    expect(h.session.journal.readControl()).toEqual(h.intent);
  },
);

function problem(status: number) {
  return json(
    {
      error: {
        type: status === 503 ? 'server_error' : 'invalid_request_error',
        code: status === 404 ? 'response_not_found' : 'lookup_refused',
        message: 'The receipt is unavailable.',
        param: null,
      },
    },
    status,
  );
}
