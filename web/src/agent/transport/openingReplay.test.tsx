import { renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useOpeningPreparation } from '../useOpeningPreparation';
import { loadAgent } from '../loadAgent';
import { AGENT_DETAIL, AGENT_TRANSCRIPT, AGENT_USAGE } from '../../test/agent';
import { cursor, harness, incarnation, item, json, page } from './controller.fixture';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { prepareOpeningReads, takeOpeningReads } from './openingReads';

const lineage = {
  agentId: AGENT_DETAIL.id,
  workspaceId: AGENT_DETAIL.workspace.id,
  sandboxId: AGENT_DETAIL.sandbox.id,
};
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => (resolve = done));
  return { promise, resolve };
};
const completeSnapshot = () =>
  json(
    page(
      [
        item(1, { type: 'turn_started', turn_sequence: 1 }),
        item(2, { type: 'message', role: 'user', content: 'Inspect this repository.' }),
        item(3, { type: 'message', role: 'assistant', content: 'The repository is ready.' }),
        item(4, { type: 'turn_completed', turn_sequence: 1 }),
      ],
      4,
    ),
  );

beforeEach(() => sessionStorage.clear());
afterEach(() => vi.restoreAllMocks());

it.each(['ready', 'late transcript', 'foreign account', 'new sign-in'] as const)(
  'admits the active cold opening on the post-eligibility check with %s',
  async (scenario) => {
    const h = harness();
    const eligible = await h.eligibility();
    const eligibility = deferred<Response>();
    const snapshot = deferred<Response>();
    const transcript = deferred<typeof AGENT_TRANSCRIPT>();
    const selection = deferred<string>();
    const entry = deferred<string>();
    const final = deferred<string>();
    h.eligibility.mockClear().mockReturnValue(eligibility.promise);
    h.snapshot.mockReturnValue(snapshot.promise);
    vi.mocked(h.client.readAgentTranscript).mockReturnValue(transcript.promise);
    h.currentUser.mockResolvedValueOnce('alice').mockReturnValueOnce(selection.promise);
    if (scenario === 'late transcript') h.currentUser.mockReturnValueOnce(entry.promise);
    h.currentUser.mockReturnValueOnce(final.promise);

    const preparation = h.client.agentTransport!.prepareOpening('agt_1', 'alice');
    const opening = prepareOpeningReads(h.client, 'agt_1', preparation, lineage);
    preparation.handoff();
    const request = new AbortController();
    const counts: number[] = [];
    const publish = vi.fn(() => counts.push(h.currentUser.mock.calls.length));
    const settled = vi.fn();
    const loading = loadAgent(
      h.client,
      'agt_1',
      request.signal,
      true,
      undefined,
      lineage,
      publish,
    ).then(
      (value) => {
        settled();
        return { value };
      },
      (error: unknown) => ({ error }),
    );
    try {
      await waitFor(() => expect(h.client.readAgentTranscript).toHaveBeenCalledOnce());
      if (scenario !== 'late transcript') transcript.resolve(AGENT_TRANSCRIPT);
      eligibility.resolve(eligible);
      await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(2));
      expect(publish).not.toHaveBeenCalled();
      if (scenario === 'late transcript') {
        transcript.resolve(AGENT_TRANSCRIPT);
        await transcript.promise;
      }
      if (scenario === 'new sign-in') {
        clearAgentTransport(sessionStorage);
        agentTransportJournal(sessionStorage, 'alice', 'agt_1').select(true);
      }
      selection.resolve(scenario === 'foreign account' ? 'bob' : 'alice');
      if (scenario === 'foreign account' || scenario === 'new sign-in') {
        expect(await loading).toMatchObject({ error: { name: 'IdentityChangedError' } });
        expect(publish).not.toHaveBeenCalled();
        expect(h.snapshot).not.toHaveBeenCalled();
        return;
      }
      if (scenario === 'late transcript') {
        await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(3));
        expect(publish).not.toHaveBeenCalled();
        entry.resolve('alice');
      } else {
        await waitFor(() => expect(h.snapshot).toHaveBeenCalledOnce());
        expect(h.currentUser).toHaveBeenCalledTimes(2);
      }
      await waitFor(() => expect(publish).toHaveBeenCalledOnce());
      expect(counts).toEqual([scenario === 'ready' ? 2 : 3]);
      expect(publish).toHaveBeenCalledWith(
        expect.objectContaining({
          historyLoading: true,
          conversation: expect.objectContaining({ cursor: AGENT_TRANSCRIPT.throughSeq }),
        }),
      );
      snapshot.resolve(completeSnapshot());
      await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(counts[0]! + 1));
      expect(settled).not.toHaveBeenCalled();
      final.resolve('alice');
      expect(await loading).toMatchObject({ value: { historyLoading: false } });
      expect(h.post).not.toHaveBeenCalled();
    } finally {
      request.abort();
      eligibility.resolve(eligible);
      transcript.resolve(AGENT_TRANSCRIPT);
      selection.resolve('alice');
      entry.resolve('alice');
      final.resolve('alice');
      snapshot.resolve(completeSnapshot());
      await loading;
      opening.release();
      preparation.release();
    }
  },
);

