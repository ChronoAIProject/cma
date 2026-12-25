import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createReadRuntime } from '../../data/readRuntime';
import { deferred } from '../../data/testing/deferred.test-support';
import { harness, json } from './controller.fixture';
import { commandStatus } from './controls.fixture';
import { IdentityChangedError } from './identity';
import { responsesConnection } from './responsesConnection';

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.restoreAllMocks());

async function open() {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  h.currentUser.mockClear();
  h.command.mockImplementation(async () => json(commandStatus(null)));
  const { commands } = responsesConnection(h.client, createReadRuntime(), session);
  const controller = new AbortController();
  return {
    ...h,
    session,
    leave: () => controller.abort(),
    status: () => commands!.status('cmd_control', controller.signal),
  };
}

it.each(['account', 'status'])(
  'ends the other request if the one for the %s fails',
  async (failure) => {
    const h = await open();
    const waiting = new Promise<never>(() => undefined);
    const refused = Promise.reject(new Error('Refused'));
    const authorize = vi
      .spyOn(h.session, 'authorize')
      .mockReturnValue(failure === 'account' ? refused : waiting);
    const read = vi
      .spyOn(h.session.responses, 'readCommand')
      .mockReturnValue(failure === 'status' ? refused : waiting);
    await expect(h.status()).rejects.toThrow('Refused');
    expect(authorize.mock.calls[0]![0]!.aborted).toBe(true);
    expect(read.mock.calls[0]![1]!.signal!.aborted).toBe(true);
  },
);

it.each(['same account', 'another account', 'signed out', 'left'])(
  'gives no answer away before the account is checked again (%s)',
  async (change) => {
    const h = await open();
    const last = deferred<string>();
    h.currentUser.mockResolvedValueOnce('alice').mockReturnValueOnce(last.promise);
    const settled = vi.fn();
    const status = h.status();
    status.then(settled, settled);
    await vi.waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(2));
    expect(h.command).toHaveBeenCalledOnce();
    expect(settled).not.toHaveBeenCalled();
    if (change === 'signed out') h.session.journal.invalidate();
    if (change === 'left') h.leave();
    last.resolve(change === 'another account' ? 'bob' : 'alice');
    if (change === 'same account')
      await expect(status).resolves.toMatchObject({ status: 'in_progress' });
    else if (change === 'left') await expect(status).rejects.toMatchObject({ name: 'AbortError' });
    else await expect(status).rejects.toThrow(IdentityChangedError);
    expect(h.control).not.toHaveBeenCalled();
  },
);

it.each([{ agent_id: 'agt_2' }, { response_id: 'resp_1' }, { command_id: 'cmd_other' }])(
  'refuses an answer about something else (%o)',
  async (other) => {
    const h = await open();
    const status = commandStatus(null);
    h.command.mockResolvedValueOnce(json({ ...status, receipt: { ...status.receipt, ...other } }));
    await expect(h.status()).rejects.toThrow();
    await expect(h.status()).resolves.toMatchObject({ status: 'in_progress' });
  },
);
