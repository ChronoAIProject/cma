import { act, renderHook } from '@testing-library/react';
import { beforeEach, expect, it } from 'vitest';
import { useOptimisticMessages } from './optimisticMessages';
import { conversationFromTranscript, type ConversationState } from './conversation';
import { agentTransportJournal } from './transport/journal';
import type { AgentV2Session } from './transport/client';

beforeEach(() => sessionStorage.clear());

function pendingInterruption() {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  const session = { journal } as AgentV2Session;
  const identity = {};
  const empty = conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] });
  const view = renderHook(
    (conversation: ConversationState) =>
      useOptimisticMessages(identity, true, conversation, session),
    { initialProps: empty },
  );
  let request!: ReturnType<typeof view.result.current.begin>;
  act(() => {
    request = view.result.current.begin('Same text', 'interrupt', ['cmd_previously_queued']);
  });
  journal.interruption.retain({
    key: 'interrupt-key',
    responseId: 'resp_old',
    receipt: null,
    body: { text: 'Same text', turn_sequence: 1, expected_agent_revision: 10 },
  });
  const next = {
    id: 'event:6',
    role: 'user',
    content: 'Same text',
    status: 'complete',
    runId: '5',
    commandId: 'cmd_next',
    responseId: 'resp_next',
  } as const;
  const early = {
    ...empty,
    turnOutcomes: { '1': 'interrupted' as const },
    messages: [
      { ...next, id: 'event:2', runId: '1', commandId: 'cmd_old', responseId: 'resp_old' },
      next,
    ],
  };
  return { ...view, journal, request, next, early };
}

it('suppresses only the local duplicate while an interrupted turn’s successor precedes its receipt', () => {
  const { journal, result, rerender, early, request } = pendingInterruption();
  rerender(early);
  expect(result.current.messages).toEqual([]);
  act(() => request.settled());
  expect(result.current.messages).toEqual([]);
  expect(journal.interruption.read()).toMatchObject({ key: 'interrupt-key', receipt: null });
  journal.interruption.refused('interrupt-key');
  rerender(early);
  expect(result.current.messages).toMatchObject([{ state: 'not_sent', content: 'Same text' }]);
});

it('restores the pending row if the receipt belongs to another same-text message', () => {
  const { journal, result, rerender, early, request } = pendingInterruption();
  act(() => request.settled());
  rerender(early);
  expect(result.current.messages).toEqual([]);
  journal.interruption.accepted('interrupt-key', {
    controlId: 'cmd_cancel',
    commandId: 'cmd_other',
    responseId: 'resp_other',
  });
  rerender(early);
  expect(result.current.messages).toMatchObject([
    { state: 'accepted', receipt: { commandId: 'cmd_other' } },
  ]);
});

it('keeps drafts for prior, queued, unbound or unrelated inputs with the same text', () => {
  const { result, rerender, early, next } = pendingInterruption();
  for (const conversation of [
    { ...early, turnOutcomes: { '1': 'completed' as const } },
    { ...early, messages: [{ ...next, runId: '1' }] },
    { ...early, messages: [{ ...next, content: 'Other input' }] },
    { ...early, messages: [{ ...next, commandId: 'cmd_previously_queued' }] },
    { ...early, messages: [{ ...next, responseId: undefined }] },
    { ...early, messages: [{ ...next, responseId: 'resp_old' }] },
    { ...early, messages: [{ ...next, commandId: undefined }] },
  ]) {
    rerender(conversation);
    expect(result.current.messages).toMatchObject([{ state: 'sending', content: 'Same text' }]);
  }
});

it('reconciles interruption input only with its new message command, never matching text or the cancellation', () => {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  journal.interruption.retain({
    key: 'interrupt-key',
    responseId: 'resp_old',
    receipt: null,
    body: { text: 'Same text', turn_sequence: 1, expected_agent_revision: 10 },
  });
  const session = { journal } as AgentV2Session;
  const identity = {};
  const empty = conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] });
  const { result, rerender } = renderHook(
    ({ conversation }: { conversation: ConversationState }) =>
      useOptimisticMessages(identity, true, conversation, session),
    { initialProps: { conversation: empty } },
  );
  expect(result.current.messages).toMatchObject([{ state: 'unconfirmed', source: 'interrupt' }]);
  journal.interruption.accepted('interrupt-key', {
    controlId: 'cmd_cancel',
    commandId: 'cmd_new',
    responseId: 'resp_new',
  });
  for (const commandId of ['cmd_old', 'cmd_cancel']) {
    rerender({
      conversation: {
        ...empty,
        messages: [
          {
            id: commandId,
            role: 'user',
            content: 'Same text',
            status: 'complete',
            commandId,
          },
        ],
      },
    });
    expect(result.current.messages).toMatchObject([
      {
        content: 'Same text',
        state: 'accepted',
        receipt: { commandId: 'cmd_new' },
      },
    ]);
  }
  rerender({
    conversation: {
      ...empty,
      messages: [
        {
          id: 'new',
          role: 'user',
          content: 'Same text',
          status: 'complete',
          commandId: 'cmd_new',
        },
      ],
    },
  });
  expect(result.current.messages).toEqual([]);
});
