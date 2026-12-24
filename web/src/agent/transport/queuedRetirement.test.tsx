import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ConversationMessage } from '../model';
import { json } from './controller.fixture';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { QueuedCommandTracker } from './queuedCommandTracker';
import { useQueuedInputs } from './queuedInputsStatus';
import {
  deferred,
  reconciliationHarness,
  status,
  unavailable,
} from './queuedReconciliation.fixture';
import { anotherSession } from './anotherSession.fixture';

const identityChanged = () => false;
const advance = () => act(() => vi.advanceTimersByTimeAsync(0));
const receipt = (id: number) => ({ commandId: `cmd_${id}`, responseId: `resp_${id}` });
const recorded = (id: number): ConversationMessage => ({
  ...receipt(id),
  id: `event:${id}`,
  role: 'user',
  status: 'complete',
  content: `Message ${id}`,
});
const managedKey = () =>
  Array.from({ length: sessionStorage.length }, (_, index) => sessionStorage.key(index)).find(
    (key) => key?.endsWith(':managed'),
  )!;
function productionManagedCommands(key: string): ReadonlySet<string> {
  // Web 0b29ac19f3 validates the entire command ID array before allowing recovery.
  const source = sessionStorage.getItem(key);
  if (source === null) return new Set();
  const value: unknown = JSON.parse(source);
  if (
    !Array.isArray(value) ||
    value.some((entry) => typeof entry !== 'string' || !entry || entry.length > 256)
  )
    throw new Error('Your queued message status could not be recovered.');
  return new Set(value as string[]);
}
const fetchCount = (h: ReturnType<typeof reconciliationHarness>, lists: number, points: number) => {
  expect(h.list).toHaveBeenCalledTimes(lists);
  expect(h.command).toHaveBeenCalledTimes(points);
  expect(h.fetch.mock.calls.filter(([, init]) => init?.method === 'POST')).toEqual([]);
};

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it('preserves delivery across a round trip through the production ID format', () => {
  const { journal } = reconciliationHarness();
  const queue = journal.queuedInputs;
  queue.remember(['cmd_1']);
  const key = managedKey();
  sessionStorage.setItem(key, JSON.stringify(['cmd_1']));

  queue.remember([{ ...receipt(1), delivered: true }]);
  const rollbackIds = productionManagedCommands(key);
  expect([...rollbackIds]).toEqual(['cmd_1']);
  sessionStorage.setItem(key, JSON.stringify([...rollbackIds, 'cmd_2']));

  expect([...journal.queuedInputs.observations().values()]).toEqual([
    { ...receipt(1), delivered: true },
    { commandId: 'cmd_2' },
  ]);
});

it('keeps legacy IDs, Send and interruption proof scoped through access toggles and reload', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1']);
  sessionStorage.setItem(managedKey(), JSON.stringify(['cmd_1']));
  const input = h.journal.retain('Latest Send');
  h.journal.accepted(input.key, receipt(2));
  h.journal.interruption.retain({
    key: 'interrupt',
    responseId: 'resp_old',
    receipt: null,
    body: { text: 'Latest interruption', turn_sequence: 1, expected_agent_revision: 1 },
  });
  h.journal.interruption.accepted('interrupt', { ...receipt(3), controlId: 'cmd_stop' });
  h.command.mockImplementation(async (id) => json(status(id, 'completed')));
  const first = renderHook(
    ({ enabled }) => useQueuedInputs(h.session, enabled, false, '0', identityChanged),
    { initialProps: { enabled: true } },
  );
  await advance();
  first.rerender({ enabled: false });
  expect(first.result.current.outcomes).toEqual([]);
  first.rerender({ enabled: true });
  await advance();
  expect(first.result.current.outcomes.map((outcome) => outcome.commandId)).toEqual([
    'cmd_2',
    'cmd_3',
  ]);
  first.unmount();

  const reloaded = reconciliationHarness();
  reloaded.command.mockImplementation(async () => unavailable(503));
  const second = renderHook(() =>
    useQueuedInputs(reloaded.session, true, false, '0', identityChanged),
  );
  await advance();
  expect(second.result.current.outcomes).toMatchObject([
    { commandId: 'cmd_2', kind: 'completed' },
    { commandId: 'cmd_3', kind: 'completed' },
  ]);
  fetchCount(h, 2, 3);
  fetchCount(reloaded, 1, 0);
  second.unmount();
  const otherOwner = agentTransportJournal(sessionStorage, 'bob', 'agt_1');
  otherOwner.select(true);
  expect(otherOwner.queuedInputs.managedCommands().size).toBe(0);
  clearAgentTransport(sessionStorage);
  expect(reconciliationHarness().journal.queuedInputs.managedCommands().size).toBe(0);
  expect(() => h.journal.queuedInputs.managedCommands()).toThrow();
});