async function opening(configure: (h: ReturnType<typeof harness>) => void = () => undefined) {
  const h = harness();
  h.head.mockImplementation(async () =>
    json({
      object: 'cma.agent.event_head',
      schema_version: 1,
      agent_id: 'agt_1',
      incarnation,
      through_cursor: cursor(0),
      active_turn: null,
    }),
  );
  configure(h);
  const view = renderHook(() =>
    useOpeningPreparation(h.client, 'agt_1', 'alice', true, false, lineage),
  );
  await waitFor(() => expect(h.snapshot).toHaveBeenCalledOnce());
  await waitFor(() => expect(h.head).toHaveBeenCalledOnce());
  return { h, view };
}

it('overlaps prepared replay with load admission and consumes each read only once', async () => {
  const { h, view } = await opening();
  const admission = deferred<string | undefined>();
  const final = deferred<string | undefined>();
  h.currentUser
    .mockClear()
    .mockReturnValueOnce(admission.promise)
    .mockReturnValueOnce(final.promise);
  const publish = vi.fn();
  const settled = vi.fn();
  const loading = loadAgent(
    h.client,
    'agt_1',
    new AbortController().signal,
    false,
    undefined,
    lineage,
    publish,
  ).then((ready) => {
    settled();
    return ready;
  });
  await Promise.resolve();
  expect(publish).not.toHaveBeenCalled();
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(h.head).toHaveBeenCalledOnce();
  admission.resolve('alice');
  await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(2));
  expect(publish).not.toHaveBeenCalled();
  expect(settled).not.toHaveBeenCalled();
  final.resolve('alice');
  expect(await loading).toMatchObject({ historyLoading: false, historyUnavailable: false });
  // No transient history-loading notice when the prepared history is complete.
  expect(publish).not.toHaveBeenCalled();
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(h.head).toHaveBeenCalledOnce();
  // Entry and final publication remain fresh. No preview is published.
  expect(h.currentUser).toHaveBeenCalledTimes(2);
  expect(
    new URL(h.snapshot.mock.calls[0]![0], 'https://fixture.invalid').searchParams.get('limit'),
  ).toBe('200');
  expect(h.post).not.toHaveBeenCalled();
  view.unmount();
});

