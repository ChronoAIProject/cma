import { beforeEach, expect, it, vi } from 'vitest';
import { harness } from './controller.fixture';
import { IdentityChangedError, isIdentityChanged } from './identity';
import { agentTransportJournal, clearAgentTransport } from './journal';

beforeEach(() => sessionStorage.clear());

function deferred() {
  let resolve!: (value: string) => void;
  const promise = new Promise<string>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

async function opened() {
  const h = harness();
  const session = (await h.client.agentTransport!.open('agt_1'))!;
  h.currentUser.mockClear();
  return { ...h, session };
}

it('bounds the checks of 200 sessions to one input lane while background and Cancel remain independent', async () => {
  const h = harness();
  const sessions = await Promise.all(
    Array.from({ length: 200 }, (_, i) => h.client.agentTransport!.open(`agt_${String(i)}`)),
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
  const inputs = Promise.all(sessions.map((session) => session!.authorizeInput()));
  await vi.waitFor(() => expect(reads).toHaveLength(2));
  const cancel = Promise.all(sessions.map((session) => session!.authorizeCancel()));
  await vi.waitFor(() => expect(reads).toHaveLength(3));
  reads[1]!.resolve('alice');
  await inputs;
  expect(active).toBe(2);
  reads[0]!.resolve('alice');
  reads[2]!.resolve('alice');
  await Promise.all([background, cancel]);
  expect(maximum).toBe(3);
  expect(active).toBe(0);
});

it('an abort-resistant background read cannot hold a message', async () => {
  const { currentUser, session } = await opened();
  const blocked = deferred();
  currentUser.mockReturnValueOnce(blocked.promise);
  const controller = new AbortController();
  const background = expect(session.authorize(controller.signal)).rejects.toMatchObject({
    name: 'AbortError',
  });
  await Promise.resolve();
  controller.abort();
  await background;
  await session.authorizeInput();
  expect(currentUser).toHaveBeenCalledTimes(2);
  blocked.resolve('alice');
});

it.each(['background', 'cancel'] as const)(
  'a changed account on %s invalidates a delayed check for a message',
  async (lane) => {
    const { currentUser, session } = await opened();
    const delayed = deferred();
    currentUser.mockReturnValueOnce(delayed.promise).mockResolvedValueOnce('bob');
    const input = expect(session.authorizeInput()).rejects.toBeInstanceOf(IdentityChangedError);
    await Promise.resolve();
    await expect(
      lane === 'cancel' ? session.authorizeCancel() : session.authorize(),
    ).rejects.toBeInstanceOf(IdentityChangedError);
    delayed.resolve('alice');
    await input;
  },
);

it('same-account logout/login invalidates the check for a message', async () => {
  const { currentUser, session } = await opened();
  const delayed = deferred();
  currentUser.mockReturnValueOnce(delayed.promise);
  const input = session.authorizeInput().catch((error: unknown) => error);
  await Promise.resolve();
  clearAgentTransport(sessionStorage);
  agentTransportJournal(sessionStorage, 'alice', 'agt_1').select(true);
  delayed.resolve('alice');
  expect(isIdentityChanged(await input)).toBe(true);
});

it('a changed account found for a message suppresses delayed background and Cancel responses', async () => {
  const { currentUser, session } = await opened();
  const background = deferred();
  const cancel = deferred();
  currentUser
    .mockReturnValueOnce(background.promise)
    .mockReturnValueOnce(cancel.promise)
    .mockResolvedValueOnce('bob');
  const old = expect(session.authorize()).rejects.toBeInstanceOf(IdentityChangedError);
  await Promise.resolve();
  const stop = expect(session.authorizeCancel()).rejects.toBeInstanceOf(IdentityChangedError);
  await Promise.resolve();
  await expect(session.authorizeInput()).rejects.toBeInstanceOf(IdentityChangedError);
  background.resolve('alice');
  cancel.resolve('alice');
  await Promise.all([old, stop]);
});

it('aborts one check without cancelling a peer sharing its identity read', async () => {
  const { client, currentUser, session } = await opened();
  const second = (await client.agentTransport!.open('agt_1'))!;
  const read = deferred();
  currentUser.mockReturnValueOnce(read.promise);
  const controller = new AbortController();
  const rejected = expect(session.authorizeInput(controller.signal)).rejects.toMatchObject({
    name: 'AbortError',
  });
  const peer = second.authorizeInput();
  await Promise.resolve();
  const signal = currentUser.mock.lastCall![0]!;
  controller.abort();
  await rejected;
  expect(signal.aborted).toBe(false);
  read.resolve('alice');
  await peer;
});
