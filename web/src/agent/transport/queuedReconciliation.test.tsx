import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createClient, RequestAborted } from '@cma/client';
import { createAgentTransport } from './client';
import { QueuedCommandTracker } from './queuedCommandTracker';
import { IdentityChangedError } from './identity';
import { useQueuedInputs } from './queuedInputsStatus';
import { json } from './controller.fixture';
import {
  deferred,
  expiryAfterEdit,
  reconciliationHarness,
  status,
  unavailable,
} from './queuedReconciliation.fixture';
import { queuePresentation } from '../queuePresentation';
import { QueuedInputOutcomes } from '../QueuedInputOutcomes';
import { queuedOutcomeText } from './queuedCommandOutcomes';
import type { ConversationState } from '../model';
import { anotherSession } from './anotherSession.fixture';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
  vi.spyOn(Math, 'random').mockReturnValue(0);
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const advance = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const identity = () => false;
const empty: ConversationState = {
  messages: [],
  toolCalls: [],
  reasoning: [],
  approvals: [],
  plans: [],
  recovery: [],
  cursor: 0,
};

it.each(['send', 'interrupt'] as const)(
  'restores the saved edit from the original expired card after %s and rebuilding the tracker',
  async (admission) => {
    const h = expiryAfterEdit(admission);
    h.admit(1, 'Message 1');
    const hook = renderHook(({ session }) => useQueuedInputs(session, true, false, '0', identity), {
      initialProps: { session: h.session },
    });
    await advance();
    await act(() => hook.result.current.edit(hook.result.current.items[0]!, 'Saved edit'));
    await advance(2000);
    const restore = vi.fn<(text: string) => void>();
    const card = () => {
      const { outcomes, refresh } = hook.result.current;
      return <QueuedInputOutcomes items={outcomes} onRefresh={refresh} onRestore={restore} />;
    };
    const view = render(card());
    const writes = () => h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST');
    fireEvent.click(screen.getByRole('button', { name: 'Restore to draft' }));
    expect(restore).toHaveBeenLastCalledWith('Saved edit');
    h.admit(2, 'Saved edit');
    for (const session of [anotherSession(h.session), h.reload()]) {
      hook.rerender({ session });
      await advance();
      view.rerender(card());
      expect(screen.getByText('Saved edit')).toBeVisible();
      fireEvent.click(screen.getByRole('button', { name: 'Restore to draft' }));
      expect(restore).toHaveBeenLastCalledWith('Saved edit');
      expect(writes()).toHaveLength(1);
    }
  },
);