it.each([
  { scenario: 'the same owner', entryOwner: 'alice', finalOwner: 'alice', rotateEpoch: false },
  {
    scenario: 'an owner change after the preview',
    entryOwner: 'alice',
    finalOwner: 'bob',
    rotateEpoch: false,
  },
  {
    scenario: 'an owner change before the preview',
    entryOwner: 'bob',
    finalOwner: 'bob',
    rotateEpoch: false,
  },
  {
    scenario: 'a new sign-in during the entry check',
    entryOwner: 'alice',
    finalOwner: 'alice',
    rotateEpoch: true,
  },
])(
  'publishes the cold transcript and final history only for the current opening with $scenario',
  async ({ entryOwner, finalOwner, rotateEpoch }) => {
    const h = harness();
    const eligible = await h.eligibility();
    const eligibility = deferred<Response>();
    const snapshot = deferred<Response>();
    const entry = deferred<string>();
    const live = deferred<string>();
    const final = deferred<string>();
    h.eligibility.mockClear().mockReturnValue(eligibility.promise);
    h.snapshot.mockReturnValue(snapshot.promise);
    h.head.mockResolvedValue(
      json({
        object: 'cma.agent.event_head',
        schema_version: 1,
        agent_id: 'agt_1',
        incarnation,
        through_cursor: cursor(4),
        active_turn: null,
      }),
    );
    vi.mocked(h.client.readAgentTranscript).mockResolvedValue(AGENT_TRANSCRIPT);
    const preparation = h.client.agentTransport!.prepareOpening('agt_1', 'alice');
    await waitFor(() => expect(h.eligibility).toHaveBeenCalledOnce());
    preparation.handoff();
    const opening = prepareOpeningReads(h.client, 'agt_1', preparation, lineage);
    await waitFor(() => expect(h.client.readAgentTranscript).toHaveBeenCalledOnce());
    eligibility.resolve(eligible);
    await waitFor(() => expect(h.snapshot).toHaveBeenCalledOnce());
    expect(h.currentUser).toHaveBeenCalledTimes(3);

    h.currentUser
      .mockReturnValueOnce(entry.promise)
      .mockReturnValueOnce(live.promise)
      .mockReturnValueOnce(final.promise);
    const proofCounts: number[] = [];
    const preview = vi.fn(() => proofCounts.push(h.currentUser.mock.calls.length));
    const completed = vi.fn();
    const request = new AbortController();
    const loading = loadAgent(
      h.client,
      'agt_1',
      request.signal,
      false,
      undefined,
      lineage,
      preview,
    ).then(
      (value) => {
        completed(value);
        return { value };
      },
      (error: unknown) => ({ error }),
    );
    try {
      await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(4));
      expect(preview).not.toHaveBeenCalled();
      if (rotateEpoch) clearAgentTransport(sessionStorage);
      const newJournal = rotateEpoch
        ? agentTransportJournal(sessionStorage, 'alice', 'agt_1')
        : undefined;
      newJournal?.select(true);
      const retained = newJournal?.retain('New sign-in request');
      entry.resolve(entryOwner);
      if (entryOwner === 'bob' || rotateEpoch) {
        expect(await loading).toMatchObject({ error: { name: 'IdentityChangedError' } });
        expect(preview).not.toHaveBeenCalled();
        expect(completed).not.toHaveBeenCalled();
        expect(h.currentUser).toHaveBeenCalledTimes(4);
        expect(h.post).not.toHaveBeenCalled();
        if (newJournal) expect(newJournal.read()).toEqual(retained);
        return;
      }
      await waitFor(() => expect(preview).toHaveBeenCalledOnce());
      expect(preview).toHaveBeenCalledWith(
        expect.objectContaining({
          historyLoading: true,
          conversation: expect.objectContaining({
            cursor: 4,
            messages: expect.arrayContaining([
              expect.objectContaining({ role: 'assistant', content: 'The repository is ready.' }),
            ]),
          }),
        }),
      );
      // The browser's bootstrap account read precedes these four transport reads.
      expect(proofCounts).toEqual([4]);
      expect(completed).not.toHaveBeenCalled();

      await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(5));
      expect(preview).toHaveBeenCalledOnce();
      live.resolve('alice');
      await waitFor(() =>
        expect(preview).toHaveBeenLastCalledWith(
          expect.objectContaining({
            historyLoading: true,
            conversation: expect.objectContaining({ agentCursor: cursor(4) }),
          }),
        ),
      );
      expect(proofCounts).toEqual([4, 5]);

      snapshot.resolve(completeSnapshot());
      await waitFor(() => expect(h.currentUser).toHaveBeenCalledTimes(6));
      expect(completed).not.toHaveBeenCalled();
      final.resolve(finalOwner);
      if (finalOwner === 'bob') {
        expect(await loading).toMatchObject({ error: { name: 'IdentityChangedError' } });
        expect(completed).not.toHaveBeenCalled();
      } else {
        expect(await loading).toMatchObject({ value: { historyLoading: false } });
        expect(completed).toHaveBeenCalledOnce();
      }
      expect(preview).toHaveBeenCalledTimes(2);
      expect(h.snapshot).toHaveBeenCalledOnce();
      expect(h.post).not.toHaveBeenCalled();
    } finally {
      request.abort();
      entry.resolve('alice');
      live.resolve('alice');
      final.resolve(finalOwner);
      snapshot.resolve(completeSnapshot());
      await loading;
      opening.release();
      preparation.release();
    }
  },
);

