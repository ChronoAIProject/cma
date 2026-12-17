import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { queuedDraftKey, readQueuedDrafts, writeQueuedDraft } from '../../state/agentDrafts';
import { createClient } from '@cma/client';
import { conversationFromTranscript } from '../conversation';
import { useOptimisticMessages } from '../optimisticMessages';
import { queuePresentation } from '../queuePresentation';
import { AgentV2Session } from './client';
import { json } from './controller.fixture';
import { agentTransportJournal, clearAgentTransport } from './journal';
import { sendQueuedInputIntent } from './queuedInputs';
import {
  editReceipt,
  entry,
  reconciliationHarness,
  status,
  unavailable,
} from './queuedReconciliation.fixture';
import { useQueuedInputs } from './queuedInputsStatus';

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

it.each(['rejected', 'unconfirmed', 'mismatched'] as const)(
  'keeps the latest saved edit through a %s edit and a stale queue row after rebuilding',
  async (failure) => {
    const h = reconciliationHarness();
    h.session.recordAcceptedInput({ commandId: 'cmd_1', responseId: 'resp_1' }, 'Original');
    h.setRows([1]);
    const hook = renderHook(({ session }) => useQueuedInputs(session, true, false, '0', identity), {
      initialProps: { session: h.session },
    });
    await advance();

    for (const [revision, text] of [
      [8, 'First edit'],
      [9, 'Latest edit'],
    ] as const) {
      h.edit.mockImplementationOnce(async () => {
        h.setEntries([{ ...entry(1), command_revision: revision, text }]);
        return editReceipt(1, revision, text);
      });
      await act(() => hook.result.current.edit(hook.result.current.items[0]!, text));
      await advance(2000);
    }
    h.edit.mockImplementationOnce(async () => {
      if (failure === 'mismatched') return editReceipt(2, 10, 'Unconfirmed text');
      if (failure === 'unconfirmed') return unavailable(503);
      return new Response(
        JSON.stringify({
          error: {
            type: 'invalid_request_error',
            code: 'invalid_queued_input_request',
            message: 'Invalid edit',
            param: null,
          },
        }),
        { status: 422, headers: { 'content-type': 'application/json' } },
      );
    });
    await act(async () => {
      await expect(
        hook.result.current.edit(hook.result.current.items[0]!, 'Unconfirmed text'),
      ).rejects.toThrow();
    });

    h.setEntries([{ ...entry(1), command_revision: 8, text: 'First edit' }]);
    hook.rerender({ session: h.session.forSnapshotRefresh() });
    await advance();
    if (failure === 'rejected') expect(hook.result.current.items).toEqual([]);
    else
      expect(hook.result.current.items).toEqual([
        expect.objectContaining({
          input: 'Latest edit',
          revision: 9,
          needsRecovery: true,
          pendingEdit: 'Unconfirmed text',
        }),
      ]);
    expect(hook.result.current.outcomes[0]).toMatchObject({ input: 'Latest edit' });

    h.setRows([]);
    h.command.mockImplementation(async (id) => json(status(id, 'expired')));
    hook.rerender({ session: h.session.forSnapshotRefresh() });
    await advance();
    expect(hook.result.current.outcomes[0]).toMatchObject({
      kind: 'expired',
      input: 'Latest edit',
    });
  },
);

const pendingEdit = {
  key: 'edit-message',
  commandId: 'cmd_1',
  responseId: 'resp_1',
  revision: 7,
  original: 'Original message',
  action: 'edit',
  text: 'Saved edit',
} as const;

