import { act, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { QueuedInputOutcomes } from '../QueuedInputOutcomes';
import type { ConversationState } from '../model';
import { queuePresentation } from '../queuePresentation';
import { json } from './controller.fixture';
import { foldV2Frame } from './projection';
import { queuedOutcomeText } from './queuedCommandOutcomes';
import { QueuedCommandTracker } from './queuedCommandTracker';
import { useQueuedInputs, type QueuedInputsControl } from './queuedInputsStatus';
import {
  deferred,
  reconciliationHarness,
  status,
  unavailable,
} from './queuedReconciliation.fixture';
import { anotherSession } from './anotherSession.fixture';

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});
const advance = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));

const identityChanged = () => false;
const success = status(1, 'completed');
const priorInput = {
  id: 'event:2',
  sequence: 2,
  runId: '1',
  role: 'user',
  content: 'Earlier question',
  status: 'complete',
  commandId: 'cmd_1',
  responseId: 'resp_1',
} as const;
const incarnation = 'a'.repeat(64);
const conversation: ConversationState = {
  cursor: 8,
  agentIncarnation: incarnation,
  activeRunId: '6',
  latestTurnId: '6',
  responseBinding: { commandId: 'cmd_2', responseId: 'resp_2', turnSequence: 6 },
  messages: [
    priorInput,
    {
      id: 'event:4',
      sequence: 4,
      runId: '1',
      role: 'assistant',
      content: 'Earlier answer',
      status: 'complete',
      finalAnswer: true,
    },
    {
      id: 'event:7',
      sequence: 7,
      runId: '6',
      role: 'user',
      content: 'Follow-up',
      status: 'complete',
      commandId: 'cmd_2',
      responseId: 'resp_2',
    },
  ],
  turnOutcomes: { '1': 'completed' },
  toolCalls: [],
  reasoning: [],
  approvals: [],
  plans: [],
  recovery: [],
};

function withLiveGap(state: ConversationState) {
  return foldV2Frame(
    state,
    {
      type: 'cma.agent.live_gap',
      data: { agent_id: 'agt_1', incarnation, turn_sequence: 6, frames: 1, reason: 'lagged' },
    },
    'agt_1',
  );
}

function withoutPriorBinding(state: ConversationState): ConversationState {
  return {
    ...state,
    messages: state.messages.map((message) =>
      message.id === priorInput.id
        ? { ...message, commandId: undefined, responseId: undefined }
        : message,
    ),
  };
}

function View({ tracker, state }: { tracker: QueuedCommandTracker; state: ConversationState }) {
  const queue: QueuedInputsControl = {
    ...tracker.snapshot(),
    edit: vi.fn(),
    remove: vi.fn(),
    recover: vi.fn(),
    refresh: vi.fn(),
  };
  return (
    <QueuedInputOutcomes
      items={queuePresentation(state, [], queue).outcomes}
      onRefresh={queue.refresh}
    />
  );
}

function acceptedInput() {
  const h = reconciliationHarness();
  h.session.recordAcceptedInput({ commandId: 'cmd_1', responseId: 'resp_1' }, priorInput.content);
  return h;
}

function expectNoUnknownCard(queue: QueuedInputsControl) {
  const { outcomes } = queuePresentation(withoutPriorBinding(conversation), [], queue);
  render(<QueuedInputOutcomes items={outcomes} onRefresh={queue.refresh} />);
  expect(screen.queryByText(queuedOutcomeText.unknown)).toBeNull();
}

it.each(['before', 'after'])(
  'retains an answered input committed %s the initial authorization completes',
  async (timing) => {
    const h = acceptedInput();
    const authorization = deferred<string>();
    h.currentUser.mockReturnValue(authorization.promise);
    h.command.mockImplementation(async () => unavailable(503));
    const unbound = withoutPriorBinding(conversation).messages;
    const hook = renderHook(
      ({ messages }) => useQueuedInputs(h.session, true, true, '0', identityChanged, 1, messages),
      { initialProps: { messages: unbound } },
    );
    await advance();
    expect(h.currentUser).toHaveBeenCalled();
    expect(h.list).not.toHaveBeenCalled();
    if (timing === 'after') {
      await act(async () => authorization.resolve('alice'));
      await advance();
      expect(h.command).toHaveBeenCalledOnce();
    }
    hook.rerender({ messages: conversation.messages });
    hook.rerender({ messages: unbound });
    if (timing === 'before') await act(async () => authorization.resolve('alice'));
    await advance();
    expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
    expectNoUnknownCard(hook.result.current);
    expect(h.journal.queuedInputs.observations().get('cmd_1')).toMatchObject({
      responseId: 'resp_1',
      delivered: true,
    });
  },
);

