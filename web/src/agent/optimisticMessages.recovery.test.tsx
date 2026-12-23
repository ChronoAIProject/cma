import { act, renderHook } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useOptimisticMessages } from './optimisticMessages';
import { queuePresentation } from './queuePresentation';
import { conversationFromTranscript } from './conversation';
import { agentTransportJournal, clearAgentTransport } from './transport/journal';
import type { AgentV2Session } from './transport/client';

beforeEach(() => sessionStorage.clear());

it('reconciles a restored receipt only with the exact transcript command', () => {
  const agentId = 'agt_1';
  const journal = agentTransportJournal(sessionStorage, 'alice', agentId);
  journal.select(true);
  const content = 'Review these files';
  const intent = journal.retain(content);
  journal.accepted(intent.key, { responseId: 'resp_1', commandId: 'cmd_1' });
  const identity = {};
  const at = '2026-01-01T00:00:00Z';
  const transcript = (commandId: string) =>
    conversationFromTranscript({
      agentId,
      throughSeq: 3,
      turns: [
        {
          turnSequence: 1,
          startedAt: at,
          ownerMessage: content,
          agentMessages: [],
          messages: [{ sequence: 2, role: 'user', content, appendedAt: at, commandId }],
          outcome: { type: 'completed', at },
        },
      ],
    });
  const { result, rerender } = renderHook(
    ({ commandId }) =>
      useOptimisticMessages(identity, true, transcript(commandId), { journal } as AgentV2Session),
    { initialProps: { commandId: 'cmd_other' } },
  );
  expect(result.current.messages).toMatchObject([{ state: 'accepted', key: intent.key }]);
  rerender({ commandId: 'cmd_1' });
  expect(result.current.messages).toEqual([]);
  expect(journal.read()).toMatchObject({ key: intent.key, state: 'accepted' });
});

function setup() {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const identity = {};
  const conversation = conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] });
  const view = renderHook(() =>
    useOptimisticMessages(identity, true, conversation, { journal } as AgentV2Session),
  );
  let pending!: ReturnType<typeof view.result.current.begin>;
  act(() => {
    pending = view.result.current.begin('Retained request');
  });
  return { ...view, journal, pending };
}

it('replaces an unsubmitted local row after explicit retry without inventing acceptance', () => {
  const { result, journal, pending } = setup();
  act(() => pending.settled());
  expect(result.current.messages).toMatchObject([
    { state: 'not_sent', content: 'Retained request' },
  ]);
  let retry!: ReturnType<typeof result.current.begin>;
  act(() => {
    retry = result.current.begin('Retained request');
  });
  expect(result.current.messages).toMatchObject([{ state: 'sending' }]);
  const intent = journal.retain('Retained request');
  const receipt = { responseId: 'resp_1', commandId: 'cmd_1' };
  journal.accepted(intent.key, receipt);
  act(() => {
    retry.accepted(receipt);
    retry.settled();
  });
  expect(result.current.messages).toHaveLength(1);
  expect(result.current.messages[0]).toMatchObject({ state: 'accepted', key: intent.key, receipt });
});

it.each(['pending', 'invalidated', 'observed'] as const)(
  'preserves uncertainty when journal evidence is %s',
  (evidence) => {
    const { result, journal, pending } = setup();
    if (evidence === 'pending') journal.retain('Retained request');
    else if (evidence === 'invalidated') clearAgentTransport(sessionStorage);
    else act(() => pending.observed({ responseId: 'resp_1', commandId: 'cmd_1' }));
    act(() => pending.settled());
    expect(result.current.messages).toHaveLength(1);
    expect(result.current.messages[0]?.state).toBe('unconfirmed');
  },
);

it('replaces only a cancelled local attempt when an older accepted message has the same text', () => {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const original = journal.retain('Retained request');
  const oldReceipt = { responseId: 'resp_1', commandId: 'cmd_1' };
  journal.accepted(original.key, oldReceipt);
  const { result, pending } = setup();
  act(() => {
    pending.cancelled();
    pending.settled();
  });
  expect(result.current.messages).toMatchObject([
    { state: 'accepted', key: original.key, receipt: oldReceipt },
    { state: 'not_sent', content: 'Retained request' },
  ]);
  act(() => {
    result.current.begin('Retained request');
  });
  expect(result.current.messages).toMatchObject([
    { state: 'accepted', key: original.key, receipt: oldReceipt },
    { state: 'sending', content: 'Retained request' },
  ]);
  expect(journal.read()).toMatchObject({
    key: original.key,
    state: 'accepted',
    receipt: oldReceipt,
  });
});

it('checks an admitted message without claiming it was sent until the exact turn starts', () => {
  const agentId = 'agt_1';
  const journal = agentTransportJournal(sessionStorage, 'alice', agentId);
  journal.select(true);
  const content = 'Compare the sample totals';
  const receipt = { commandId: 'cmd_1', responseId: 'resp_1' };
  journal.accepted(journal.retain(content).key, receipt);
  const identity = {};
  const conversation = conversationFromTranscript({ agentId, throughSeq: 0, turns: [] });
  const { result } = renderHook(() =>
    useOptimisticMessages(identity, true, conversation, { journal } as AgentV2Session),
  );
  const queue = {
    observing: true,
    items: [],
    outcomes: [],
    managedCommandIds: new Set<string>(),
    edit: vi.fn(),
    remove: vi.fn(),
    recover: vi.fn(),
    refresh: vi.fn(),
  };
  for (const state of [
    conversation,
    {
      ...conversation,
      activeRunId: '1',
      responseBinding: { ...receipt, responseId: 'resp_other', turnSequence: 1 },
    },
  ]) {
    const visible = queuePresentation(state, result.current.messages, queue);
    expect(visible.messages).toEqual([]);
    expect(visible.outcomes).toEqual([
      { ...receipt, input: content, kind: 'checking', terminal: false },
    ]);
  }
  const started = {
    ...conversation,
    activeRunId: '1',
    responseBinding: { ...receipt, turnSequence: 1 },
  };
  const visible = queuePresentation(started, result.current.messages, undefined);
  expect(visible.outcomes).toEqual([]);
  expect(visible.messages).toMatchObject([{ receipt, queued: false, content }]);
});
