import { waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { harness, item, json, page } from './controller.fixture';
import { loadV2Agent } from './load';
import { clearAgentTransport, agentTransportJournal } from './journal';
import { loadAgent } from '../loadAgent';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, agentClient } from '../../test/agent';
import { TransportError } from '@cma/client';

function deferred<Value>() {
  let resolve!: (value: Value) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<Value>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.restoreAllMocks());

it('publishes validated legacy input metadata before its transcript arrives', async () => {
  const transcript = deferred<typeof AGENT_TRANSCRIPT>();
  const client = agentClient({ readAgentTranscript: () => transcript.promise });
  const publish = vi.fn();
  const loading = loadAgent(
    client,
    AGENT_DETAIL.id,
    new AbortController().signal,
    false,
    undefined,
    undefined,
    publish,
  );
  try {
    await waitFor(() => expect(publish).toHaveBeenCalledOnce());
    expect(publish).toHaveBeenCalledWith(
      expect.objectContaining({
        detail: AGENT_DETAIL,
        conversation: expect.objectContaining({ messages: [], cursor: 0 }),
        historyLoading: true,
      }),
    );
  } finally {
    transcript.resolve(AGENT_TRANSCRIPT);
    await loading;
  }
});

it('rejects a transient snapshot failure during strict v2 repair', async () => {
  const h = harness();
  const transport = (await h.client.agentTransport!.open('agt_1'))!;
  const failure = new TransportError('History temporarily unavailable');
  h.snapshot.mockRejectedValueOnce(failure);
  const publish = vi.fn();
  await expect(
    loadV2Agent(h.client, 'agt_1', new AbortController().signal, transport, false, publish),
  ).rejects.toBe(failure);
  expect(publish).not.toHaveBeenCalled();
});

it.each(['usage', 'snapshot'] as const)(
  'settles a failed %s load while publication authorization remains pending',
  async (source) => {
    const h = harness();
    const session = (await h.client.agentTransport!.open('agt_1'))!;
    session.discardEntryHandoff();
    const failed = deferred<never>();
    if (source === 'usage') vi.spyOn(h.client, 'readAgentUsage').mockReturnValue(failed.promise);
    else vi.spyOn(session.events, 'snapshot').mockReturnValue(failed.promise);
    const proof = deferred<string | undefined>();
    h.currentUser.mockResolvedValueOnce('alice').mockReturnValue(proof.promise);
    const publish = vi.fn();
    const loading = loadV2Agent(
      h.client,
      'agt_1',
      new AbortController().signal,
      session,
      true,
      undefined,
      undefined,
      publish,
    );
    await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(4));
    failed.reject(new Error('Parent projection failed'));
    await expect(loading).rejects.toThrow('Parent projection failed');
    expect(publish).not.toHaveBeenCalled();
    proof.reject(new Error('Late identity failure'));
    await Promise.resolve();
    expect(publish).not.toHaveBeenCalled();
  },
);

it('refuses a prepared opening after same-account sign-out/sign-in without touching its newer journal', async () => {
  const h = harness();
  const opening = h.client.agentTransport!.prepareOpening('agt_1', 'alice');
  await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(2));
  clearAgentTransport(sessionStorage);
  const newer = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  newer.select(true);
  const pending = newer.retain('New sign-in request');
  opening.handoff();
  await expect(loadAgent(h.client, 'agt_1', new AbortController().signal)).rejects.toMatchObject({
    name: 'IdentityChangedError',
  });
  expect(newer.read()).toEqual(pending);
  expect(h.snapshot).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
  opening.release();
});

it.each(['bob', undefined])(
  'refuses final history when identity becomes %s while an older transcript is pending',
  async (nextOwner) => {
    const h = harness();
    const session = (await h.client.agentTransport!.open('agt_1'))!;
    const transcript = deferred<typeof AGENT_TRANSCRIPT>();
    vi.spyOn(h.client, 'readAgentTranscript').mockReturnValue(transcript.promise);
    h.snapshot.mockResolvedValueOnce(
      json(
        page(
          [
            item(1, { type: 'turn_started', turn_sequence: 1 }),
            item(2, { type: 'message', role: 'assistant', content: 'Recorded reply' }),
            item(3, { type: 'turn_completed', turn_sequence: 1 }),
            item(4, null),
            item(5, null),
          ],
          5,
        ),
      ),
    );
    const publish = vi.fn();
    const opening = loadV2Agent(
      h.client,
      'agt_1',
      new AbortController().signal,
      session,
      true,
      undefined,
      undefined,
      publish,
    ).then(
      () => 'published',
      (error: unknown) => error,
    );
    await waitFor(() => {
      expect(publish).toHaveBeenLastCalledWith(
        expect.objectContaining({
          conversation: expect.objectContaining({
            cursor: 5,
            messages: [expect.objectContaining({ content: 'Recorded reply' })],
          }),
        }),
      );
    });
    h.currentUser.mockResolvedValue(nextOwner);
    const earlyCount = publish.mock.calls.length;
    transcript.resolve(AGENT_TRANSCRIPT);
    expect(await opening).toMatchObject({ name: 'IdentityChangedError' });
    expect(publish).toHaveBeenCalledTimes(earlyCount);
    expect(h.post).not.toHaveBeenCalled();
  },
);