it('reconciles nine admitted messages across three discovery pages into six deliveries and three expiries', async () => {
  const h = reconciliationHarness();
  h.setRows([1, 2, 3, 4, 5, 6, 7, 8, 9]);
  const hook = renderHook(
    ({ messages }) => useQueuedInputs(h.session, true, false, '0', identity, 0, messages),
    { initialProps: { messages: empty.messages } },
  );
  await advance();
  expect(h.list.mock.calls.map(([after]) => after)).toEqual([0, 3, 6]);
  expect(hook.result.current.items).toHaveLength(9);
  h.setRows([]);
  h.command.mockImplementation(async (id) => json(status(id, id <= 6 ? 'completed' : 'expired')));
  await advance(2000);
  expect(hook.result.current.outcomes.filter((row) => row.kind === 'completed')).toHaveLength(6);
  await advance(2000);
  const view = hook.result.current;
  expect(view.items).toEqual([]);
  expect(queuePresentation(empty, [], view).messages).toHaveLength(6);
  expect(view.outcomes.filter((row) => row.kind === 'expired')).toHaveLength(3);
  const messages: ConversationState['messages'] = [1, 2, 3, 4, 5, 6].map((id) => ({
    id: `event_${id}`,
    commandId: `cmd_${id}`,
    responseId: `resp_${id}`,
    role: 'user',
    content: `Message ${id}`,
    status: 'complete',
  }));
  hook.rerender({ messages });
  const presented = queuePresentation({ ...empty, messages }, [], view);
  expect(presented.messages).toEqual([]);
  expect(presented.outcomes.map((row) => row.commandId)).toEqual(['cmd_7', 'cmd_8', 'cmd_9']);
  act(() => hook.result.current.refresh());
  await advance(60000);
  expect(hook.result.current.outcomes.filter((row) => row.kind === 'completed')).toEqual([]);
  expect(h.command).toHaveBeenCalledTimes(9);
  expect(h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(0);
  hook.unmount();
});

it.each(['queued', 'starting'] as const)(
  'keeps missing %s commands visible through a tail gap and correlates only command IDs',
  async (kind) => {
    const h = reconciliationHarness();
    h.setRows([1]);
    const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
    await advance();
    h.setRows([]);
    h.command.mockImplementation(async (id) => json(status(id, kind)));
    await advance(2000);
    const outcome = hook.result.current.outcomes[0]!;
    expect(outcome.kind).toBe(kind === 'queued' ? 'waiting' : 'starting');
    expect(outcome.terminal).toBe(false);
    const other = {
      ...empty,
      messages: [
        {
          id: 'event',
          commandId: 'other',
          role: 'user' as const,
          content: 'Message 1',
          status: 'complete' as const,
        },
      ],
    };
    expect(queuePresentation(other, [], hook.result.current).outcomes).toHaveLength(1);
    expect(
      queuePresentation(
        { ...other, messages: [{ ...other.messages[0]!, commandId: 'cmd_1' }] },
        [],
        hook.result.current,
      ).outcomes,
    ).toEqual([]);
    await advance(10000);
    expect(h.command).toHaveBeenCalledTimes(2);
    hook.unmount();
  },
);

it('does not repeat a failed run in the queue before or after a follow-up', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  h.command.mockImplementation(async (id) =>
    json({ ...status(id, 'completed'), status: 'failed', failure: 'execution_failed' }),
  );
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
  await advance();
  const queue = hook.result.current;
  expect(queue.outcomes).toContainEqual(
    expect.objectContaining({ kind: 'delivered', terminal: true }),
  );
  for (const input of [undefined, 'Earlier message']) {
    const restored = { ...queue, outcomes: queue.outcomes.map((item) => ({ ...item, input })) };
    for (const activeRunId of [undefined, '2']) {
      const { outcomes } = queuePresentation({ ...empty, activeRunId }, [], restored);
      expect(outcomes).toEqual([]);
    }
  }
  expect(h.command).toHaveBeenCalledOnce();
  expect(h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(0);
  hook.unmount();
});

it('retires an unresolved send notice only for the matching durable turn result', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  h.command.mockImplementation(async (id) =>
    json({ ...status(id, 'starting'), status: 'failed', failure: 'execution_failed' }),
  );
  const delivered = {
    id: 'event:2',
    runId: '1',
    role: 'user',
    status: 'complete',
    content: 'My message',
    commandId: 'cmd_1',
    responseId: 'resp_1',
  } as const;
  const reply = {
    id: 'event:3',
    runId: '1',
    role: 'assistant',
    status: 'complete',
    content: 'My answer',
    finalAnswer: true,
  } as const;
  function View({
    messages,
    turnOutcomes = { '1': 'completed' },
  }: Pick<ConversationState, 'messages' | 'turnOutcomes'>) {
    const queue = useQueuedInputs(h.session, true, false, '0', identity);
    const { outcomes } = queuePresentation({ ...empty, messages, turnOutcomes }, [], queue);
    return <QueuedInputOutcomes items={outcomes} onRefresh={queue.refresh} />;
  }
  const view = render(<View messages={[]} />);
  await advance();
  expect(screen.getByRole('article', { name: 'Previously submitted message' })).toBeVisible();
  view.rerender(<View messages={[delivered]} turnOutcomes={{ '1': 'failed' }} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).not.toBeInTheDocument();
  view.rerender(<View messages={[delivered]} turnOutcomes={{ '1': 'interrupted' }} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).not.toBeInTheDocument();
  for (const messages of [
    [{ ...delivered, commandId: 'cmd_2' }, reply],
    [{ ...delivered, responseId: 'resp_2' }, reply],
    [{ ...delivered, liveOnly: true }, reply],
    [delivered],
    [delivered, { ...reply, finalAnswer: false }],
    [delivered, { ...reply, liveOnly: true }],
    [delivered, { ...reply, runId: '2' }],
  ]) {
    view.rerender(<View messages={messages} />);
    expect(screen.getByText(queuedOutcomeText.failed)).toBeVisible();
  }
  view.rerender(<View messages={[delivered, reply]} turnOutcomes={{ '1': 'failed' }} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).not.toBeInTheDocument();
  view.rerender(<View messages={[delivered, reply]} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).not.toBeInTheDocument();
  expect(h.command).toHaveBeenCalledOnce();
  expect(h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(0);
});

it('shows Needs review for an admitted command and stops automatic status reads', async () => {
  const h = reconciliationHarness();
  const conversation: ConversationState = {
    ...empty,
    messages: [
      { id: 'event', commandId: 'cmd_1', role: 'user', content: 'Message 1', status: 'complete' },
    ],
  };
  function View() {
    const queue = useQueuedInputs(h.session, true, false, '0', identity);
    const { outcomes } = queuePresentation(conversation, [], queue);
    return <QueuedInputOutcomes items={outcomes} onRefresh={queue.refresh} />;
  }

  h.setRows([1]);
  const view = render(<View />);
  await advance();
  expect(screen.queryByText('Needs review')).not.toBeInTheDocument();
  h.setRows([]);
  h.command.mockImplementation(async (id) =>
    json({ ...status(id, 'starting'), review_required: true }),
  );
  await advance(4000);
  expect(screen.getByText('Needs review')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Refresh status' })).toBeVisible();
  await advance(60000);
  expect(screen.getByText('Needs review')).toBeVisible();
  expect(h.command).toHaveBeenCalledTimes(1);
  expect(h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST')).toHaveLength(0);
  view.unmount();
});

it('retains and fairly drains restored history beyond the batch bound, with at most two command reads in flight', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(Array.from({ length: 25 }, (_, i) => `cmd_${i + 1}`));
  let inFlight = 0;
  let maximum = 0;
  h.command.mockImplementation(async (id) => {
    inFlight++;
    maximum = Math.max(maximum, inFlight);
    await new Promise((resolve) => setTimeout(resolve, 10));
    inFlight--;
    return id <= 8 ? unavailable(503) : json(status(id, 'expired'));
  });
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
  await advance(100);
  expect(h.command).toHaveBeenCalledTimes(8);
  expect(hook.result.current.managedCommandIds.size).toBe(25);
  await advance(6200);
  expect(new Set(h.command.mock.calls.map(([id]) => id)).size).toBe(25);
  expect(maximum).toBe(2);
  expect(hook.result.current.outcomes).toHaveLength(17);
  expect(hook.result.current.outcomes.every((outcome) => outcome.input === undefined)).toBe(true);
  const terminalReads = h.command.mock.calls.filter(([id]) => id > 8).length;
  await advance(60000);
  expect(h.command.mock.calls.filter(([id]) => id > 8)).toHaveLength(terminalReads);
  expect(hook.result.current.error).toContain('could not be confirmed');
  hook.unmount();
});

it.each([404, 403, 429, 503])(
  'retains known text and unknown status after command HTTP %s, without replay',
  async (code) => {
    const h = reconciliationHarness();
    h.setRows([1]);
    const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
    await advance();
    h.setRows([]);
    h.command.mockImplementation(async () => unavailable(code));
    await advance(2000);
    expect(hook.result.current.outcomes[0]).toMatchObject({
      commandId: 'cmd_1',
      input: 'Message 1',
      kind: 'unknown',
      terminal: false,
    });
    await advance(30000);
    expect(h.command.mock.calls.length).toBeGreaterThan(1);
    expect(h.command.mock.calls.length).toBeLessThan(8);
    expect(h.fetch.mock.calls.every(([, init]) => init?.method !== 'POST')).toBe(true);
    hook.unmount();
  },
);

it('does not let discovery failure block known command reconciliation', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  h.list.mockImplementation(async () => unavailable(404));
  h.command.mockImplementation(async (id) => json(status(id, 'expired')));
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
  await advance();
  expect(hook.result.current.outcomes[0]?.kind).toBe('expired');
  hook.unmount();
});

it('respects a shared Retry-After floor through refresh and event hints', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1', 'cmd_2', 'cmd_3']);
  h.command.mockImplementation(async () => unavailable(429, '60'));
  const hook = renderHook(
    ({ revision }) => useQueuedInputs(h.session, true, false, revision, identity),
    { initialProps: { revision: '0' } },
  );
  await advance();
  const count = h.command.mock.calls.length;
  expect(count).toBeLessThanOrEqual(2);
  for (let i = 0; i < 20; i++) {
    hook.rerender({ revision: String(i + 1) });
    act(() => hook.result.current.refresh());
    await advance(2000);
  }
  expect(h.command).toHaveBeenCalledTimes(count);
  await advance(20000);
  expect(h.command.mock.calls.length).toBeGreaterThan(count);
  hook.unmount();
});