it.each(['pending', 'settled'])(
  'retains verified execution on snapshot replacement with a %s sibling lookup',
  async (timing) => {
    const h = acceptedInput();
    h.session.recordAcceptedInput({ commandId: 'cmd_2', responseId: 'resp_2' }, 'Follow-up');
    const sibling = deferred<Response>();
    h.command.mockImplementation(async (id) => (id === 1 ? json(success) : sibling.promise));
    const observe = vi.spyOn(QueuedCommandTracker.prototype, 'observe');
    const unbound = withoutPriorBinding(conversation).messages.slice(0, 2);
    const hook = renderHook(
      ({ session }) => useQueuedInputs(session, true, true, '0', identityChanged, 2, unbound),
      { initialProps: { session: h.session } },
    );
    await advance();
    expect(h.command).toHaveBeenCalledTimes(2);
    const [tracker] = observe.mock.contexts;
    if (!(tracker instanceof QueuedCommandTracker)) throw new Error('Missing queue tracker');
    expect(tracker.snapshot().outcomes).toContainEqual(
      expect.objectContaining({ commandId: 'cmd_1', responseId: 'resp_1', kind: 'completed' }),
    );
    if (timing === 'settled') {
      await act(async () => sibling.resolve(unavailable(503)));
      await advance();
    }
    h.command.mockImplementation(async (id) =>
      id === 1 ? unavailable(503) : json(status(2, 'completed')),
    );
    hook.rerender({ session: anotherSession(h.session) });
    if (timing === 'pending') {
      expect(observe.mock.calls[0]?.[0].aborted).toBe(true);
      await act(async () => sibling.resolve(unavailable(503)));
    }
    await advance();
    expect(hook.result.current.outcomes).toContainEqual(
      expect.objectContaining({ commandId: 'cmd_2', kind: 'completed' }),
    );
    expectNoUnknownCard(hook.result.current);
    expect(h.command.mock.calls.filter(([id]) => id === 1)).toHaveLength(1);
  },
);