it('saves a unique recorded delivery for a legacy command before the first lookup', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember(['cmd_1', 'cmd_2']);
  sessionStorage.setItem(managedKey(), JSON.stringify(['cmd_1', 'cmd_2']));
  h.command.mockImplementation(async () => unavailable(503));
  const tracker = new QueuedCommandTracker(h.session, 0);
  tracker.observeTranscript([
    recorded(1),
    recorded(2),
    { ...recorded(2), id: 'event:3', responseId: 'resp_other' },
  ]);
  tracker.observeTranscript([]);
  await tracker.observe(new AbortController().signal, () => false, identityChanged);
  expect(tracker.snapshot().outcomes).toEqual([]);
  expect(h.journal.queuedInputs.observations().get('cmd_1')).toMatchObject({
    ...receipt(1),
    delivered: true,
  });
  expect(h.journal.queuedInputs.observations().get('cmd_2')).toEqual({ commandId: 'cmd_2' });
  fetchCount(h, 1, 2);
});

it('rechecks a restored review and accepts a completed command', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember([
    { ...receipt(1), outcome: { kind: 'review', terminal: false } },
  ]);
  h.command.mockImplementation(async () => json(status(1, 'completed')));
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identityChanged));
  await advance();
  expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
  expect(hook.result.current.outcomes).toMatchObject([{ kind: 'completed', terminal: true }]);
  expect(h.journal.queuedInputs.observations().get('cmd_1')?.outcome?.kind).toBe('completed');
});

it('parks a failed review check until the next explicit refresh', async () => {
  const h = reconciliationHarness();
  h.journal.queuedInputs.remember([
    { ...receipt(1), outcome: { kind: 'review', terminal: false } },
  ]);
  h.command.mockImplementation(async () => unavailable(503));
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identityChanged));
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
  expect(hook.result.current.outcomes).toMatchObject([{ kind: 'review', terminal: false }]);

  act(() => hook.result.current.refresh());
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(h.command.mock.calls).toEqual([[1], [1]]);
  expect(hook.result.current.outcomes).toMatchObject([{ kind: 'review', terminal: false }]);

  h.command.mockImplementation(async () => json(status(1, 'completed')));
  act(() => hook.result.current.refresh());
  await advance();
  expect(h.command.mock.calls).toEqual([[1], [1], [1]]);
  expect(hook.result.current.outcomes).toMatchObject([{ kind: 'completed', terminal: true }]);
});