it.each(['agent', 'response', 'command', 'null-response'])(
  'rejects mismatched %s evidence for an absent command',
  async (mismatch) => {
    const h = reconciliationHarness();
    const accepted = h.journal.retain('Original');
    h.journal.accepted(accepted.key, { commandId: 'cmd_1', responseId: 'resp_1' });
    const value = status(1, 'expired');
    h.command.mockImplementation(async () =>
      json({
        ...value,
        receipt: {
          ...value.receipt,
          ...(mismatch === 'agent'
            ? { agent_id: 'another-agent' }
            : mismatch === 'response'
              ? { response_id: 'another-response' }
              : mismatch === 'command'
                ? { command_id: 'cmd_2' }
                : { response_id: null }),
        },
      }),
    );
    const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
    await advance();
    expect(hook.result.current.outcomes[0]).toMatchObject({ kind: 'unknown', terminal: false });
    hook.unmount();
  },
);

it('discards a late status after the session is replaced or access is disabled', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  const pending = deferred<Response>();
  h.command.mockReturnValue(pending.promise);
  const hook = renderHook(
    ({ enabled, session }) => useQueuedInputs(session, enabled, false, '0', identity),
    { initialProps: { enabled: true, session: h.session } },
  );
  await advance();
  hook.rerender({ enabled: false, session: h.session });
  await act(async () => pending.resolve(json(status(1, 'expired'))));
  expect(hook.result.current.outcomes).toEqual([]);
  sessionStorage.clear();
  const next = reconciliationHarness();
  hook.rerender({ enabled: true, session: next.session });
  await advance();
  expect(hook.result.current.outcomes).toEqual([]);
  expect(next.command).not.toHaveBeenCalled();
  hook.unmount();
});