it('keeps a confirmed edit visible and locked when a reloaded queue lists an older revision', async () => {
  const h = reconciliationHarness();
  h.edit.mockResolvedValueOnce(editReceipt(1, 8, 'Saved edit'));
  const intent = h.journal.queuedInputs.retain(pendingEdit);
  await sendQueuedInputIntent(h.session, intent, new AbortController().signal);
  h.setRows([1]);
  const conversation = conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] });
  const hook = renderHook(() => {
    const queue = useQueuedInputs(h.session, true, false, '0', identity);
    return { queue, visible: queuePresentation(conversation, [], queue) };
  });
  await advance();
  expect(h.command).toHaveBeenCalledWith(1);
  expect(hook.result.current.visible.items).toMatchObject([
    { commandId: 'cmd_1', responseId: 'resp_1', revision: 8, input: 'Saved edit', busy: true },
  ]);

  h.setEntries([{ ...entry(1), command_revision: 8, text: 'Saved edit' }]);
  act(() => hook.result.current.queue.refresh());
  await advance(2000);
  expect(hook.result.current.visible.items).toMatchObject([
    { commandId: 'cmd_1', responseId: 'resp_1', revision: 8, input: 'Saved edit', busy: false },
  ]);
});

it('uses the confirmed edit in the restored message before discovery runs', async () => {
  const h = reconciliationHarness();
  const receipt = { commandId: 'cmd_1', responseId: 'resp_1' };
  const admission = h.journal.retain('Original message');
  h.journal.accepted(admission.key, receipt);
  h.edit.mockResolvedValueOnce(editReceipt(1, 8, 'Saved edit'));
  const intent = h.journal.queuedInputs.retain(pendingEdit);
  await sendQueuedInputIntent(h.session, intent, new AbortController().signal);
  const conversation = conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] });
  const scope = {};
  const hook = renderHook(() => {
    const queue = useQueuedInputs(h.session, false, false, '0', identity);
    const { messages } = useOptimisticMessages(scope, true, conversation, h.session);
    return queuePresentation(conversation, messages, queue);
  });
  expect(h.list).not.toHaveBeenCalled();
  expect(hook.result.current.messages).toMatchObject([
    { key: admission.key, receipt, state: 'accepted', content: 'Saved edit' },
  ]);
});

it('restores the highest confirmed queue revision from another tab after reload', async () => {
  const h = reconciliationHarness();
  h.session.recordAcceptedInput({ commandId: 'cmd_1', responseId: 'resp_1' }, 'Original message');
  h.edit.mockResolvedValueOnce(editReceipt(1, 8, 'Saved edit'));
  const intent = h.journal.queuedInputs.retain(pendingEdit);
  await sendQueuedInputIntent(h.session, intent, new AbortController().signal);

  h.setEntries([{ ...entry(1), command_revision: 10, text: 'Edit from another tab' }]);
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
  await advance();
  expect(hook.result.current.items[0]?.input).toBe('Edit from another tab');

  h.setEntries([{ ...entry(1), command_revision: 9, text: 'Older edit' }]);
  act(() => hook.result.current.refresh());
  await advance(2000);
  expect(h.list.mock.calls.length).toBeGreaterThan(1);
  hook.unmount();

  h.setRows([]);
  h.command.mockImplementation(async (id) => json(status(id, 'expired')));
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const reloaded = new AgentV2Session(createClient({ fetch: h.fetch }), journal, 'alice', {
    storage: sessionStorage,
    currentUser: h.currentUser,
  });
  const restored = renderHook(() => useQueuedInputs(reloaded, true, false, '0', identity));
  await advance();
  expect(restored.result.current.outcomes[0]).toMatchObject({
    kind: 'expired',
    input: 'Edit from another tab',
  });
});