it('keeps an executed and answered input out of queue notices after a transient poll failure', async () => {
  const h = acceptedInput();
  h.command.mockResolvedValueOnce(json({ ...success, status: 'in_progress' }));
  const poll = deferred<Response>();
  h.command.mockReturnValue(poll.promise);
  const tracker = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  await tracker.observe(signal, () => true, identityChanged);
  expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
  const { rerender } = render(<View tracker={tracker} state={conversation} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).toBeNull();

  const unboundHistory = withLiveGap(withoutPriorBinding(conversation));
  vi.advanceTimersByTime(10_000);
  const next = tracker.observe(signal, () => true, identityChanged);
  await act(async () => poll.resolve(unavailable(503)));
  await next;
  expect(h.fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(false);
  rerender(<View tracker={tracker} state={unboundHistory} />);
  expect(screen.queryByText(queuedOutcomeText.unknown)).toBeNull();
});

it('remembers a matched durable input after the conversation projection loses its binding', async () => {
  const h = acceptedInput();
  h.command.mockImplementation(async () => unavailable(503));
  const tracker = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  tracker.observeTranscript(conversation.messages, conversation.responseBinding);
  await tracker.observe(signal, () => true, identityChanged);
  const { rerender } = render(<View tracker={tracker} state={conversation} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).toBeNull();
  rerender(<View tracker={tracker} state={withoutPriorBinding(conversation)} />);
  expect(screen.queryByText(queuedOutcomeText.unknown)).toBeNull();
});

it('retains Refresh status for an admitted input whose delivery really is unknown', async () => {
  const h = acceptedInput();
  h.command.mockImplementation(async () => unavailable(503));
  const tracker = new QueuedCommandTracker(h.session, 0);
  await tracker.observe(new AbortController().signal, () => true, identityChanged);
  const state = { ...conversation, messages: conversation.messages.slice(-1), turnOutcomes: {} };
  render(<View tracker={tracker} state={state} />);
  expect(screen.getByText(queuedOutcomeText.unknown)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Refresh status' })).toBeVisible();
});

it('keeps a completed receipt resolved when queue observation is recreated during a lookup failure', async () => {
  const h = acceptedInput();
  h.command.mockResolvedValueOnce(json(success));
  const original = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  await original.observe(signal, () => true, identityChanged);
  expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
  const state = withoutPriorBinding(conversation);
  const { rerender } = render(<View tracker={original} state={state} />);
  expect(screen.queryByRole('region', { name: 'Message status' })).toBeNull();

  h.command.mockImplementation(async () => unavailable(503));
  const restored = new QueuedCommandTracker(anotherSession(h.session), 0);
  await restored.observe(signal, () => true, identityChanged);
  rerender(<View tracker={restored} state={state} />);
  expect(screen.queryByText(queuedOutcomeText.unknown)).toBeNull();
  expect(h.command).toHaveBeenCalledOnce();
  expect(restored.snapshot().error).toBeUndefined();
});

it('keeps recorded input visible and hides its queue notice through a live gap on a later turn', async () => {
  const h = acceptedInput();
  h.command.mockImplementation(async () => unavailable(503));
  const tracker = new QueuedCommandTracker(h.session, 0);
  await tracker.observe(new AbortController().signal, () => true, identityChanged);
  const state = withLiveGap(conversation);
  expect(state.messages).toBe(conversation.messages);
  expect(state.recovery[0]?.title).toBe(
    'Live reply may be incomplete. Waiting for recorded output.',
  );
  render(<View tracker={tracker} state={state} />);
  expect(screen.queryByText(queuedOutcomeText.unknown)).toBeNull();
});

it.each([
  ['review', { ...status(1, 'starting'), review_required: true }],
  ['uncertain', { ...status(1, 'starting'), status: 'failed', delivery: 'recovery_required' }],
  ['failed', { ...status(1, 'starting'), status: 'failed', failure: 'execution_failed' }],
] as const)(
  'keeps a genuine %s receipt visible without a matching durable turn result',
  async (kind, receipt) => {
    const h = acceptedInput();
    h.command.mockImplementation(async () => json(receipt));
    const tracker = new QueuedCommandTracker(h.session, 0);
    await tracker.observe(new AbortController().signal, () => true, identityChanged);
    const state = { ...conversation, messages: conversation.messages.slice(-1), turnOutcomes: {} };
    render(<View tracker={tracker} state={state} />);
    expect(screen.getByText(queuedOutcomeText[kind])).toBeVisible();
  },
);

it('keeps delivery seen between polls while a point lookup is pending', async () => {
  const h = acceptedInput();
  const pending = deferred<Response>();
  h.command.mockReturnValue(pending.promise);
  const unbound = withoutPriorBinding(conversation).messages;
  const hook = renderHook(
    ({ messages }) => useQueuedInputs(h.session, true, true, '0', identityChanged, 0, messages),
    { initialProps: { messages: unbound } },
  );
  await advance();
  expect(h.command).toHaveBeenCalledExactlyOnceWith(1);
  hook.rerender({ messages: conversation.messages });
  hook.rerender({ messages: unbound });
  await act(async () => pending.resolve(unavailable(503)));
  await advance();
  expect(hook.result.current.outcomes.find((item) => item.kind === 'unknown')).toBeUndefined();
  expect(h.list).toHaveBeenCalledExactlyOnceWith(0);
  expect(h.command).toHaveBeenCalledOnce();
  expect(h.fetch).toHaveBeenCalledTimes(3);
  expect(h.fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(false);
});

it('latches a unique command-only record without settling removal or accepting mismatched history', async () => {
  const h = acceptedInput();
  for (let id = 2; id <= 6; id++)
    h.session.recordAcceptedInput(
      { commandId: `cmd_${id}`, responseId: `resp_${id}` },
      'Earlier question',
    );
  const removal = h.journal.queuedInputs.retain({
    key: 'remove-original',
    commandId: 'cmd_1',
    responseId: 'resp_1',
    revision: 7,
    action: 'remove',
    original: priorInput.content,
  });
  h.command.mockImplementation(async () => unavailable(503));
  const messages = [
    { ...priorInput, responseId: undefined },
    { ...priorInput, id: 'conflict', commandId: 'cmd_2' },
    { ...priorInput, id: 'live', commandId: 'cmd_3', responseId: 'resp_3', liveOnly: true },
    { ...priorInput, id: 'other', commandId: 'some-other-command', responseId: 'resp_4' },
    { ...priorInput, id: 'text', commandId: undefined, responseId: undefined },
    ...['first', 'second'].map((id) => ({
      ...priorInput,
      id,
      commandId: 'cmd_6',
      responseId: undefined,
    })),
  ];
  const hook = renderHook(
    ({ messages }) => useQueuedInputs(h.session, true, false, '0', identityChanged, 0, messages),
    { initialProps: { messages } },
  );
  await advance();
  hook.rerender({ messages: [] });
  expect(h.journal.queuedInputs.read()).toEqual([removal]);
  expect(hook.result.current.items).toEqual([
    expect.objectContaining({ commandId: 'cmd_1', needsRecovery: true }),
  ]);
  expect(
    hook.result.current.outcomes
      .filter((item) => item.kind === 'unknown')
      .map((item) => item.commandId),
  ).toEqual(['cmd_2', 'cmd_3', 'cmd_4', 'cmd_5', 'cmd_6']);
  expect(h.list).toHaveBeenCalledOnce();
  expect(h.command).toHaveBeenCalledTimes(6);
  expect(h.fetch).toHaveBeenCalledTimes(8);
  expect(h.fetch.mock.calls.some(([, init]) => init?.method === 'POST')).toBe(false);
});

it('rejects lower list, point and mutation states once execution has been observed', async () => {
  const h = acceptedInput();
  const tracker = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  const observe = () => tracker.observe(signal, () => true, identityChanged);
  h.command.mockResolvedValueOnce(json({ ...success, status: 'in_progress' }));
  await observe();
  h.setRows([1]);
  vi.advanceTimersByTime(10_000);
  await observe();
  const listed = tracker.snapshot();
  h.setRows([]);
  vi.advanceTimersByTime(10_000);
  await observe();
  const row = { commandId: 'cmd_1', responseId: 'resp_1', revision: 7, input: priorInput.content };
  tracker.beginMutation(row);
  tracker.finishMutation(row, {
    response: {
      ...status(1),
      object: 'cma.agent.command',
      status: 'queued',
      delivery: null,
      failure: null,
    },
    row,
  });
  h.command.mockImplementation(async () => unavailable(503));
  vi.advanceTimersByTime(10_000);
  await observe();
  expect(listed.items).toEqual([]);
  expect(tracker.snapshot().items).toEqual([]);
  expect(tracker.snapshot().outcomes).toMatchObject([{ kind: 'running' }]);
  expect(h.command).toHaveBeenCalledTimes(4);
  expect(h.list).toHaveBeenCalledTimes(4);
  expect(h.fetch).toHaveBeenCalledTimes(8);
});

it('keeps later execution uncertainty and failure visible until authoritative resolution', async () => {
  const h = acceptedInput();
  const tracker = new QueuedCommandTracker(h.session, 0);
  const signal = new AbortController().signal;
  const observe = () => tracker.observe(signal, () => true, identityChanged);
  h.command
    .mockResolvedValueOnce(json({ ...success, status: 'in_progress' }))
    .mockResolvedValueOnce(
      json({ ...success, status: 'in_progress', delivery: 'recovery_required' }),
    )
    .mockResolvedValueOnce(unavailable(503))
    .mockResolvedValueOnce(
      json({ ...status(1, 'starting'), status: 'failed', failure: 'execution_failed' }),
    );
  await observe();
  vi.advanceTimersByTime(10_000);
  await observe();
  const { rerender } = render(<View tracker={tracker} state={conversation} />);
  const initialUncertainty = screen.queryByText(queuedOutcomeText.uncertain);
  vi.advanceTimersByTime(10_000);
  await observe();
  rerender(<View tracker={tracker} state={conversation} />);
  expect(screen.getByText(queuedOutcomeText.uncertain)).toBeVisible();
  expect(initialUncertainty).toBeVisible();
  vi.advanceTimersByTime(10_000);
  await observe();
  rerender(<View tracker={tracker} state={withoutPriorBinding(conversation)} />);
  expect(screen.getByText(queuedOutcomeText.failed)).toBeVisible();
  rerender(
    <View
      tracker={tracker}
      state={{
        ...conversation,
        messages: conversation.messages.map((message) =>
          message.finalAnswer ? { ...message, liveOnly: true } : message,
        ),
      }}
    />,
  );
  expect(screen.getByText(queuedOutcomeText.failed)).toBeVisible();
  rerender(<View tracker={tracker} state={conversation} />);
  expect(screen.queryByText(queuedOutcomeText.failed)).toBeNull();
  expect(h.command).toHaveBeenCalledTimes(4);
  expect(h.list).toHaveBeenCalledTimes(4);
  expect(h.fetch).toHaveBeenCalledTimes(8);
});
