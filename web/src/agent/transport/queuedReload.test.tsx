import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ConversationState } from '../model';
import type { OptimisticMessage } from '../optimisticMessages';
import { queuePresentation } from '../queuePresentation';
import { json } from './controller.fixture';
import {
  deferred,
  entry,
  reconciliationHarness,
  status,
  unavailable,
} from './queuedReconciliation.fixture';
import { useQueuedInputs } from './queuedInputsStatus';
import { anotherSession } from './anotherSession.fixture';

const empty: ConversationState = {
  messages: [],
  toolCalls: [],
  reasoning: [],
  approvals: [],
  plans: [],
  recovery: [],
  cursor: 0,
};
const identity = () => false;
const advance = () => act(() => vi.advanceTimersByTimeAsync(0));

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

it('restores both confirmed queue rows before the first queue read returns', async () => {
  const h = reconciliationHarness();
  h.setRows([1, 2]);
  const identity = () => false;
  const first = renderHook(() => useQueuedInputs(h.session, true, true, '0', identity));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(first.result.current.items.map(({ input }) => input)).toEqual(['Message 1', 'Message 2']);
  first.unmount();

  const pendingList = deferred<Response>();
  h.list.mockReturnValue(pendingList.promise);
  const session = anotherSession(h.session);
  const resumed = renderHook(() => useQueuedInputs(session, true, true, '0', identity));
  await act(() => vi.advanceTimersByTimeAsync(0));
  expect(resumed.result.current.items).toMatchObject([
    { responseId: 'resp_1', commandId: 'cmd_1', input: 'Message 1', busy: true },
    { responseId: 'resp_2', commandId: 'cmd_2', input: 'Message 2', busy: true },
  ]);

  await act(async () =>
    pendingList.resolve(
      json({
        object: 'cma.agent.queued_inputs',
        agent_id: 'agt_1',
        data: [{ ...entry(1), command_revision: 8, text: 'Edited message' }, entry(2)],
        next_after: null,
      }),
    ),
  );
  expect(resumed.result.current.items).toMatchObject([
    { responseId: 'resp_1', commandId: 'cmd_1', revision: 8, input: 'Edited message' },
    { responseId: 'resp_2', commandId: 'cmd_2', revision: 7, input: 'Message 2' },
  ]);
  expect(resumed.result.current.items.some(({ busy }) => busy)).toBe(false);
  expect(h.fetch.mock.calls.some(([, request]) => request?.method === 'POST')).toBe(false);
});

it.each(['review', 'unknown', 'completed'] as const)(
  'replaces the saved queue row with the %s result after reload',
  async (kind) => {
    const h = reconciliationHarness();
    h.setRows([1]);
    const first = renderHook(() => useQueuedInputs(h.session, true, true, '0', identity));
    await advance();
    expect(first.result.current.items).toHaveLength(1);
    first.unmount();

    const readList = h.list.getMockImplementation()!;
    h.list.mockImplementation(async () => unavailable(404));
    h.command.mockImplementation(async () =>
      kind === 'completed' ? json(status(1, kind)) : unavailable(503),
    );
    if (kind === 'review') {
      const fetch = h.fetch.getMockImplementation()!;
      h.fetch.mockImplementation((input, init) =>
        String(input).endsWith('/command-reviews')
          ? Promise.resolve(
              json({
                object: 'cma.agent.command_reviews',
                agent_id: 'agt_1',
                data: [
                  {
                    command_id: 'cmd_1',
                    response_id: 'resp_1',
                    status: 'in_progress',
                    delivery: 'recovery_required',
                    review_required: true,
                  },
                ],
                next_after: null,
              }),
            )
          : fetch(input, init),
      );
    }
    const session = anotherSession(h.session);
    const restored = renderHook(
      ({ conversation }) =>
        queuePresentation(conversation, [], useQueuedInputs(session, true, true, '0', identity)),
      { initialProps: { conversation: empty } },
    );
    expect(restored.result.current.items).toMatchObject([{ input: 'Message 1', busy: true }]);
    await advance();
    expect(restored.result.current.items).toEqual([]);
    if (kind === 'completed') {
      expect(restored.result.current.messages).toMatchObject([
        { content: 'Message 1', queued: false, state: 'accepted' },
      ]);
      h.setRows([]);
      h.list.mockImplementation(readList);
      await act(() => vi.advanceTimersByTimeAsync(30_000));
      expect(restored.result.current.messages).toMatchObject([{ content: 'Message 1' }]);
      restored.rerender({
        conversation: {
          ...empty,
          messages: [
            {
              id: 'event:4',
              role: 'user',
              commandId: 'cmd_1',
              responseId: 'resp_1',
              content: 'Message 1',
              status: 'complete',
            },
          ],
        },
      });
      expect(restored.result.current.messages).toEqual([]);
    } else {
      expect(restored.result.current.outcomes).toMatchObject([{ kind, input: 'Message 1' }]);
      expect(restored.result.current.messages).toEqual([]);
      await act(() => vi.advanceTimersByTimeAsync(30_000));
      expect(restored.result.current.outcomes).toMatchObject([{ kind, input: 'Message 1' }]);
      expect(restored.result.current.items).toEqual([]);
    }
    expect(h.fetch.mock.calls.some(([, request]) => request?.method === 'POST')).toBe(false);
  },
);

it('replaces Checking status after lookup failure and keeps the accepted text', async () => {
  const h = reconciliationHarness();
  const receipt = { commandId: 'cmd_1', responseId: 'resp_1' };
  const input = 'Retained message';
  h.journal.accepted(h.journal.retain(input).key, receipt);
  const accepted: OptimisticMessage = {
    id: 'restored',
    state: 'accepted',
    restored: true,
    receipt,
    content: input,
  };
  const pending = deferred<Response>();
  h.list.mockReturnValue(pending.promise);
  h.command.mockImplementation(async () => unavailable(503));
  const view = renderHook(() =>
    queuePresentation(empty, [accepted], useQueuedInputs(h.session, true, true, '0', identity)),
  );
  await advance();
  expect(view.result.current.outcomes).toMatchObject([{ kind: 'checking', input }]);
  await act(async () => pending.resolve(unavailable(404)));
  expect(view.result.current.outcomes).toMatchObject([{ kind: 'unknown', input }]);
  expect(view.result.current.messages).toEqual([]);
  expect(h.fetch.mock.calls.some(([, request]) => request?.method === 'POST')).toBe(false);
});