it.each(['history', 'usage', 'transcript', 'head'] as const)(
  'keeps early input publication while %s is pending',
  async (field) => {
    const pending = deferred<void>();
    const { h, view } = await opening((h) => {
      if (field === 'history')
        h.snapshot.mockImplementation(async () => {
          await pending.promise;
          return json(page([], 0));
        });
      else if (field === 'usage')
        vi.spyOn(h.client, 'readAgentUsage').mockImplementation(async () => {
          await pending.promise;
          return AGENT_USAGE;
        });
      else if (field === 'transcript')
        vi.spyOn(h.client, 'readAgentTranscript').mockImplementation(async () => {
          await pending.promise;
          return { agentId: 'agt_1', turns: [], throughSeq: 0 };
        });
      else {
        const readHead = h.head.getMockImplementation()!;
        h.head.mockImplementation(async () => {
          await pending.promise;
          return readHead();
        });
      }
    });
    const publish = vi.fn();
    const loading = loadAgent(
      h.client,
      'agt_1',
      new AbortController().signal,
      false,
      undefined,
      lineage,
      publish,
    );
    await waitFor(() => expect(publish).toHaveBeenCalled());
    expect(publish.mock.calls[0]![0].historyLoading).toBe(true);
    try {
      if (field === 'usage' || field === 'transcript')
        await waitFor(() =>
          expect(publish).toHaveBeenCalledWith(
            expect.objectContaining({
              historyLoading: true,
              conversation: expect.objectContaining({ agentCursor: cursor(0) }),
            }),
          ),
        );
    } finally {
      pending.resolve();
      expect(await loading).toMatchObject({ historyLoading: false, historyUnavailable: false });
      view.unmount();
    }
    expect(h.snapshot).toHaveBeenCalledOnce();
  },
);

it('checks the owner again before publishing a matching head while usage is pending', async () => {
  const usage = deferred<void>();
  const { h, view } = await opening((h) => {
    vi.spyOn(h.client, 'readAgentUsage').mockImplementation(async () => {
      await usage.promise;
      return AGENT_USAGE;
    });
  });
  const publish = vi.fn(() => {
    h.currentUser.mockResolvedValue('bob');
  });
  try {
    await expect(
      loadAgent(
        h.client,
        'agt_1',
        new AbortController().signal,
        false,
        undefined,
        lineage,
        publish,
      ),
    ).rejects.toMatchObject({ name: 'IdentityChangedError' });
    expect(publish).toHaveBeenCalled();
    expect(publish).not.toHaveBeenCalledWith(
      expect.objectContaining({
        conversation: expect.objectContaining({ agentCursor: cursor(0) }),
      }),
    );
    expect(h.post).not.toHaveBeenCalled();
  } finally {
    usage.resolve();
    view.unmount();
  }
});

it.each(['bob', undefined])(
  'refuses prefetched results when final authority becomes %s',
  async (owner) => {
    const { h, view } = await opening();
    // Entry succeeds; the final post-projection check must still be a new request.
    h.currentUser.mockResolvedValueOnce('alice').mockResolvedValue(owner);
    await expect(
      loadAgent(h.client, 'agt_1', new AbortController().signal, false, undefined, lineage),
    ).rejects.toMatchObject({ name: 'IdentityChangedError' });
    expect(h.snapshot).toHaveBeenCalledOnce();
    expect(h.post).not.toHaveBeenCalled();
    view.unmount();
  },
);

it('refuses completed replay across a same-account sign-in epoch change', async () => {
  const { h, view } = await opening();
  clearAgentTransport(sessionStorage);
  const newer = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  newer.select(true);
  const retained = newer.retain('New sign-in request');
  const publish = vi.fn();
  await expect(
    loadAgent(h.client, 'agt_1', new AbortController().signal, false, undefined, lineage, publish),
  ).rejects.toMatchObject({ name: 'IdentityChangedError' });
  expect(publish).not.toHaveBeenCalled();
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(newer.read()).toEqual(retained);
  view.unmount();
});