it.each([1, 2, 8])('uses adjacent read proofs to reconcile %i commands', async (count) => {
  const h = reconciliationHarness();
  const session = await createAgentTransport(createClient({ fetch: h.fetch }), {
    storage: sessionStorage,
    currentUser: h.currentUser,
  }).open('agt_1');
  h.currentUser.mockClear();
  h.journal.queuedInputs.remember(Array.from({ length: count }, (_, i) => `cmd_${i + 1}`));
  const tracker = new QueuedCommandTracker(session!, 0);
  await tracker.observe(new AbortController().signal, () => false, identity);
  expect(h.list).toHaveBeenCalledOnce();
  expect(h.command).toHaveBeenCalledTimes(count);
  expect(tracker.snapshot().outcomes).toHaveLength(count);
  // One opening check, one after discovery, then one after each concurrent pair.
  expect(h.currentUser).toHaveBeenCalledTimes(2 + Math.ceil(count / 2));
});

it.each(['expired', 'invalidated'] as const)(
  'refuses the next command read with an %s proof and a changed account',
  async (change) => {
    const h = reconciliationHarness();
    h.journal.queuedInputs.remember(['cmd_1']);
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000);
    vi.spyOn(h.journal.queuedInputs, 'remember').mockImplementation(() => {
      if (change === 'expired') {
        now.mockReturnValue(1251);
        h.currentUser.mockResolvedValue('bob');
      } else h.journal.invalidate();
      return new Set<string>();
    });
    const tracker = new QueuedCommandTracker(h.session, 0);
    await expect(
      tracker.observe(
        new AbortController().signal,
        () => false,
        (error) => error instanceof IdentityChangedError,
      ),
    ).rejects.toBeInstanceOf(IdentityChangedError);
    expect(h.command).not.toHaveBeenCalled();
  },
);

it('rechecks identity after a failed read while another worker is still waiting', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1', 'cmd_2', 'cmd_3']);
  const delayed = deferred<Response>();
  h.command
    .mockImplementationOnce(async () => {
      h.currentUser.mockResolvedValue('bob');
      return unavailable(503);
    })
    .mockReturnValueOnce(delayed.promise);
  const tracker = new QueuedCommandTracker(h.session, 0);
  await expect(
    tracker.observe(
      new AbortController().signal,
      () => false,
      (error) => error instanceof IdentityChangedError,
    ),
  ).rejects.toBeInstanceOf(IdentityChangedError);
  delayed.resolve(json(status(2, 'completed')));
  await advance();
  expect(h.command.mock.calls.map(([id]) => id)).toEqual([1, 2]);
  expect(tracker.snapshot().outcomes).toEqual([]);
});

it('stops an adjacent batch if the first command read aborts observation', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1', 'cmd_2']);
  const request = new AbortController();
  h.command.mockImplementationOnce(async () => {
    request.abort();
    return json(status(1, 'completed'));
  });
  const tracker = new QueuedCommandTracker(h.session, 0);
  await expect(tracker.observe(request.signal, () => false, identity)).rejects.toBeInstanceOf(
    RequestAborted,
  );
  expect(h.command).toHaveBeenCalledOnce();
  expect(tracker.snapshot().outcomes).toEqual([]);
});

it('requires authorization after reading a restored command before publishing its outcome', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  h.command.mockImplementation(async (id) => {
    h.currentUser.mockResolvedValue('bob');
    return json(status(id, 'expired'));
  });
  const changed = vi.fn(() => true);
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', changed));
  await advance();
  expect(hook.result.current.outcomes).toEqual([]);
  expect(changed).toHaveBeenCalledOnce();
  await advance(60000);
  expect(h.command).toHaveBeenCalledOnce();
  hook.unmount();
});