it('keeps confirmed edits for expired commands and retires only the matching quiet pair', async () => {
  const h = reconciliationHarness();
  const journal = h.journal.queuedInputs;
  for (const id of [1, 2]) {
    h.edit.mockResolvedValueOnce(editReceipt(id, 8, 'Saved edit'));
    const intent = journal.retain({
      ...pendingEdit,
      commandId: `cmd_${id}`,
      responseId: `resp_${id}`,
      key: `edit-${id}`,
    });
    await sendQueuedInputIntent(h.session, intent, new AbortController().signal);
  }
  const expired = {
    commandId: 'cmd_1',
    responseId: 'resp_1',
    outcome: { kind: 'expired', terminal: true },
  } as const;
  const completed = {
    commandId: 'cmd_2',
    responseId: 'resp_2',
    outcome: { kind: 'completed', terminal: true },
  } as const;
  journal.remember([expired, completed]);
  expect(journal.remember([], [expired, { ...completed, responseId: 'resp_other' }]).size).toBe(0);
  expect([...journal.confirmedEdits().keys()]).toEqual(['cmd_1', 'cmd_2']);
  expect([...journal.remember([], [completed])]).toEqual(['cmd_2']);
  expect([...journal.confirmedEdits().keys()]).toEqual(['cmd_1']);
});

it('retains the exact recovery intent when saving confirmed text to browser storage fails', async () => {
  const h = reconciliationHarness();
  const intent = h.journal.queuedInputs.retain(pendingEdit);
  h.edit.mockResolvedValueOnce(editReceipt(1, 8, 'Saved edit'));
  const setItem = Storage.prototype.setItem;
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (this: Storage, key, value) {
    if (key.endsWith(':confirmed')) throw new Error('Storage full');
    setItem.call(this, key, value);
  });
  await expect(
    sendQueuedInputIntent(h.session, intent, new AbortController().signal),
  ).rejects.toThrow('Storage full');
  expect(h.journal.queuedInputs.read()).toEqual([intent]);
});

it.each(['alice', 'bob'])(
  'does not restore a saved edit after signing in as %s again',
  async (owner) => {
    const h = reconciliationHarness();
    h.edit.mockResolvedValueOnce(editReceipt(1, 8, 'Saved edit'));
    const intent = h.journal.queuedInputs.retain(pendingEdit);
    await sendQueuedInputIntent(h.session, intent, new AbortController().signal);
    clearAgentTransport(sessionStorage);

    const journal = agentTransportJournal(sessionStorage, owner, 'agt_1');
    journal.select(true);
    const session = new AgentV2Session(createClient({ fetch: h.fetch }), journal, owner, {
      storage: sessionStorage,
      currentUser: async () => owner,
    });
    session.recordAcceptedInput({ commandId: 'cmd_1', responseId: 'resp_1' }, 'Current input');
    h.command.mockImplementation(async (id) => json(status(id, 'expired')));
    const hook = renderHook(() => useQueuedInputs(session, true, false, '0', identity));
    await advance();
    expect(hook.result.current.outcomes[0]).toMatchObject({
      kind: 'expired',
      input: 'Current input',
    });
  },
);

it('removes only the kept revision whose edit is confirmed by a retry', async () => {
  const h = reconciliationHarness();
  const scope = { owner: h.session.owner, agentId: h.session.journal.agentId };
  const responseId = 'resp_1';
  const commandId = 'cmd_1';
  const kept = {
    revision: crypto.randomUUID(),
    content: 'Same text',
    attachments: [],
    keptFiles: [],
  };
  const other = { ...kept, revision: crypto.randomUUID() };
  for (const value of [kept, other])
    writeQueuedDraft(scope, queuedDraftKey(scope, responseId, commandId), undefined, value);
  h.session.recordAcceptedInput({ commandId, responseId }, 'Original');
  h.setRows([1]);
  const hook = renderHook(() => useQueuedInputs(h.session, true, false, '0', identity));
  await advance();
  h.edit.mockResolvedValueOnce(unavailable(503));
  await act(async () => {
    await expect(
      hook.result.current.edit(hook.result.current.items[0]!, kept.content, kept.revision),
    ).rejects.toThrow();
  });
  expect(readQueuedDrafts(scope).drafts).toHaveLength(2);
  h.edit.mockResolvedValueOnce(editReceipt(1, 8, kept.content));
  await act(() => hook.result.current.recover(hook.result.current.items[0]!));
  expect(readQueuedDrafts(scope).drafts.map(({ value }) => value)).toEqual([other]);
});