it('transfers replay cancellation to the load and rejects later use', async () => {
  const pending = deferred<void>();
  const { h, view } = await opening((h) => {
    const readHead = h.head.getMockImplementation()!;
    h.head.mockImplementation(async () => {
      await pending.promise;
      return readHead();
    });
    h.snapshot.mockImplementation(async () => {
      await pending.promise;
      return json(page([], 0));
    });
  });
  const request = new AbortController();
  const taken = takeOpeningReads(h.client, 'agt_1', request.signal, lineage)!;
  const reads = await taken.read();
  const signals = h.fetch.mock.calls
    .filter(([url]) => /events\/(snapshot|head)/.test(String(url)))
    .map(([, init]) => init!.signal!);
  expect(signals).toHaveLength(2);
  view.unmount();
  expect(signals.every((signal) => !signal.aborted)).toBe(true);
  request.abort();
  expect(signals.every((signal) => signal.aborted)).toBe(true);
  expect(reads.assertCurrent).toThrow();
  taken.dispose();
  pending.resolve();
  await Promise.allSettled([reads.replay!.firstPage, reads.replay!.head]);
  expect(h.snapshot).toHaveBeenCalledOnce();
  expect(h.post).not.toHaveBeenCalled();
});

it.each([403, 503])(
  'retains a prepared HTTP %s failure without a replacement page',
  async (status) => {
    const { h, view } = await opening((h) =>
      h.snapshot.mockImplementation(async () =>
        json(
          {
            error: {
              type: 'server_error',
              code: 'agent_read_unavailable',
              message: 'Read refused by fixture',
              param: null,
            },
          },
          status,
        ),
      ),
    );
    const loading = loadAgent(
      h.client,
      'agt_1',
      new AbortController().signal,
      true,
      undefined,
      lineage,
    );
    if (status === 403) await expect(loading).rejects.toMatchObject({ status: 403 });
    else expect(await loading).toMatchObject({ historyLoading: false, historyUnavailable: true });
    expect(h.snapshot).toHaveBeenCalledOnce();
    view.unmount();
  },
);

it('does not start replay when the exact selected transport is legacy', async () => {
  const h = harness();
  agentTransportJournal(sessionStorage, 'alice', 'agt_1').select(false);
  const preparation = h.client.agentTransport!.prepareOpening('agt_1', 'alice');
  const lease = prepareOpeningReads(h.client, 'agt_1', preparation, lineage);
  const taken = takeOpeningReads(h.client, 'agt_1', new AbortController().signal, lineage)!;
  try {
    const reads = await taken.read();
    expect(await reads.replay?.firstPage).toBeUndefined();
    expect(await reads.replay?.head).toBeUndefined();
    expect(h.snapshot).not.toHaveBeenCalled();
    expect(h.head).not.toHaveBeenCalled();
  } finally {
    taken.dispose();
    lease.release();
    preparation.release();
  }
});

it('recaptures a newer fixed prefix when transcript outgrows the prepared page', async () => {
  const { h, view } = await opening((h) => {
    vi.mocked(h.client.readAgentTranscript).mockResolvedValue(AGENT_TRANSCRIPT);
    h.snapshot
      .mockResolvedValueOnce(json(page([], 0)))
      .mockImplementation(async () =>
        json(
          page(
            [
              item(1, { type: 'turn_started', turn_sequence: 1 }),
              item(2, { type: 'message', role: 'user', content: 'Inspect this repository.' }),
              item(3, { type: 'message', role: 'assistant', content: 'The repository is ready.' }),
              item(4, { type: 'turn_completed', turn_sequence: 1 }),
            ],
            4,
          ),
        ),
      );
  });
  const result = await loadAgent(
    h.client,
    'agt_1',
    new AbortController().signal,
    false,
    undefined,
    lineage,
  );
  expect(result).toMatchObject({ historyUnavailable: false, conversation: { cursor: 4 } });
  expect(result.v2Items).toHaveLength(4);
  expect(h.snapshot).toHaveBeenCalledTimes(2);
  for (const [url] of h.snapshot.mock.calls)
    expect(new URL(url, 'https://fixture.invalid').searchParams.get('limit')).toBe('200');
  view.unmount();
});