it('settles only the current exact removal and preserves recovery for replaced requests and failed storage', async () => {
  const h = reconciliationHarness();
  const journal = h.journal.queuedInputs;
  const remove = (id: number, key: string) =>
    journal.retain({
      ...receipt(id),
      key,
      revision: 7,
      original: `Message ${id}`,
      action: 'remove',
    });
  const original = remove(1, 'original');
  const edit = journal.retain({
    ...receipt(3),
    key: 'edit',
    revision: 7,
    original: 'Message 3',
    action: 'edit',
    text: 'Saved edit',
  });
  const exact = remove(4, 'exact');
  remove(5, 'storage-fails');
  h.session.recordAcceptedInput(receipt(6), 'Message 6');
  const retainedKey = managedKey().replace(/:managed$/, '');
  const legacyKey = retainedKey.replace(/:queued-inputs:[^:]+$/, ':queued-cancellation:v1');
  const epoch = retainedKey.split(':').at(-1)!;
  sessionStorage.setItem(
    legacyKey,
    JSON.stringify({
      agent: 'agt_1',
      epoch,
      intent: {
        key: 'legacy',
        responseId: 'resp_2',
        commandId: null,
        body: { source_command_id: 'cmd_2', expected_command_revision: 7 },
      },
    }),
  );
  // The page reads the storage once, when it opens the Agent.
  agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const pending = deferred<Response>();
  h.command.mockImplementation(async (id) => (id === 1 ? pending.promise : unavailable(503)));
  const hook = renderHook(
    ({ messages }) => useQueuedInputs(h.session, true, false, '0', identityChanged, 0, messages),
    {
      initialProps: {
        messages: [
          recorded(3),
          recorded(4),
          recorded(5),
          recorded(6),
          { ...recorded(2), responseId: undefined },
        ],
      },
    },
  );
  const settle = journal.settle.bind(journal);
  vi.spyOn(journal, 'settle').mockImplementation((intent, unapplied) => {
    if (intent.commandId === 'cmd_5') throw new Error('Full');
    settle(intent, unapplied);
  });
  await advance();
  expect(h.command).toHaveBeenCalledWith(1);
  settle(original);
  const replacement = remove(1, 'replacement');
  await act(async () =>
    pending.resolve(json({ ...status(1, 'completed'), status: 'in_progress' })),
  );
  await advance();
  hook.rerender({ messages: [] });
  expect(journal.read()).toEqual([
    edit,
    expect.objectContaining({ key: 'storage-fails' }),
    replacement,
  ]);
  expect(journal.read()).not.toContainEqual(exact);
  expect(h.journal.queuedCancellation.read()?.key).toBe('legacy');
  const queue = hook.result.current;
  expect(queue.items.filter((item) => item.needsRecovery).map((item) => item.commandId)).toEqual([
    'cmd_3',
    'cmd_5',
    'cmd_1',
    'cmd_2',
  ]);
  expect(queue.items.find((item) => item.commandId === 'cmd_3')?.pendingEdit).toBe('Saved edit');
  expect(
    queue.outcomes.find((item) => item.commandId === 'cmd_6' && item.kind === 'unknown'),
  ).toBeUndefined();
  expect(queue.error).toMatch(/recovery/i);
  fetchCount(h, 1, 6);
});

it('retires quiet commands from all stores while cumulative admission still wakes discovery', async () => {
  const h = reconciliationHarness();
  const tracker = new QueuedCommandTracker(h.session, 0);
  const snapshotSession = anotherSession(h.session);
  const signal = new AbortController().signal;
  const observe = () => tracker.observe(signal, () => false, identityChanged);
  h.command.mockImplementation(async (id) => json(status(id, id === 1 ? 'expired' : 'completed')));
  for (let id = 1; id <= 5; id++) h.session.recordAcceptedInput(receipt(id), `Message ${id}`);
  await observe();
  expect(tracker.snapshot().outcomes).toHaveLength(5);
  for (let id = 6; id <= 10; id++) h.session.recordAcceptedInput(receipt(id), `Message ${id}`);
  await observe();
  await observe();
  for (const ids of [
    tracker.snapshot().managedCommandIds,
    h.journal.queuedInputs.managedCommands(),
    new Set(Array.from(snapshotSession.knownInputs(), ({ receipt }) => receipt.commandId)),
  ])
    expect([...ids]).toEqual(['cmd_1']);
  fetchCount(h, 3, 10);

  h.session.recordAcceptedInput(receipt(11), 'Message 11');
  const hook = renderHook(() =>
    useQueuedInputs(
      snapshotSession,
      true,
      false,
      '0',
      identityChanged,
      snapshotSession.admittedInputCount,
    ),
  );
  await advance();
  expect(hook.result.current.outcomes).toContainEqual(
    expect.objectContaining({ commandId: 'cmd_11', kind: 'completed' }),
  );
  h.session.recordAcceptedInput(receipt(12), 'Message 12');
  hook.rerender();
  await advance();
  expect(snapshotSession.admittedInputCount).toBe(12);
  expect(Array.from(snapshotSession.knownInputs(), ({ receipt }) => receipt.commandId)).toEqual([
    'cmd_1',
    'cmd_12',
  ]);
  expect(hook.result.current.outcomes).toMatchObject([
    { commandId: 'cmd_1', kind: 'expired' },
    { commandId: 'cmd_12', kind: 'completed' },
  ]);
  fetchCount(h, 5, 12);
});

it('retries retirement after a storage failure while preserving admissions and active review ownership', async () => {
  const h = reconciliationHarness();
  const binding = { ...receipt(2), turnSequence: 2 };
  h.session.recordAcceptedInput(receipt(1), 'First');
  h.session.recordAcceptedInput(receipt(2), 'Active');
  h.command.mockImplementation(async (id) => json(status(id, 'completed')));
  const tracker = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  const observe = () => tracker.observe(signal, () => false, identityChanged);
  await observe();
  const hold = deferred<Response>();
  h.list.mockReturnValueOnce(hold.promise);
  const scan = observe();
  await advance();
  h.session.recordAcceptedInput(receipt(3), 'New admission during list');
  const write = Storage.prototype.setItem;
  const key = managedKey();
  const storage = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (
    this: Storage,
    name,
    value,
  ) {
    if (name === key) throw new Error('Full');
    write.call(this, name, value);
  });
  hold.resolve(
    json({ object: 'cma.agent.queued_inputs', agent_id: 'agt_1', data: [], next_after: null }),
  );
  await scan;
  expect([...h.journal.queuedInputs.managedCommands()]).toEqual(['cmd_1', 'cmd_2', 'cmd_3']);
  expect(tracker.snapshot().error).toMatch(/could not be saved/);
  storage.mockRestore();

  const fetch = h.fetch.getMockImplementation()!;
  let reviewRequired = false;
  h.fetch.mockImplementation((input, init) =>
    String(input).endsWith('/command-reviews')
      ? Promise.resolve(
          reviewRequired
            ? json({
                object: 'cma.agent.command_reviews',
                agent_id: 'agt_1',
                data: [
                  {
                    command_id: 'cmd_2',
                    response_id: 'resp_2',
                    status: 'in_progress',
                    delivery: 'recovery_required',
                    review_required: true,
                  },
                ],
                next_after: null,
              })
            : unavailable(404),
        )
      : fetch(input, init),
  );
  const hook = renderHook(() =>
    useQueuedInputs(h.session, true, false, '0', identityChanged, 0, [], binding),
  );
  await advance();
  expect([...h.journal.queuedInputs.managedCommands()]).toEqual(['cmd_2', 'cmd_3']);
  expect(hook.result.current.outcomes).toMatchObject([
    { commandId: 'cmd_2', kind: 'completed' },
    { commandId: 'cmd_3', kind: 'completed' },
  ]);
  expect(h.command.mock.calls.filter(([id]) => id === 2)).toHaveLength(1);
  reviewRequired = true;
  act(() => hook.result.current.refresh());
  await advance();
  expect(hook.result.current.outcomes).toEqual([
    expect.objectContaining({ commandId: 'cmd_2', kind: 'review' }),
  ]);
  fetchCount(h, 4, 3);
});
